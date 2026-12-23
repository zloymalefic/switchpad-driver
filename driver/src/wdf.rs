// SPDX-License-Identifier: GPL-3.0-or-later
//! Small helpers around the framework's C interface.

use std::{ffi::CString, sync::Arc};

use wdk_sys::{
    _WDF_EXECUTION_LEVEL, _WDF_SYNCHRONIZATION_SCOPE, NTSTATUS, PFN_WDF_DEVICE_D0_ENTRY,
    PFN_WDF_DEVICE_D0_EXIT, PFN_WDF_DEVICE_PREPARE_HARDWARE, PFN_WDF_OBJECT_CONTEXT_CLEANUP, PVOID,
    WDF_OBJECT_ATTRIBUTES, WDF_OBJECT_CONTEXT_TYPE_INFO, WDF_PNPPOWER_EVENT_CALLBACKS, WDFDEVICE,
    WDFDEVICE_INIT, WDFOBJECT, WDFREQUEST, windows::OutputDebugStringA,
};

/// Calls a framework function. All handles passed in this crate come from the
/// framework and are used within their lifetime.
macro_rules! call {
    ($name:ident $(, $arg:expr)* $(,)?) => {
        // SAFETY: see above; buffers are valid for the length given with them.

        unsafe { wdk_sys::call_unsafe_wdf_function_binding!($name $(, $arg)*) }
    };
}
pub(crate) use call;

/// A zeroed structure whose `Size` member is filled in, like the C `_INIT`
/// functions do.
macro_rules! zeroed_with_size {
    ($t:ty) => {{
        // SAFETY: these are plain C structures, zero is valid for every member.
        let mut value: $t = unsafe { std::mem::zeroed() };
        value.Size = std::mem::size_of::<$t>() as u32;
        value
    }};
}
pub(crate) use zeroed_with_size;

pub fn check(status: NTSTATUS) -> Result<(), NTSTATUS> {
    if status >= 0 { Ok(()) } else { Err(status) }
}

pub fn log(message: &str) {
    if let Ok(text) = CString::new(format!("SwitchPad: {message}\n")) {
        // SAFETY: the string is valid and terminated.
        unsafe { OutputDebugStringA(text.as_ptr()) };
    }
}

pub fn attributes() -> WDF_OBJECT_ATTRIBUTES {
    let mut a = zeroed_with_size!(WDF_OBJECT_ATTRIBUTES);
    a.ExecutionLevel = _WDF_EXECUTION_LEVEL::WdfExecutionLevelInheritFromParent;
    a.SynchronizationScope = _WDF_SYNCHRONIZATION_SCOPE::WdfSynchronizationScopeInheritFromParent;
    a
}

pub struct TypeInfo(pub WDF_OBJECT_CONTEXT_TYPE_INFO);
// SAFETY: never modified; the framework only reads it.
unsafe impl Sync for TypeInfo {}

/// Declares the type of a context that holds one pointer. As in the C macros,
/// `UniqueType` points to the structure itself.
macro_rules! context_type {
    ($name:ident, $text:literal) => {
        static $name: crate::wdf::TypeInfo =
            crate::wdf::TypeInfo(wdk_sys::WDF_OBJECT_CONTEXT_TYPE_INFO {
                Size: size_of::<wdk_sys::WDF_OBJECT_CONTEXT_TYPE_INFO>() as u32,
                ContextName: $text.as_ptr().cast_mut(),
                ContextSize: size_of::<wdk_sys::PVOID>(),
                UniqueType: &raw const $name.0,
                EvtDriverGetUniqueContextType: None,
            });
    };
}
pub(crate) use context_type;

pub fn create_device(
    init: &mut *mut WDFDEVICE_INIT,
    info: &'static TypeInfo,
    cleanup: PFN_WDF_OBJECT_CONTEXT_CLEANUP,
    prepare: PFN_WDF_DEVICE_PREPARE_HARDWARE,
    d0_entry: PFN_WDF_DEVICE_D0_ENTRY,
    d0_exit: PFN_WDF_DEVICE_D0_EXIT,
) -> Result<WDFDEVICE, NTSTATUS> {
    let mut power = zeroed_with_size!(WDF_PNPPOWER_EVENT_CALLBACKS);
    power.EvtDevicePrepareHardware = prepare;
    power.EvtDeviceD0Entry = d0_entry;
    power.EvtDeviceD0Exit = d0_exit;
    call!(WdfDeviceInitSetPnpPowerEventCallbacks, *init, &mut power);
    let mut a = attributes();
    a.EvtCleanupCallback = cleanup;
    a.ContextTypeInfo = &info.0;
    let mut device: WDFDEVICE = std::ptr::null_mut();
    check(call!(WdfDeviceCreate, init, &mut a, &mut device))?;
    Ok(device)
}

/// Stores an `Arc` in the context of a framework object. Balance with
/// `drop_context` in the object's cleanup callback.
pub fn set_context<T>(object: WDFOBJECT, info: &'static TypeInfo, value: Arc<T>) {
    let slot = call!(WdfObjectGetTypedContextWorker, object, &info.0).cast::<*const T>();
    // SAFETY: the context has room for one pointer, see `type_info`.
    unsafe { slot.write(Arc::into_raw(value)) };
}

pub fn context<T>(object: WDFOBJECT, info: &'static TypeInfo) -> Option<Arc<T>> {
    let slot = call!(WdfObjectGetTypedContextWorker, object, &info.0).cast::<*const T>();
    // SAFETY: zero until `set_context`, then a pointer that owns one reference.
    unsafe {
        let raw = slot.read();
        if raw.is_null() {
            return None;
        }
        Arc::increment_strong_count(raw);
        Some(Arc::from_raw(raw))
    }
}

pub fn drop_context<T>(object: WDFOBJECT, info: &'static TypeInfo) {
    let slot = call!(WdfObjectGetTypedContextWorker, object, &info.0).cast::<*const T>();
    // SAFETY: as in `context`; the slot is cleared so this happens once.
    unsafe {
        let raw = slot.replace(std::ptr::null());
        if !raw.is_null() {
            drop(Arc::from_raw(raw));
        }
    }
}

pub fn complete(request: WDFREQUEST, status: NTSTATUS) {
    call!(WdfRequestComplete, request, status);
}

/// Completes the request with `data` as its output.
pub fn complete_with(request: WDFREQUEST, data: &[u8]) {
    let mut buffer: PVOID = std::ptr::null_mut();
    let status = call!(
        WdfRequestRetrieveOutputBuffer,
        request,
        data.len(),
        &mut buffer,
        std::ptr::null_mut()
    );
    if status >= 0 {
        // SAFETY: the framework checked that the buffer holds `data.len()`.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast(), data.len()) };
        call!(WdfRequestSetInformation, request, data.len() as u64);
    }
    complete(request, status);
}

pub fn input(request: WDFREQUEST) -> Result<Vec<u8>, NTSTATUS> {
    let mut buffer: PVOID = std::ptr::null_mut();
    let mut len = 0;
    check(call!(WdfRequestRetrieveInputBuffer, request, 1, &mut buffer, &mut len))?;
    // SAFETY: the framework returned a readable buffer of `len` bytes.
    Ok(unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), len) }.to_vec())
}
