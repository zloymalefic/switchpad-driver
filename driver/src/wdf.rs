// SPDX-License-Identifier: GPL-3.0-or-later
//! Small helpers around the framework's C interface.

use std::{ffi::CString, sync::Arc};

use wdk_sys::{
    _WDF_EXECUTION_LEVEL, _WDF_SYNCHRONIZATION_SCOPE, DEVPROP_TYPE_STRING, DEVPROPKEY, GUID,
    NTSTATUS, PFN_WDF_DEVICE_D0_ENTRY, PFN_WDF_DEVICE_D0_EXIT, PFN_WDF_DEVICE_PREPARE_HARDWARE,
    PFN_WDF_OBJECT_CONTEXT_CLEANUP, PVOID, STATUS_OBJECT_TYPE_MISMATCH, WDF_DEVICE_PROPERTY_DATA,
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

/// Reads a property that holds a device instance ID.
pub fn device_id(device: WDFDEVICE, key: &DEVPROPKEY) -> Result<String, NTSTATUS> {
    let mut data = zeroed_with_size!(WDF_DEVICE_PROPERTY_DATA);
    data.PropertyKey = key;
    // Windows limits instance IDs to 200 characters (MAX_DEVICE_ID_LEN).
    let mut buffer = [0u16; 201];
    let (mut len, mut kind) = (0, 0);
    let status = call!(
        WdfDeviceQueryPropertyEx,
        device,
        &mut data,
        size_of_val(&buffer) as u32,
        buffer.as_mut_ptr().cast(),
        &mut len,
        &mut kind
    );
    if let Err(status) = check(status) {
        log(&format!("no device ID, property {}: {status:#x}", key.pid));
        return Err(status);
    }
    if kind != DEVPROP_TYPE_STRING {
        return Err(STATUS_OBJECT_TYPE_MISMATCH);
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..end]))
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
