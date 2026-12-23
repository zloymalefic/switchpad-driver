// SPDX-License-Identifier: GPL-3.0-or-later
//! UMDF driver for the Switch Pro Controller. One DLL serves two devices:
//!
//! * `usb`: replaces HidUsb for the controller. Programs see the same device as
//!   before, except that they can no longer stop its reports.
//! * `pad`: a virtual gamepad. `xinputhid.sys` on top of it provides XInput.
//!
//! Both have the same VID and PID, so SDL and Steam use the first one and skip
//! the second one.

mod hid;
mod link;
mod pad;
mod player;
#[cfg(feature = "selftest")]
mod selftest;
mod usb;
mod wdf;

use wdk_sys::{
    NTSTATUS, PCUNICODE_STRING, PDRIVER_OBJECT, STATUS_SUCCESS, WDF_DRIVER_CONFIG, WDFDEVICE_INIT,
    WDFDRIVER,
};

/// # Safety
/// Called by the framework with valid pointers.
#[unsafe(export_name = "DriverEntry")]
pub unsafe extern "system" fn driver_entry(
    driver: PDRIVER_OBJECT,
    registry_path: PCUNICODE_STRING,
) -> NTSTATUS {
    std::panic::set_hook(Box::new(|info| wdf::log(&format!("panic: {info}"))));
    let none = std::ptr::null_mut();
    // SAFETY: the pointers come from the framework.
    unsafe {
        let mut config = wdf::zeroed_with_size!(WDF_DRIVER_CONFIG);
        config.EvtDriverDeviceAdd = Some(device_add);
        wdf::call!(WdfDriverCreate, driver, registry_path, none, &mut config, std::ptr::null_mut())
    }
}

unsafe extern "C" fn device_add(_: WDFDRIVER, init: *mut WDFDEVICE_INIT) -> NTSTATUS {
    // SAFETY: the framework calls this once for each device.
    let init = unsafe { wdf::DeviceInit::new(init) };
    let result = init.hardware_id().and_then(|id| {
        if id.to_ascii_uppercase().starts_with("USB\\") { usb::add(init) } else { pad::add(init) }
    });
    match result {
        Ok(()) => STATUS_SUCCESS,
        Err(status) => {
            wdf::log(&format!("device_add failed: {status:#x}"));
            status
        }
    }
}
