// SPDX-License-Identifier: GPL-2.0-or-later
//! Conversion to the state of an Xbox gamepad.

use crate::calibration::Stick;
use crate::report::{Buttons, FullState};

pub const DPAD_UP: u16 = 0x0001;
pub const DPAD_DOWN: u16 = 0x0002;
pub const DPAD_LEFT: u16 = 0x0004;
pub const DPAD_RIGHT: u16 = 0x0008;
pub const START: u16 = 0x0010;
pub const BACK: u16 = 0x0020;
pub const LEFT_THUMB: u16 = 0x0040;
pub const RIGHT_THUMB: u16 = 0x0080;
pub const LEFT_SHOULDER: u16 = 0x0100;
pub const RIGHT_SHOULDER: u16 = 0x0200;
pub const GUIDE: u16 = 0x0400;
pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;
pub const X: u16 = 0x4000;
pub const Y: u16 = 0x8000;

/// A/B and X/Y are swapped between Nintendo and Xbox gamepads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// The bottom button is Xbox A. This is what Linux does.
    Position,
    /// The button labelled A is Xbox A.
    Label,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gamepad {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left: (i16, i16),
    pub right: (i16, i16),
}

pub fn convert(s: &FullState, left: &Stick, right: &Stick, layout: Layout) -> Gamepad {
    let face = match layout {
        Layout::Position => [A, B, X, Y],
        Layout::Label => [B, A, Y, X],
    };
    let map = [
        (Buttons::B, face[0]),
        (Buttons::A, face[1]),
        (Buttons::Y, face[2]),
        (Buttons::X, face[3]),
        (Buttons::UP, DPAD_UP),
        (Buttons::DOWN, DPAD_DOWN),
        (Buttons::LEFT, DPAD_LEFT),
        (Buttons::RIGHT, DPAD_RIGHT),
        (Buttons::PLUS, START),
        (Buttons::MINUS, BACK),
        (Buttons::LEFT_STICK, LEFT_THUMB),
        (Buttons::RIGHT_STICK, RIGHT_THUMB),
        (Buttons::L, LEFT_SHOULDER),
        (Buttons::R, RIGHT_SHOULDER),
        (Buttons::HOME, GUIDE),
    ];
    let trigger = |b| if s.buttons.contains(b) { 255 } else { 0 };
    // Calibrated values are always within -32767..=32767.
    let axes = |(x, y): (i32, i32)| (x as i16, y as i16);
    Gamepad {
        buttons: map.iter().filter(|(b, _)| s.buttons.contains(*b)).fold(0, |acc, (_, x)| acc | x),
        left_trigger: trigger(Buttons::ZL),
        right_trigger: trigger(Buttons::ZR),
        left: axes(left.apply(s.left_stick)),
        right: axes(right.apply(s.right_stick)),
    }
}

/// Input report in the format of an Xbox One gamepad over Bluetooth, which is
/// what `xinputhid.sys` understands.
pub fn hid_report(p: &Gamepad) -> [u8; HID_REPORT_LEN] {
    let mut r = [0; HID_REPORT_LEN];
    r[0] = HID_INPUT_ID;
    let up = |v: i16| (i32::from(v) + 32768) as u16;
    // Down is positive in HID.
    let down = |v: i16| (32768 - i32::from(v)).min(65535) as u16;
    let trigger = |v: u8| (u32::from(v) * 1023 / 255) as u16;
    let words = [
        up(p.left.0),
        down(p.left.1),
        up(p.right.0),
        down(p.right.1),
        trigger(p.left_trigger),
        trigger(p.right_trigger),
    ];
    for (out, word) in r[1..13].as_chunks_mut::<2>().0.iter_mut().zip(words) {
        *out = word.to_le_bytes();
    }
    let held = |b| p.buttons & b != 0;
    let row = usize::from(held(DPAD_DOWN)) + 1 - usize::from(held(DPAD_UP));
    let column = usize::from(held(DPAD_RIGHT)) + 1 - usize::from(held(DPAD_LEFT));
    // Clockwise from up, 0 is centred.
    r[13] = [[8, 1, 2], [7, 0, 3], [6, 5, 4]][row][column];
    let order = [A, B, X, Y, LEFT_SHOULDER, RIGHT_SHOULDER, BACK, START, LEFT_THUMB, RIGHT_THUMB];
    let bits = order.iter().enumerate().fold(0u16, |acc, (i, b)| acc | u16::from(held(*b)) << i);
    r[14..16].copy_from_slice(&bits.to_le_bytes());
    r
}

/// The Xbox button is not part of the input report, it has one of its own.
pub fn guide_report(p: &Gamepad) -> [u8; 2] {
    [HID_GUIDE_ID, u8::from(p.buttons & GUIDE != 0)]
}

pub const HID_REPORT_LEN: usize = 16;
pub const HID_INPUT_ID: u8 = 1;
pub const HID_GUIDE_ID: u8 = 2;
pub const HID_RUMBLE_ID: u8 = 3;

/// Reads a vibration report: strong and weak motor. Trigger motors are ignored.
pub fn parse_rumble(r: &[u8]) -> Option<(u16, u16)> {
    let [HID_RUMBLE_ID, enabled, _, _, strong, weak, ..] = *r else { return None };
    let motor = |bit: u8, percent: u8| {
        if enabled & bit != 0 { (u32::from(percent.min(100)) * 65535 / 100) as u16 } else { 0 }
    };
    Some((motor(2, strong), motor(1, weak)))
}
