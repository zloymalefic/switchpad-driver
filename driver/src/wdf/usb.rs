// SPDX-License-Identifier: GPL-3.0-or-later
//! The USB part of the framework.

use wdk_sys::{
    _POOL_TYPE, _WDF_IO_TARGET_SENT_IO_ACTION, _WDF_MEMORY_DESCRIPTOR_TYPE,
    _WDF_REQUEST_SEND_OPTIONS_FLAGS, _WDF_USB_PIPE_TYPE, _WdfUsbTargetDeviceSelectConfigType,
    NTSTATUS, STATUS_DEVICE_CONFIGURATION_ERROR, USB_DEVICE_DESCRIPTOR, WDF_MEMORY_DESCRIPTOR,
    WDF_REQUEST_COMPLETION_PARAMS, WDF_REQUEST_SEND_OPTIONS, WDF_USB_CONTINUOUS_READER_CONFIG,
    WDF_USB_CONTROL_SETUP_PACKET, WDF_USB_DEVICE_CREATE_CONFIG,
    WDF_USB_DEVICE_SELECT_CONFIG_PARAMS, WDF_USB_PIPE_INFORMATION, WDFCONTEXT, WDFIOTARGET,
    WDFMEMORY, WDFREQUEST, WDFUSBDEVICE, WDFUSBPIPE,
};

use super::{
    Device, Driver, Request, Result, attributes, call, check, log, state, zeroed_with_size,
};

/// The size of every packet of the controller.
pub const PACKET_LEN: usize = 64;
/// A controller that does not answer must not hold up Windows.
const TIMEOUT_MS: i64 = 2000;

pub trait Reader: Driver {
    /// Called for every packet, one at a time.
    fn received(&self, data: &[u8]);
}

fn timeout() -> WDF_REQUEST_SEND_OPTIONS {
    // SAFETY: a plain C structure.
    let mut options = unsafe { zeroed_with_size!(WDF_REQUEST_SEND_OPTIONS) };
    options.Flags = _WDF_REQUEST_SEND_OPTIONS_FLAGS::WDF_REQUEST_SEND_OPTION_TIMEOUT as u32;
    // Relative time in units of 100 ns.
    options.Timeout = -TIMEOUT_MS * 10_000;
    options
}

pub struct UsbDevice(WDFUSBDEVICE);

/// The interrupt pipes of the only interface.
pub struct Pipes {
    pub input: Pipe,
    pub output: Pipe,
}

impl UsbDevice {
    pub fn open(device: Device) -> Result<(Self, Pipes)> {
        let mut target: WDFUSBDEVICE = std::ptr::null_mut();
        let (mut input, mut output) = (None, None);
        // SAFETY: the device is live. `SingleInterface` is the member that is filled in
        // for this type of configuration.
        unsafe {
            let mut config = zeroed_with_size!(WDF_USB_DEVICE_CREATE_CONFIG);
            config.USBDClientContractVersion = 0x602;
            let none = std::ptr::null_mut();
            check(call!(
                WdfUsbTargetDeviceCreateWithParameters,
                device.0,
                &mut config,
                none,
                &mut target
            ))?;
            let mut select = zeroed_with_size!(WDF_USB_DEVICE_SELECT_CONFIG_PARAMS);
            select.Type = _WdfUsbTargetDeviceSelectConfigType::WdfUsbTargetDeviceSelectConfigTypeSingleInterface;
            let none = std::ptr::null_mut();
            check(call!(WdfUsbTargetDeviceSelectConfig, target, none, &mut select))?;
            let interface = select.Types.SingleInterface;
            for i in 0..interface.NumberConfiguredPipes {
                let mut info = zeroed_with_size!(WDF_USB_PIPE_INFORMATION);
                let pipe = call!(
                    WdfUsbInterfaceGetConfiguredPipe,
                    interface.ConfiguredUsbInterface,
                    i,
                    &mut info
                );
                if info.PipeType == _WDF_USB_PIPE_TYPE::WdfUsbPipeTypeInterrupt {
                    call!(WdfUsbTargetPipeSetNoMaximumPacketSizeCheck, pipe);
                    let input_side = info.EndpointAddress & 0x80 != 0;
                    let side = if input_side { &mut input } else { &mut output };
                    side.get_or_insert(Pipe(pipe));
                }
            }
        }
        match (input, output) {
            (Some(input), Some(output)) => Ok((Self(target), Pipes { input, output })),
            _ => Err(STATUS_DEVICE_CONFIGURATION_ERROR),
        }
    }

    pub fn descriptor(&self) -> USB_DEVICE_DESCRIPTOR {
        // SAFETY: a plain C structure; the USB device is live.
        unsafe {
            let mut descriptor = std::mem::zeroed();
            call!(WdfUsbTargetDeviceGetDeviceDescriptor, self.0, &mut descriptor);
            descriptor
        }
    }

    /// The HID report descriptor of interface 0.
    pub fn report_descriptor(&self) -> Result<Vec<u8>> {
        let mut data = vec![0u8; 1024];
        let mut len = 0;
        // SAFETY: the USB device is live. The descriptor points to `data`, which stays
        // until the call returns.
        check(unsafe {
            // Standard GET_DESCRIPTOR(report). The framework fills in the length.
            let mut setup: WDF_USB_CONTROL_SETUP_PACKET = std::mem::zeroed();
            setup.Generic.Bytes = [0x81, 0x06, 0x00, 0x22, 0, 0, 0, 0];
            let mut memory: WDF_MEMORY_DESCRIPTOR = std::mem::zeroed();
            memory.Type = _WDF_MEMORY_DESCRIPTOR_TYPE::WdfMemoryDescriptorTypeBuffer;
            memory.u.BufferType.Buffer = data.as_mut_ptr().cast();
            memory.u.BufferType.Length = data.len() as u32;
            call!(
                WdfUsbTargetDeviceSendControlTransferSynchronously,
                self.0,
                std::ptr::null_mut(),
                &mut timeout(),
                &mut setup,
                &mut memory,
                &mut len
            )
        })?;
        data.truncate(len as usize);
        if data.is_empty() { Err(STATUS_DEVICE_CONFIGURATION_ERROR) } else { Ok(data) }
    }

    /// Empty if the controller does not have it.
    pub fn string(&self, index: u8) -> String {
        const ENGLISH_US: u16 = 0x0409;
        if index == 0 {
            return String::new();
        }
        let mut text = [0u16; 126];
        let mut len = text.len() as u16;
        // SAFETY: the USB device is live, the buffer has `len` characters.
        let status = unsafe {
            call!(
                WdfUsbTargetDeviceQueryString,
                self.0,
                std::ptr::null_mut(),
                &mut timeout(),
                text.as_mut_ptr(),
                &mut len,
                index,
                ENGLISH_US
            )
        };
        if status < 0 {
            return String::new();
        }
        let text = &text[..usize::from(len).min(text.len())];
        String::from_utf16_lossy(text).trim_end_matches('\0').to_owned()
    }
}

pub struct Pipe(WDFUSBPIPE);
// SAFETY: framework handles may be used from any thread.
unsafe impl Send for Pipe {}
// SAFETY: as above.
unsafe impl Sync for Pipe {}

impl Pipe {
    /// `WdfUsbTargetPipeGetIoTarget` is this cast in wdfusb.h.
    fn target(&self) -> WDFIOTARGET {
        self.0.cast()
    }

    /// Reads all the time while the pipe is started. `device` is the one that opened it,
    /// and its state is a `T`.
    pub fn read_continuously<T: Reader>(&self, device: Device) -> Result<()> {
        // SAFETY: the pipe is live and belongs to `device`, which therefore outlives
        // the reader.
        check(unsafe {
            let mut reader = zeroed_with_size!(WDF_USB_CONTINUOUS_READER_CONFIG);
            reader.TransferLength = PACKET_LEN;
            // More pending reads could complete out of order.
            reader.NumPendingReads = 1;
            reader.EvtUsbTargetPipeReadComplete = Some(read_done::<T>);
            reader.EvtUsbTargetPipeReadCompleteContext = device.0.cast();
            reader.EvtUsbTargetPipeReadersFailed = Some(readers_failed);
            call!(WdfUsbTargetPipeConfigContinuousReader, self.0, &mut reader)
        })
    }

    pub fn start(&self) -> Result<()> {
        // SAFETY: the pipe is live.
        check(unsafe { call!(WdfIoTargetStart, self.target()) })
    }

    /// Cancels what is on its way.
    pub fn stop(&self) {
        // SAFETY: the pipe is live.
        unsafe {
            call!(
                WdfIoTargetStop,
                self.target(),
                _WDF_IO_TARGET_SENT_IO_ACTION::WdfIoTargetCancelSentIo
            );
        }
    }

    /// Sends without waiting. `origin` is completed together with the write.
    pub fn write(&self, data: &[u8], origin: Option<Request>) -> Result<()> {
        match self.send(data, origin.as_ref()) {
            Ok(()) => {
                // Now owned by `write_done`.
                _ = origin.map(Request::into_raw);
                Ok(())
            }
            Err(status) => {
                if let Some(origin) = origin {
                    origin.complete(status);
                }
                Err(status)
            }
        }
    }

    fn send(&self, data: &[u8], origin: Option<&Request>) -> Result<()> {
        let target = self.target();
        let origin = origin.map_or(std::ptr::null_mut(), |r| r.0);
        let mut request: WDFREQUEST = std::ptr::null_mut();
        // SAFETY: the pipe is live. The new request is deleted once: here if it was not
        // sent, otherwise in `write_done`. The buffer has `len` bytes, at least
        // `data.len()`.
        unsafe {
            check(call!(WdfRequestCreate, std::ptr::null_mut(), target, &mut request))?;
            let result = (|| {
                let mut attributes = attributes();
                attributes.ParentObject = request.cast();
                let mut memory: WDFMEMORY = std::ptr::null_mut();
                let mut buffer = std::ptr::null_mut();
                let len = data.len().max(PACKET_LEN);
                check(call!(
                    WdfMemoryCreate,
                    &mut attributes,
                    _POOL_TYPE::NonPagedPoolNx,
                    0,
                    len,
                    &mut memory,
                    &mut buffer
                ))?;
                std::ptr::write_bytes(buffer.cast::<u8>(), 0, len);
                std::ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast(), data.len());
                let none = std::ptr::null_mut();
                check(call!(WdfUsbTargetPipeFormatRequestForWrite, self.0, request, memory, none))?;
                call!(WdfRequestSetCompletionRoutine, request, Some(write_done), origin.cast());
                if call!(WdfRequestSend, request, target, std::ptr::null_mut()) == 0 {
                    return Err(call!(WdfRequestGetStatus, request));
                }
                Ok(())
            })();
            if result.is_err() {
                call!(WdfObjectDelete, request.cast());
            }
            result
        }
    }
}

unsafe extern "C" fn write_done(
    request: WDFREQUEST,
    _: WDFIOTARGET,
    params: *mut WDF_REQUEST_COMPLETION_PARAMS,
    origin: WDFCONTEXT,
) {
    // SAFETY: the framework passes valid parameters, and the request is ours.
    let status = unsafe {
        let status = (*params).IoStatus.__bindgen_anon_1.Status;
        call!(WdfObjectDelete, request.cast());
        status
    };
    if !origin.is_null() {
        Request(origin.cast()).complete(status);
    }
}

unsafe extern "C" fn read_done<T: Reader>(
    _: WDFUSBPIPE,
    memory: WDFMEMORY,
    len: usize,
    device: WDFCONTEXT,
) {
    if len == 0 {
        return;
    }
    // SAFETY: the framework received `len` bytes into this memory. The context is the
    // device given to `read_continuously`.
    unsafe {
        let buffer = call!(WdfMemoryGetBuffer, memory, std::ptr::null_mut());
        if let Ok(state) = state::<T>(device) {
            state.received(std::slice::from_raw_parts(buffer.cast::<u8>(), len));
        }
    }
}

/// Returning true makes the framework reset the pipe and read again.
unsafe extern "C" fn readers_failed(_: WDFUSBPIPE, status: NTSTATUS, _: i32) -> u8 {
    log(&format!("reading failed: {status:#x}"));
    1
}
