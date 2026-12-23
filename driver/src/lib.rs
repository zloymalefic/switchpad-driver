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
#[cfg(feature = "selftest")]
mod selftest;
mod usb;
mod wdf;

use wdf::{call, check, zeroed_with_size};
use wdk_sys::{
    DEVICE_REGISTRY_PROPERTY, NTSTATUS, PCUNICODE_STRING, PDRIVER_OBJECT, STATUS_SUCCESS,
    WDF_DRIVER_CONFIG, WDFDEVICE_INIT, WDFDRIVER,
};

/// # Safety
/// Called by the framework with valid pointers.
#[unsafe(export_name = "DriverEntry")]
pub unsafe extern "system" fn driver_entry(
    driver: PDRIVER_OBJECT,
    registry_path: PCUNICODE_STRING,
) -> NTSTATUS {
    std::panic::set_hook(Box::new(|info| wdf::log(&format!("panic: {info}"))));
    let mut config: WDF_DRIVER_CONFIG = zeroed_with_size!(WDF_DRIVER_CONFIG);
    config.EvtDriverDeviceAdd = Some(device_add);
    call!(
        WdfDriverCreate,
        driver,
        registry_path,
        std::ptr::null_mut(),
        &mut config,
        std::ptr::null_mut()
    )
}

unsafe extern "C" fn device_add(_: WDFDRIVER, mut init: *mut WDFDEVICE_INIT) -> NTSTATUS {
    // The HID minidriver itself is Microsoft's MsHidUmdf.sys above this one.
    call!(WdfFdoInitSetFilter, init);
    let result = hardware_id(init).and_then(|id| {
        if id.to_ascii_uppercase().starts_with("USB\\") {
            usb::add(&mut init)
        } else {
            pad::add(&mut init)
        }
    });
    match result {
        Ok(()) => STATUS_SUCCESS,
        Err(status) => {
            wdf::log(&format!("device_add failed: {status:#x}"));
            status
        }
    }
}

fn hardware_id(init: *mut WDFDEVICE_INIT) -> Result<String, NTSTATUS> {
    const HARDWARE_ID: i32 = DEVICE_REGISTRY_PROPERTY::DevicePropertyHardwareID;
    let mut buffer = [0u16; 512];
    let mut len = 0;
    check(call!(
        WdfFdoInitQueryProperty,
        init,
        HARDWARE_ID,
        std::mem::size_of_val(&buffer) as u32,
        buffer.as_mut_ptr().cast(),
        &mut len
    ))?;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..end]))
}
