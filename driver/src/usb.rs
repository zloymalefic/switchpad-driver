// SPDX-License-Identifier: GPL-3.0-or-later
//! The real controller, or its 2.4G adapter.

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

use switchpad_core::{
    calibration::Stick,
    command::{Packet, Sender},
    guard::Guard,
    init::{Action, Init},
    report::{Report, parse},
    rumble::Rumble,
    xinput::{Layout, convert},
};
use wdk_sys::{
    _POOL_TYPE, _WDF_IO_TARGET_SENT_IO_ACTION, _WDF_MEMORY_DESCRIPTOR_TYPE, _WDF_USB_PIPE_TYPE,
    _WdfUsbTargetDeviceSelectConfigType, NTSTATUS, STATUS_DEVICE_CONFIGURATION_ERROR,
    STATUS_DEVICE_NOT_READY, STATUS_SUCCESS, USB_DEVICE_DESCRIPTOR, WDF_MEMORY_DESCRIPTOR,
    WDF_POWER_DEVICE_STATE, WDF_REQUEST_COMPLETION_PARAMS, WDF_TIMER_CONFIG,
    WDF_USB_CONTINUOUS_READER_CONFIG, WDF_USB_CONTROL_SETUP_PACKET, WDF_USB_DEVICE_CREATE_CONFIG,
    WDF_USB_DEVICE_SELECT_CONFIG_PARAMS, WDF_USB_PIPE_INFORMATION, WDFCMRESLIST, WDFCONTEXT,
    WDFDEVICE, WDFDEVICE_INIT, WDFIOTARGET, WDFMEMORY, WDFOBJECT, WDFQUEUE, WDFREQUEST, WDFTIMER,
    WDFUSBDEVICE, WDFUSBPIPE,
};

use crate::{
    hid::{self, Reports, Strings},
    link::{Link, lock},
    wdf::{self, call, check, complete, context_type, zeroed_with_size},
};

context_type!(USB, c"SwitchPadUsb");

const PACKET_LEN: usize = 64;
/// Like Linux: vibration fades unless it is repeated.
const RUMBLE_PERIOD_MS: u64 = 50;
const RUMBLE_STOP_REPEATS: u8 = 5;
const INIT_RETRY_MS: u64 = 2000;

struct Hardware {
    input: WDFUSBPIPE,
    output: WDFUSBPIPE,
    descriptor: Vec<u8>,
    version: u16,
    strings: Strings,
}

// SAFETY: framework handles may be used from any thread.
unsafe impl Send for Hardware {}
unsafe impl Sync for Hardware {}

#[derive(Default)]
struct State {
    guard: Guard,
    sender: Sender,
    init: Option<Init>,
    /// When the current start-up step, or the pause before a retry, is over.
    deadline: Option<u64>,
    rumble: Rumble,
    rumble_repeats: u8,
    rumble_sent: u64,
}

pub struct Usb {
    link: Arc<Link>,
    timer: WDFTIMER,
    started: Instant,
    reports: Reports,
    hardware: OnceLock<Hardware>,
    state: Mutex<State>,
}

// SAFETY: as above.
unsafe impl Send for Usb {}
unsafe impl Sync for Usb {}

impl Usb {
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn start(&self) {
        let mut s = lock(&self.state);
        *s = State::default();
        self.begin_init(&mut s);
    }

    fn begin_init(&self, s: &mut State) {
        let (init, action) = Init::start(&mut s.sender);
        s.init = Some(init);
        self.act(s, action);
    }

    fn act(&self, s: &mut State, action: Action) {
        let wait = match action {
            Action::Send { packet, timeout_ms } => {
                self.send(&packet);
                Some(timeout_ms.into())
            }
            Action::Done => {
                wdf::log("controller is ready");
                None
            }
            Action::Failed => {
                wdf::log("controller does not answer, will retry");
                s.init = None;
                Some(INIT_RETRY_MS)
            }
        };
        s.deadline = wait.map(|ms| self.now() + ms);
        if let Some(ms) = wait {
            // Relative time in units of 100 ns.
            let _ = call!(WdfTimerStart, self.timer, -(ms as i64) * 10_000);
        }
    }

    fn on_timer(&self) {
        let mut s = lock(&self.state);
        let Some(deadline) = s.deadline else { return };
        let left = deadline.saturating_sub(self.now());
        if left > 0 {
            // The step this timer was started for is already over.
            let _ = call!(WdfTimerStart, self.timer, -(left as i64) * 10_000);
            return;
        }
        match s.init.take() {
            Some(mut init) => {
                let action = init.on_timeout(&mut s.sender);
                s.init = Some(init);
                self.act(&mut s, action);
            }
            None => self.begin_init(&mut s),
        }
    }

    fn on_input(&self, report: &[u8]) {
        let now = self.now();
        let pad = {
            let mut s = lock(&self.state);
            s.guard.on_input(report, now);
            if s.deadline.is_some()
                && let Some(mut init) = s.init.take()
            {
                let action = init.on_report(report, &mut s.sender);
                s.init = Some(init);
                if let Some(action) = action {
                    self.act(&mut s, action);
                }
            }
            if s.rumble_repeats > 0 && now - s.rumble_sent >= RUMBLE_PERIOD_MS {
                self.send_rumble(&mut s, now);
            }
            match parse(report) {
                Some(Report::State(state)) => {
                    let (left, right) =
                        s.init.as_ref().map_or((Stick::DEFAULT, Stick::DEFAULT), |i| {
                            (i.setup().left, i.setup().right)
                        });
                    // Labels, so that A confirms as on a Switch. Programs that read the
                    // controller itself have a layout setting of their own.
                    Some(convert(&state, &left, &right, Layout::Label))
                }
                _ => None,
            }
        };
        self.reports.push(report);
        if let Some(pad) = pad {
            self.link.publish(self, pad);
        }
    }

    pub fn rumble(&self, strong: u16, weak: u16) {
        let mut s = lock(&self.state);
        s.rumble = Rumble::new(strong, weak);
        s.rumble_repeats = RUMBLE_STOP_REPEATS;
        let now = self.now();
        self.send_rumble(&mut s, now);
    }

    fn send_rumble(&self, s: &mut State, now: u64) {
        let rumble = s.rumble;
        if rumble == Rumble::default() {
            s.rumble_repeats -= 1;
        }
        s.rumble_sent = now;
        let packet = s.sender.rumble(rumble);
        self.send(&packet);
    }

    fn send(&self, packet: &Packet) {
        if let Err(status) = self.send_bytes(packet.as_bytes(), std::ptr::null_mut()) {
            wdf::log(&format!("write failed: {status:#x}"));
        }
    }

    /// Sends without waiting. `origin` is completed together with the write.
    fn send_bytes(&self, data: &[u8], origin: WDFREQUEST) -> Result<(), NTSTATUS> {
        let hw = self.hardware.get().ok_or(STATUS_DEVICE_NOT_READY)?;
        let target = target_of(hw.output);
        let mut request: WDFREQUEST = std::ptr::null_mut();
        check(call!(WdfRequestCreate, std::ptr::null_mut(), target, &mut request))?;
        let result = (|| {
            let mut attributes = wdf::attributes();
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
            // SAFETY: the buffer has `len` bytes, at least `data.len()`.
            unsafe {
                std::ptr::write_bytes(buffer.cast::<u8>(), 0, len);
                std::ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast(), data.len());
            }
            check(call!(
                WdfUsbTargetPipeFormatRequestForWrite,
                hw.output,
                request,
                memory,
                std::ptr::null_mut()
            ))?;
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

impl hid::Device for Usb {
    fn descriptor(&self) -> &[u8] {
        self.hardware.get().map_or(&[], |h| &h.descriptor)
    }
    fn version(&self) -> u16 {
        self.hardware.get().map_or(0, |h| h.version)
    }
    fn strings(&self) -> &Strings {
        static NONE: Strings =
            Strings { manufacturer: String::new(), product: String::new(), serial: String::new() };
        self.hardware.get().map_or(&NONE, |h| &h.strings)
    }
    fn reports(&self) -> &Reports {
        &self.reports
    }
    fn write(&self, request: WDFREQUEST, mut report: Vec<u8>) {
        #[cfg(feature = "selftest")]
        if crate::selftest::command(&report, &self.link) {
            return hid::complete_write(request, report.len());
        }
        let now = self.now();
        if !lock(&self.state).guard.filter_output(&mut report, now) {
            return hid::complete_write(request, report.len());
        }
        call!(WdfRequestSetInformation, request, report.len() as u64);
        if let Err(status) = self.send_bytes(&report, request) {
            complete(request, status);
        }
    }
}

unsafe extern "C" fn write_done(
    request: WDFREQUEST,
    _: WDFIOTARGET,
    params: *mut WDF_REQUEST_COMPLETION_PARAMS,
    origin: WDFCONTEXT,
) {
    // SAFETY: the framework passes valid parameters.
    let status = unsafe { (*params).IoStatus.__bindgen_anon_1.Status };
    call!(WdfObjectDelete, request.cast());
    if !origin.is_null() {
        complete(origin.cast(), status);
    }
}

pub fn add(init: &mut *mut WDFDEVICE_INIT) -> Result<(), NTSTATUS> {
    let device = wdf::create_device(
        init,
        &USB,
        Some(cleanup),
        Some(prepare),
        Some(d0_entry),
        Some(d0_exit),
    )?;
    let mut config = zeroed_with_size!(WDF_TIMER_CONFIG);
    config.EvtTimerFunc = Some(timer_fired);
    let mut attributes = wdf::attributes();
    attributes.ParentObject = device.cast();
    let mut timer: WDFTIMER = std::ptr::null_mut();
    check(call!(WdfTimerCreate, &mut config, &mut attributes, &mut timer))?;
    let usb = Arc::new(Usb {
        link: Link::of(&wdf::device_id(device, &wdf::INSTANCE_ID)?),
        timer,
        started: Instant::now(),
        reports: Reports::new(device, 32)?,
        hardware: OnceLock::new(),
        state: Mutex::default(),
    });
    wdf::set_context(device.cast(), &USB, usb);
    hid::create_default_queue(device, control)
}

fn usb_of(device: WDFDEVICE) -> Option<Arc<Usb>> {
    wdf::context::<Usb>(device.cast(), &USB)
}

unsafe extern "C" fn control(queue: WDFQUEUE, request: WDFREQUEST, _: usize, _: usize, code: u32) {
    if let Some(usb) = usb_of(call!(WdfIoQueueGetDevice, queue)) {
        hid::handle(&*usb, request, code);
    }
}

unsafe extern "C" fn timer_fired(timer: WDFTIMER) {
    if let Some(usb) = usb_of(call!(WdfTimerGetParentObject, timer).cast()) {
        usb.on_timer();
    }
}

unsafe extern "C" fn prepare(device: WDFDEVICE, _: WDFCMRESLIST, _: WDFCMRESLIST) -> NTSTATUS {
    let Some(usb) = usb_of(device) else { return STATUS_DEVICE_NOT_READY };
    if usb.hardware.get().is_some() {
        return STATUS_SUCCESS;
    }
    match open_hardware(device) {
        Ok(hw) => {
            let _ = usb.hardware.set(hw);
            STATUS_SUCCESS
        }
        Err(status) => {
            wdf::log(&format!("USB setup failed: {status:#x}"));
            status
        }
    }
}

fn open_hardware(device: WDFDEVICE) -> Result<Hardware, NTSTATUS> {
    let mut config = zeroed_with_size!(WDF_USB_DEVICE_CREATE_CONFIG);
    config.USBDClientContractVersion = 0x602;
    let mut target: WDFUSBDEVICE = std::ptr::null_mut();
    check(call!(
        WdfUsbTargetDeviceCreateWithParameters,
        device,
        &mut config,
        std::ptr::null_mut(),
        &mut target
    ))?;
    let mut select = zeroed_with_size!(WDF_USB_DEVICE_SELECT_CONFIG_PARAMS);
    select.Type =
        _WdfUsbTargetDeviceSelectConfigType::WdfUsbTargetDeviceSelectConfigTypeSingleInterface;
    check(call!(WdfUsbTargetDeviceSelectConfig, target, std::ptr::null_mut(), &mut select))?;
    // SAFETY: this member is the one filled in for a single interface.
    let interface = unsafe { select.Types.SingleInterface };

    let (mut input, mut output) = (None, None);
    for i in 0..interface.NumberConfiguredPipes {
        let mut info = zeroed_with_size!(WDF_USB_PIPE_INFORMATION);
        let pipe =
            call!(WdfUsbInterfaceGetConfiguredPipe, interface.ConfiguredUsbInterface, i, &mut info);
        if info.PipeType == _WDF_USB_PIPE_TYPE::WdfUsbPipeTypeInterrupt {
            call!(WdfUsbTargetPipeSetNoMaximumPacketSizeCheck, pipe);
            let side = if info.EndpointAddress & 0x80 != 0 { &mut input } else { &mut output };
            side.get_or_insert(pipe);
        }
    }
    let (Some(input), Some(output)) = (input, output) else {
        return Err(STATUS_DEVICE_CONFIGURATION_ERROR);
    };

    let mut reader = zeroed_with_size!(WDF_USB_CONTINUOUS_READER_CONFIG);
    reader.TransferLength = PACKET_LEN;
    // More pending reads could complete out of order.
    reader.NumPendingReads = 1;
    reader.EvtUsbTargetPipeReadComplete = Some(read_done);
    reader.EvtUsbTargetPipeReadCompleteContext = device.cast();
    reader.EvtUsbTargetPipeReadersFailed = Some(readers_failed);
    check(call!(WdfUsbTargetPipeConfigContinuousReader, input, &mut reader))?;

    // SAFETY: a plain C structure.
    let mut dev: USB_DEVICE_DESCRIPTOR = unsafe { std::mem::zeroed() };
    call!(WdfUsbTargetDeviceGetDeviceDescriptor, target, &mut dev);
    Ok(Hardware {
        input,
        output,
        descriptor: report_descriptor(target)?,
        version: dev.bcdDevice,
        strings: Strings {
            manufacturer: string(target, dev.iManufacturer),
            product: string(target, dev.iProduct),
            serial: string(target, dev.iSerialNumber),
        },
    })
}

/// Passes on the controller's own HID descriptor, so programs see no change.
fn report_descriptor(target: WDFUSBDEVICE) -> Result<Vec<u8>, NTSTATUS> {
    let mut data = vec![0u8; 1024];
    // SAFETY: plain C unions; every byte pattern is valid.
    let (mut setup, mut memory): (WDF_USB_CONTROL_SETUP_PACKET, WDF_MEMORY_DESCRIPTOR) =
        unsafe { std::mem::zeroed() };
    // Standard GET_DESCRIPTOR(report) to interface 0. The framework fills in
    // the length.
    setup.Generic.Bytes = [0x81, 0x06, 0x00, 0x22, 0, 0, 0, 0];
    memory.Type = _WDF_MEMORY_DESCRIPTOR_TYPE::WdfMemoryDescriptorTypeBuffer;
    memory.u.BufferType.Buffer = data.as_mut_ptr().cast();
    memory.u.BufferType.Length = data.len() as u32;
    let mut len = 0;
    check(call!(
        WdfUsbTargetDeviceSendControlTransferSynchronously,
        target,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        &mut setup,
        &mut memory,
        &mut len
    ))?;
    data.truncate(len as usize);
    if data.is_empty() { Err(STATUS_DEVICE_CONFIGURATION_ERROR) } else { Ok(data) }
}

fn string(target: WDFUSBDEVICE, index: u8) -> String {
    const ENGLISH_US: u16 = 0x0409;
    let mut text = [0u16; 126];
    let mut len = text.len() as u16;
    let status = if index == 0 {
        return String::new();
    } else {
        call!(
            WdfUsbTargetDeviceQueryString,
            target,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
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

unsafe extern "C" fn read_done(_: WDFUSBPIPE, memory: WDFMEMORY, len: usize, device: WDFCONTEXT) {
    let buffer = call!(WdfMemoryGetBuffer, memory, std::ptr::null_mut());
    if len == 0 {
        return;
    }
    // SAFETY: the framework received `len` bytes into this buffer.
    let received = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), len) };
    // HidClass expects reports of full length.
    let mut report = [0; PACKET_LEN];
    let len = len.min(PACKET_LEN);
    report[..len].copy_from_slice(&received[..len]);
    #[cfg(feature = "selftest")]
    crate::selftest::press(&mut report);
    if let Some(usb) = usb_of(device.cast()) {
        usb.on_input(&report);
    }
}

/// Returning true makes the framework reset the pipe and read again.
unsafe extern "C" fn readers_failed(_: WDFUSBPIPE, status: NTSTATUS, _: i32) -> u8 {
    wdf::log(&format!("reading failed: {status:#x}"));
    1
}

unsafe extern "C" fn d0_entry(device: WDFDEVICE, _: WDF_POWER_DEVICE_STATE) -> NTSTATUS {
    let Some(usb) = usb_of(device) else { return STATUS_DEVICE_NOT_READY };
    let Some(hw) = usb.hardware.get() else { return STATUS_DEVICE_NOT_READY };
    let target = target_of(hw.input);
    if let Err(status) = check(call!(WdfIoTargetStart, target)) {
        return status;
    }
    let output = target_of(hw.output);
    if let Err(status) = check(call!(WdfIoTargetStart, output)) {
        return status;
    }
    usb.link.connect_usb(usb.clone());
    usb.start();
    STATUS_SUCCESS
}

unsafe extern "C" fn d0_exit(device: WDFDEVICE, _: WDF_POWER_DEVICE_STATE) -> NTSTATUS {
    let Some(usb) = usb_of(device) else { return STATUS_SUCCESS };
    // From here on, reports no longer reach the gamepad and rumble does not come in.
    usb.link.disconnect_usb(&usb);
    lock(&usb.state).deadline = None;
    let _ = call!(WdfTimerStop, usb.timer, 1);
    if let Some(hw) = usb.hardware.get() {
        for pipe in [hw.input, hw.output] {
            let target = target_of(pipe);
            call!(WdfIoTargetStop, target, _WDF_IO_TARGET_SENT_IO_ACTION::WdfIoTargetCancelSentIo);
        }
    }
    usb.reports.clear();
    STATUS_SUCCESS
}

unsafe extern "C" fn cleanup(device: WDFOBJECT) {
    wdf::drop_context::<Usb>(device, &USB);
}

/// `WdfUsbTargetPipeGetIoTarget` is this cast in wdfusb.h.
fn target_of(pipe: WDFUSBPIPE) -> WDFIOTARGET {
    pipe.cast()
}
