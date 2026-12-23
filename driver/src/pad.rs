// SPDX-License-Identifier: GPL-3.0-or-later
//! Virtual gamepad below `xinputhid.sys`.

use std::sync::{Arc, Mutex};

use switchpad_core::xinput::{Gamepad, HID_REPORT_LEN, guide_report, hid_report, parse_rumble};
use wdk_sys::{
    NTSTATUS, STATUS_DEVICE_NOT_READY, STATUS_SUCCESS, WDF_POWER_DEVICE_STATE, WDFDEVICE,
    WDFDEVICE_INIT, WDFOBJECT, WDFQUEUE, WDFREQUEST,
};

use crate::{
    hid::{self, Reports, Strings},
    link::{Link, lock},
    wdf::{self, call, context_type},
};

context_type!(PAD, c"SwitchPadGamepad");

/// Xbox One gamepad over Bluetooth. The layout is the one published in
/// https://github.com/aisk/WinStadia (GPL-3.0), without its extra collections.
#[rustfmt::skip]
const DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x05, 0xA1, 0x01,             // Generic Desktop, Game Pad
    0x85, 0x01,                                     //  Report 1
    0x09, 0x01, 0xA1, 0x00, 0x09, 0x30, 0x09, 0x31, //  X, Y
    0x15, 0x00, 0x27, 0xFF, 0xFF, 0x00, 0x00, 0x95, 0x02, 0x75, 0x10, 0x81, 0x02, 0xC0,
    0x09, 0x01, 0xA1, 0x00, 0x09, 0x33, 0x09, 0x34, //  Rx, Ry
    0x15, 0x00, 0x27, 0xFF, 0xFF, 0x00, 0x00, 0x95, 0x02, 0x75, 0x10, 0x81, 0x02, 0xC0,
    0x05, 0x01, 0x09, 0x32,                         //  Z, 10 bits and padding
    0x15, 0x00, 0x26, 0xFF, 0x03, 0x95, 0x01, 0x75, 0x0A, 0x81, 0x02,
    0x15, 0x00, 0x25, 0x00, 0x75, 0x06, 0x95, 0x01, 0x81, 0x03,
    0x05, 0x01, 0x09, 0x35,                         //  Rz, 10 bits and padding
    0x15, 0x00, 0x26, 0xFF, 0x03, 0x95, 0x01, 0x75, 0x0A, 0x81, 0x02,
    0x15, 0x00, 0x25, 0x00, 0x75, 0x06, 0x95, 0x01, 0x81, 0x03,
    0x05, 0x01, 0x09, 0x39,                         //  Hat, 4 bits and padding
    0x15, 0x01, 0x25, 0x08, 0x35, 0x00, 0x46, 0x3B, 0x01, 0x66, 0x14, 0x00,
    0x75, 0x04, 0x95, 0x01, 0x81, 0x42,
    0x75, 0x04, 0x95, 0x01, 0x15, 0x00, 0x25, 0x00, 0x35, 0x00, 0x45, 0x00, 0x65, 0x00, 0x81, 0x03,
    0x05, 0x09, 0x19, 0x01, 0x29, 0x0A,             //  10 buttons and padding
    0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x0A, 0x81, 0x02,
    0x15, 0x00, 0x25, 0x00, 0x75, 0x06, 0x95, 0x01, 0x81, 0x03,
    0x05, 0x01, 0x09, 0x80, 0x85, 0x02, 0xA1, 0x00, //  Report 2: Xbox button (System Main Menu)
    0x09, 0x85, 0x15, 0x00, 0x25, 0x01, 0x95, 0x01, 0x75, 0x01, 0x81, 0x02,
    0x15, 0x00, 0x25, 0x00, 0x75, 0x07, 0x95, 0x01, 0x81, 0x03, 0xC0,
    0x05, 0x0F, 0x09, 0x21, 0x85, 0x03, 0xA1, 0x02, //  Report 3: vibration
    0x09, 0x97, 0x15, 0x00, 0x25, 0x01, 0x75, 0x04, 0x95, 0x01, 0x91, 0x02,
    0x15, 0x00, 0x25, 0x00, 0x75, 0x04, 0x95, 0x01, 0x91, 0x03,
    0x09, 0x70, 0x15, 0x00, 0x25, 0x64, 0x75, 0x08, 0x95, 0x04, 0x91, 0x02,
    0x09, 0x50, 0x66, 0x01, 0x10, 0x55, 0x0E,
    0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x01, 0x91, 0x02,
    0x09, 0xA7, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x01, 0x91, 0x02,
    0x65, 0x00, 0x55, 0x00,
    0x09, 0x7C, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x01, 0x91, 0x02,
    0xC0, 0xC0,
];

pub struct Pad {
    #[cfg(feature = "selftest")]
    device: WDFDEVICE,
    link: Arc<Link>,
    reports: Reports,
    strings: Strings,
    last: Mutex<Option<([u8; HID_REPORT_LEN], [u8; 2])>>,
}

// SAFETY: framework handles may be used from any thread.
#[cfg(feature = "selftest")]
unsafe impl Send for Pad {}
#[cfg(feature = "selftest")]
unsafe impl Sync for Pad {}

impl Pad {
    /// Windows removes the device and starts it again.
    #[cfg(feature = "selftest")]
    pub fn restart(&self) {
        call!(
            WdfDeviceSetFailed,
            self.device,
            wdk_sys::_WDF_DEVICE_FAILED_ACTION::WdfDeviceFailedAttemptRestart
        );
    }

    pub fn publish(&self, state: Gamepad) {
        let (input, guide) = (hid_report(&state), guide_report(&state));
        let mut last = lock(&self.last);
        #[cfg(feature = "selftest")]
        let always = crate::selftest::variant(crate::selftest::CONTINUOUS);
        #[cfg(not(feature = "selftest"))]
        let always = false;
        if always || last.is_none_or(|(old, _)| old != input) {
            self.reports.push(&input);
        }
        if last.is_none_or(|(_, old)| old != guide) {
            self.reports.push(&guide);
        }
        *last = Some((input, guide));
    }
}

impl hid::Device for Pad {
    fn descriptor(&self) -> &[u8] {
        DESCRIPTOR
    }
    #[cfg(not(feature = "selftest"))]
    fn version(&self) -> u16 {
        0x0100
    }
    #[cfg(feature = "selftest")]
    fn version(&self) -> u16 {
        if crate::selftest::variant(crate::selftest::XBOX_IDS) { 0x0903 } else { 0x0100 }
    }
    #[cfg(feature = "selftest")]
    fn ids(&self) -> (u16, u16) {
        if crate::selftest::variant(crate::selftest::XBOX_IDS) {
            (0x045E, 0x02FD)
        } else {
            (hid::VENDOR, hid::PRODUCT)
        }
    }
    #[cfg(feature = "selftest")]
    fn current(&self, id: u8) -> Option<Vec<u8>> {
        if !crate::selftest::variant(crate::selftest::GET_INPUT) {
            return None;
        }
        let (input, guide) = (*lock(&self.last))?;
        [&input[..], &guide[..]].into_iter().find(|r| r[0] == id).map(<[u8]>::to_vec)
    }
    fn strings(&self) -> &Strings {
        &self.strings
    }
    fn reports(&self) -> &Reports {
        &self.reports
    }
    fn write(&self, request: WDFREQUEST, report: Vec<u8>) {
        if let Some((strong, weak)) = parse_rumble(&report) {
            self.link.rumble(strong, weak);
        }
        hid::complete_write(request, report.len());
    }
}

pub fn add(init: &mut *mut WDFDEVICE_INIT) -> Result<(), NTSTATUS> {
    let device =
        wdf::create_device(init, &PAD, Some(cleanup), None, Some(d0_entry), Some(d0_exit))?;
    let controller = wdf::device_id(device, &wdf::PARENT)?;
    let pad = Arc::new(Pad {
        #[cfg(feature = "selftest")]
        device,
        link: Link::of(&controller),
        reports: Reports::new(device, 16)?,
        strings: Strings {
            manufacturer: "SwitchPad".into(),
            product: "Switch Pro Controller (XInput)".into(),
            // The last part of the ID differs between connected controllers.
            serial: controller.rsplit('\\').next().unwrap_or_default().into(),
        },
        last: Mutex::new(None),
    });
    wdf::set_context(device.cast(), &PAD, pad);
    hid::create_default_queue(device, control)
}

unsafe extern "C" fn control(queue: WDFQUEUE, request: WDFREQUEST, _: usize, _: usize, code: u32) {
    let device = call!(WdfIoQueueGetDevice, queue);
    if let Some(pad) = wdf::context::<Pad>(device.cast(), &PAD) {
        hid::handle(&*pad, request, code);
    }
}

unsafe extern "C" fn d0_entry(device: WDFDEVICE, _: WDF_POWER_DEVICE_STATE) -> NTSTATUS {
    let Some(pad) = wdf::context::<Pad>(device.cast(), &PAD) else {
        return STATUS_DEVICE_NOT_READY;
    };
    if !pad.link.connect_pad(pad.clone()) {
        // The controller starts first, so it is probably in another host process.
        wdf::log("the gamepad has no controller");
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn d0_exit(device: WDFDEVICE, _: WDF_POWER_DEVICE_STATE) -> NTSTATUS {
    if let Some(pad) = wdf::context::<Pad>(device.cast(), &PAD) {
        pad.link.disconnect_pad(&pad);
        pad.reports.clear();
        *lock(&pad.last) = None;
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn cleanup(device: WDFOBJECT) {
    wdf::drop_context::<Pad>(device, &PAD);
}
