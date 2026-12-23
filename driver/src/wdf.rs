// SPDX-License-Identifier: GPL-3.0-or-later
//! A typed layer over the framework's C interface. All unsafe code of the driver
//! is here, in `wdf/usb.rs` and at the two entry points in `lib.rs`.
//!
//! Handles are only made here, from what the framework returned. The framework
//! deletes a device's objects after `Driver::power_down` and the last callback of
//! that device. A handle must not be used after that, which is what `link.rs`
//! takes care of for calls between two devices.

pub mod usb;

use std::{
    ffi::{CStr, CString},
    marker::PhantomData,
    mem::ManuallyDrop,
    sync::Arc,
};

use wdk_sys::{
    _WDF_EXECUTION_LEVEL, _WDF_IO_QUEUE_DISPATCH_TYPE, _WDF_SYNCHRONIZATION_SCOPE, _WDF_TRI_STATE,
    DEVICE_REGISTRY_PROPERTY, DEVPROP_TYPE_STRING, DEVPROPKEY, GUID, KEY_READ, NTSTATUS, PVOID,
    STATUS_DEVICE_NOT_READY, STATUS_OBJECT_TYPE_MISMATCH, STATUS_SUCCESS, STATUS_UNSUCCESSFUL,
    UNICODE_STRING, WDF_DEVICE_PROPERTY_DATA, WDF_IO_QUEUE_CONFIG, WDF_OBJECT_ATTRIBUTES,
    WDF_OBJECT_CONTEXT_TYPE_INFO, WDF_PNPPOWER_EVENT_CALLBACKS, WDF_POWER_DEVICE_STATE,
    WDF_TIMER_CONFIG, WDFCMRESLIST, WDFDEVICE, WDFDEVICE_INIT, WDFKEY, WDFOBJECT, WDFQUEUE,
    WDFREQUEST, WDFTIMER, windows::OutputDebugStringA,
};

/// A framework function. Needs an unsafe block.
macro_rules! call {
    ($name:ident $(, $arg:expr)* $(,)?) => {
        wdk_sys::call_unsafe_wdf_function_binding!($name $(, $arg)*)
    };
}
pub(crate) use call;

/// A zeroed structure whose `Size` member is filled in, like the C `_INIT`
/// functions do. Only for plain C structures. Needs an unsafe block.
macro_rules! zeroed_with_size {
    ($t:ty) => {{
        let mut value: $t = std::mem::zeroed();
        value.Size = size_of::<$t>() as u32;
        value
    }};
}
pub(crate) use zeroed_with_size;

pub type Result<T> = std::result::Result<T, NTSTATUS>;

fn check(status: NTSTATUS) -> Result<()> {
    if status >= 0 { Ok(()) } else { Err(status) }
}

fn status(result: Result<()>) -> NTSTATUS {
    result.err().unwrap_or(STATUS_SUCCESS)
}

pub fn log(message: &str) {
    if let Ok(text) = CString::new(format!("SwitchPad: {message}\n")) {
        // SAFETY: the string is valid and terminated.
        unsafe { OutputDebugStringA(text.as_ptr()) };
    }
}

fn until_nul(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

fn attributes() -> WDF_OBJECT_ATTRIBUTES {
    // SAFETY: a plain C structure.
    let mut a = unsafe { zeroed_with_size!(WDF_OBJECT_ATTRIBUTES) };
    a.ExecutionLevel = _WDF_EXECUTION_LEVEL::WdfExecutionLevelInheritFromParent;
    a.SynchronizationScope = _WDF_SYNCHRONIZATION_SCOPE::WdfSynchronizationScopeInheritFromParent;
    a
}

/// Names the context of a device whose state is a `T`. Must be a static that is
/// given itself: `static X: ContextType<T> = ContextType::new(c"X", &X);`
pub struct ContextType<T> {
    info: WDF_OBJECT_CONTEXT_TYPE_INFO,
    state: PhantomData<fn() -> T>,
}
// SAFETY: never modified; the framework only reads it.
unsafe impl<T> Sync for ContextType<T> {}

impl<T> ContextType<T> {
    /// As in the C macros, `UniqueType` points to the structure itself.
    pub const fn new(name: &'static CStr, this: &'static Self) -> Self {
        let info = WDF_OBJECT_CONTEXT_TYPE_INFO {
            Size: size_of::<WDF_OBJECT_CONTEXT_TYPE_INFO>() as u32,
            ContextName: name.as_ptr().cast_mut(),
            ContextSize: size_of::<*const T>(),
            UniqueType: &raw const this.info,
            EvtDriverGetUniqueContextType: None,
        };
        Self { info, state: PhantomData }
    }
}

/// The state of a device and what happens to it. The framework calls `prepare`,
/// then `power_up` and `power_down` in turns.
pub trait Driver: Send + Sync + Sized + 'static {
    const CONTEXT: &'static ContextType<Self>;

    fn prepare(&self, _device: Device) -> Result<()> {
        Ok(())
    }
    fn power_up(self: &Arc<Self>, device: Device) -> Result<()>;
    fn power_down(&self);
    fn control(&self, request: Request, code: u32);
    fn timer(&self) {}
}

/// Null if the state of the device is not a `T`.
///
/// # Safety
/// `object` is a live device.
unsafe fn slot<T: Driver>(object: WDFOBJECT) -> *mut *const T {
    // SAFETY: by the contract. The framework looks for the context by its type.
    unsafe { call!(WdfObjectGetTypedContextWorker, object, &T::CONTEXT.info) }.cast()
}

/// # Safety
/// As for `slot`.
unsafe fn state<T: Driver>(object: WDFOBJECT) -> Result<Arc<T>> {
    // SAFETY: the slot has room for one pointer and starts zeroed. After that it
    // holds a pointer that owns one reference, until `on_cleanup`, the last callback of the device.
    unsafe {
        let slot = slot::<T>(object);
        if slot.is_null() || slot.read().is_null() {
            return Err(STATUS_DEVICE_NOT_READY);
        }
        let raw = slot.read();
        Arc::increment_strong_count(raw);
        Ok(Arc::from_raw(raw))
    }
}

unsafe extern "C" fn on_cleanup<T: Driver>(object: WDFOBJECT) {
    // SAFETY: called once by the framework for a device of this type.
    unsafe {
        let raw = slot::<T>(object).replace(std::ptr::null());
        if !raw.is_null() {
            drop(Arc::from_raw(raw));
        }
    }
}

unsafe extern "C" fn on_prepare<T: Driver>(
    device: WDFDEVICE,
    _: WDFCMRESLIST,
    _: WDFCMRESLIST,
) -> NTSTATUS {
    // SAFETY: only registered for devices of this type.
    status(unsafe { state::<T>(device.cast()) }.and_then(|s| s.prepare(Device(device))))
}

unsafe extern "C" fn on_power_up<T: Driver>(
    device: WDFDEVICE,
    _: WDF_POWER_DEVICE_STATE,
) -> NTSTATUS {
    // SAFETY: only registered for devices of this type.
    status(unsafe { state::<T>(device.cast()) }.and_then(|s| s.power_up(Device(device))))
}

unsafe extern "C" fn on_power_down<T: Driver>(
    device: WDFDEVICE,
    _: WDF_POWER_DEVICE_STATE,
) -> NTSTATUS {
    // SAFETY: only registered for devices of this type.
    if let Ok(state) = unsafe { state::<T>(device.cast()) } {
        state.power_down();
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn on_control<T: Driver>(
    queue: WDFQUEUE,
    request: WDFREQUEST,
    _: usize,
    _: usize,
    code: u32,
) {
    let request = Request(request);
    // SAFETY: the queue is live and belongs to a device of this type.
    match unsafe { state::<T>(call!(WdfIoQueueGetDevice, queue).cast()) } {
        Ok(state) => state.control(request, code),
        Err(status) => request.complete(status),
    }
}

unsafe extern "C" fn on_timer<T: Driver>(timer: WDFTIMER) {
    // SAFETY: the parent of the timer is a device of this type, see `Timer::new`.
    if let Ok(state) = unsafe { state::<T>(call!(WdfTimerGetParentObject, timer)) } {
        state.timer();
    }
}

/// A device that is about to be created.
pub struct DeviceInit(*mut WDFDEVICE_INIT);

impl DeviceInit {
    /// # Safety
    /// `init` is the argument of `EvtDriverDeviceAdd`, and this is called once.
    pub unsafe fn new(init: *mut WDFDEVICE_INIT) -> Self {
        // The HID minidriver itself is Microsoft's MsHidUmdf.sys above this one.
        // SAFETY: by the contract.
        unsafe { call!(WdfFdoInitSetFilter, init) };
        Self(init)
    }

    pub fn hardware_id(&self) -> Result<String> {
        const HARDWARE_ID: i32 = DEVICE_REGISTRY_PROPERTY::DevicePropertyHardwareID;
        let mut buffer = [0u16; 512];
        let mut len = 0;
        // SAFETY: the buffer is as long as stated.
        check(unsafe {
            call!(
                WdfFdoInitQueryProperty,
                self.0,
                HARDWARE_ID,
                size_of_val(&buffer) as u32,
                buffer.as_mut_ptr().cast(),
                &mut len
            )
        })?;
        Ok(until_nul(&buffer))
    }

    /// Creates the device, its state and its default queue.
    pub fn create<T: Driver>(mut self, build: impl FnOnce(Device) -> Result<T>) -> Result<()> {
        let mut attributes = attributes();
        attributes.EvtCleanupCallback = Some(on_cleanup::<T>);
        attributes.ContextTypeInfo = &T::CONTEXT.info;
        let mut device: WDFDEVICE = std::ptr::null_mut();
        // SAFETY: `init` is valid until the device is created, and it is not used
        // after that. The callbacks are for this type of state.
        check(unsafe {
            let mut power = zeroed_with_size!(WDF_PNPPOWER_EVENT_CALLBACKS);
            power.EvtDevicePrepareHardware = Some(on_prepare::<T>);
            power.EvtDeviceD0Entry = Some(on_power_up::<T>);
            power.EvtDeviceD0Exit = Some(on_power_down::<T>);
            call!(WdfDeviceInitSetPnpPowerEventCallbacks, self.0, &mut power);
            call!(WdfDeviceCreate, &mut self.0, &mut attributes, &mut device)
        })?;
        let state = Arc::new(build(Device(device))?);
        // SAFETY: the device was just created with this context type. No callback
        // that reads the slot has run yet.
        unsafe { slot::<T>(device.cast()).write(Arc::into_raw(state)) };

        let mut config = queue_config(_WDF_IO_QUEUE_DISPATCH_TYPE::WdfIoQueueDispatchParallel);
        config.DefaultQueue = 1;
        config.Settings.Parallel.NumberOfPresentedRequests = u32::MAX;
        config.EvtIoDeviceControl = Some(on_control::<T>);
        // SAFETY: the device is live.
        check(unsafe {
            let none = std::ptr::null_mut();
            call!(WdfIoQueueCreate, device, &mut config, none, std::ptr::null_mut())
        })
    }
}

/// `DEVPKEY_Device_InstanceId` in devpkey.h.
pub const INSTANCE_ID: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        Data1: 0x78C3_4FC8,
        Data2: 0x104A,
        Data3: 0x4ACA,
        Data4: [0x9E, 0xA4, 0x52, 0x4D, 0x52, 0x99, 0x6E, 0x57],
    },
    pid: 256,
};
/// `DEVPKEY_Device_Parent` in devpkey.h: the instance ID of the parent.
pub const PARENT: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        Data1: 0x4340_A6C5,
        Data2: 0x93FA,
        Data3: 0x4706,
        Data4: [0x97, 0x2C, 0x7B, 0x64, 0x80, 0x08, 0xA5, 0xA7],
    },
    pid: 8,
};

#[derive(Clone, Copy)]
pub struct Device(WDFDEVICE);

impl Device {
    /// Reads a property that holds a device instance ID.
    pub fn id(self, key: &DEVPROPKEY) -> Result<String> {
        // Windows limits instance IDs to 200 characters (MAX_DEVICE_ID_LEN).
        let mut buffer = [0u16; 201];
        let (mut len, mut kind) = (0, 0);
        // SAFETY: the device is live, the buffer is as long as stated.
        check(unsafe {
            let mut data = zeroed_with_size!(WDF_DEVICE_PROPERTY_DATA);
            data.PropertyKey = key;
            call!(
                WdfDeviceQueryPropertyEx,
                self.0,
                &mut data,
                size_of_val(&buffer) as u32,
                buffer.as_mut_ptr().cast(),
                &mut len,
                &mut kind
            )
        })
        .inspect_err(|e| log(&format!("no device ID, property {}: {e:#x}", key.pid)))?;
        if kind != DEVPROP_TYPE_STRING {
            return Err(STATUS_OBJECT_TYPE_MISMATCH);
        }
        Ok(until_nul(&buffer))
    }

    /// A number from the `Parameters` key of the driver, if it is there.
    pub fn setting(self, name: &str) -> Option<u32> {
        let mut text: Vec<u16> = name.encode_utf16().collect();
        let bytes = u16::try_from(size_of_val(&text[..])).ok()?;
        let mut name =
            UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: text.as_mut_ptr() };
        let mut key: WDFKEY = std::ptr::null_mut();
        let mut value = 0;
        // SAFETY: the device is live, `name` points to `text`, and the key is
        // closed once.
        unsafe {
            let driver = call!(WdfDeviceGetDriver, self.0);
            let none = std::ptr::null_mut();
            check(call!(WdfDriverOpenParametersRegistryKey, driver, KEY_READ, none, &mut key))
                .ok()?;
            let status = call!(WdfRegistryQueryULong, key, &mut name, &mut value);
            call!(WdfRegistryClose, key);
            check(status).ok()?;
        }
        Some(value)
    }
}

fn queue_config(dispatch: i32) -> WDF_IO_QUEUE_CONFIG {
    // SAFETY: a plain C structure.
    let mut config = unsafe { zeroed_with_size!(WDF_IO_QUEUE_CONFIG) };
    // For a filter this means: not managed. HidClass holds back requests itself.
    config.PowerManaged = _WDF_TRI_STATE::WdfUseDefault;
    config.DispatchType = dispatch;
    config
}

/// Holds requests until somebody asks for them.
pub struct Queue(WDFQUEUE);
// SAFETY: framework handles may be used from any thread.
unsafe impl Send for Queue {}
// SAFETY: as above.
unsafe impl Sync for Queue {}

impl Queue {
    pub fn new(device: Device) -> Result<Self> {
        let mut config = queue_config(_WDF_IO_QUEUE_DISPATCH_TYPE::WdfIoQueueDispatchManual);
        let mut queue: WDFQUEUE = std::ptr::null_mut();
        // SAFETY: the device is live.
        check(unsafe {
            call!(WdfIoQueueCreate, device.0, &mut config, std::ptr::null_mut(), &mut queue)
        })?;
        Ok(Self(queue))
    }

    pub fn next(&self) -> Option<Request> {
        let mut request: WDFREQUEST = std::ptr::null_mut();
        // SAFETY: the queue is live.
        check(unsafe { call!(WdfIoQueueRetrieveNextRequest, self.0, &mut request) }).ok()?;
        Some(Request(request))
    }
}

/// A request that this driver has to complete, exactly once. One that is dropped
/// is completed with an error.
pub struct Request(WDFREQUEST);

impl Drop for Request {
    fn drop(&mut self) {
        // SAFETY: the request is owned, and dropped once.
        unsafe { call!(WdfRequestComplete, self.0, STATUS_UNSUCCESSFUL) };
    }
}

impl Request {
    fn into_raw(self) -> WDFREQUEST {
        ManuallyDrop::new(self).0
    }

    pub fn complete(self, status: NTSTATUS) {
        // SAFETY: the request is owned and given up here.
        unsafe { call!(WdfRequestComplete, self.into_raw(), status) };
    }

    /// Sets the number of transferred bytes to report on completion.
    pub fn set_len(&self, len: usize) {
        // SAFETY: the request is owned.
        unsafe { call!(WdfRequestSetInformation, self.0, len as u64) };
    }

    /// Completes the request with `data` as its output.
    pub fn complete_with(self, data: &[u8]) {
        let mut buffer: PVOID = std::ptr::null_mut();
        let none = std::ptr::null_mut();
        // SAFETY: the request is owned. The framework checks that the buffer has room
        // for `data.len()` bytes.
        let status = unsafe {
            let status =
                call!(WdfRequestRetrieveOutputBuffer, self.0, data.len(), &mut buffer, none);
            if status >= 0 {
                std::ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast(), data.len());
            }
            status
        };
        if status >= 0 {
            self.set_len(data.len());
        }
        self.complete(status);
    }

    pub fn input(&self) -> Result<&[u8]> {
        let mut buffer: PVOID = std::ptr::null_mut();
        let mut len = 0;
        // SAFETY: the request is owned, so the buffer stays until it is completed,
        // which takes `self`. The framework returned `len` readable bytes.
        unsafe {
            check(call!(WdfRequestRetrieveInputBuffer, self.0, 1, &mut buffer, &mut len))?;
            Ok(std::slice::from_raw_parts(buffer.cast::<u8>(), len))
        }
    }

    pub fn forward(self, queue: &Queue) {
        // SAFETY: both are live. On success the queue owns the request.
        match check(unsafe { call!(WdfRequestForwardToIoQueue, self.0, queue.0) }) {
            Ok(()) => _ = self.into_raw(),
            Err(status) => self.complete(status),
        }
    }
}

pub struct Timer(WDFTIMER);
// SAFETY: framework handles may be used from any thread.
unsafe impl Send for Timer {}
// SAFETY: as above.
unsafe impl Sync for Timer {}

impl Timer {
    /// Calls `T::timer` if the state of the device is a `T`.
    pub fn new<T: Driver>(device: Device) -> Result<Self> {
        let mut attributes = attributes();
        attributes.ParentObject = device.0.cast();
        let mut timer: WDFTIMER = std::ptr::null_mut();
        // SAFETY: the device is live.
        check(unsafe {
            let mut config = zeroed_with_size!(WDF_TIMER_CONFIG);
            config.EvtTimerFunc = Some(on_timer::<T>);
            call!(WdfTimerCreate, &mut config, &mut attributes, &mut timer)
        })?;
        Ok(Self(timer))
    }

    /// Fires once, `ms` from now. Replaces an earlier start.
    pub fn start(&self, ms: u64) {
        // Relative time in units of 100 ns.
        let due = -(ms.min(u64::from(u32::MAX)) as i64) * 10_000;
        // SAFETY: the timer is live.
        let _ = unsafe { call!(WdfTimerStart, self.0, due) };
    }

    /// Returns after a running callback has finished.
    pub fn stop(&self) {
        // SAFETY: the timer is live.
        let _ = unsafe { call!(WdfTimerStop, self.0, 1) };
    }
}
