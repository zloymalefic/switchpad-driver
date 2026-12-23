// SPDX-License-Identifier: GPL-2.0-or-later
use switchpad_core::calibration::{Axis, Motion, Stick};
use switchpad_core::command::{Sender, usb};
use switchpad_core::report::*;
use switchpad_core::rumble::Rumble;
use switchpad_core::xinput::{self, Layout, convert};

/// Sticks centred at 2000 (0x7D0), nothing pressed.
fn state() -> [u8; 64] {
    let mut r = [0; 64];
    r[0] = FULL_STATE;
    r[2] = 0x91;
    r[6..12].copy_from_slice(&[0xD0, 0x07, 0x7D, 0xD0, 0x07, 0x7D]);
    r
}

fn full(r: &[u8]) -> FullState {
    match parse(r) {
        Some(Report::State(s)) => s,
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_button_has_its_own_bit() {
    let table = [
        (3, 0x01, Buttons::Y),
        (3, 0x02, Buttons::X),
        (3, 0x04, Buttons::B),
        (3, 0x08, Buttons::A),
        (3, 0x40, Buttons::R),
        (3, 0x80, Buttons::ZR),
        (4, 0x01, Buttons::MINUS),
        (4, 0x02, Buttons::PLUS),
        (4, 0x04, Buttons::RIGHT_STICK),
        (4, 0x08, Buttons::LEFT_STICK),
        (4, 0x10, Buttons::HOME),
        (4, 0x20, Buttons::CAPTURE),
        (5, 0x01, Buttons::DOWN),
        (5, 0x02, Buttons::UP),
        (5, 0x04, Buttons::RIGHT),
        (5, 0x08, Buttons::LEFT),
        (5, 0x40, Buttons::L),
        (5, 0x80, Buttons::ZL),
    ];
    for (byte, bit, button) in table {
        let mut r = state();
        r[byte] = bit;
        assert_eq!(full(&r).buttons, button);
    }
}

#[test]
fn sticks_battery_and_motion() {
    let mut r = state();
    r[6..9].copy_from_slice(&[0x23, 0x61, 0x45]);
    r[13..25].copy_from_slice(&[1, 0, 2, 0, 0xFF, 0xFF, 4, 0, 5, 0, 0, 0x80]);
    r[47..49].copy_from_slice(&[0x34, 0x12]);
    let s = full(&r);
    assert_eq!(s.left_stick, RawStick { x: 0x123, y: 0x456 });
    assert_eq!(
        s.battery,
        Battery { level: BatteryLevel::Full, charging: true, host_powered: true }
    );
    assert_eq!(s.motion[0], RawMotion { accel: [1, 2, -1], gyro: [4, 5, -32768] });
    assert_eq!(s.motion[2].gyro[2], 0x1234);
}

#[test]
fn truncated_and_unknown_reports_are_rejected() {
    let r = state();
    for len in 0..MIN_LEN {
        assert_eq!(parse(&r[..len]), None, "{len}");
    }
    assert!(parse(&r[..MIN_LEN]).is_some());
    assert_eq!(parse(&[USB_RESPONSE]), None);
    assert_eq!(parse(&[0x3F; 64]), None);
}

#[test]
fn stick_calibration_order_and_range() {
    // above (1500, 1400), centre (2000, 2100), below (1600, 1300)
    let pack = |x: u16, y: u16| [x as u8, (x >> 8) as u8 | (y << 4) as u8, (y >> 4) as u8];
    let (above, center, below) = (pack(1500, 1400), pack(2000, 2100), pack(1600, 1300));
    let left = Stick::parse_left(&[above, center, below].concat()).unwrap();
    let right = Stick::parse_right(&[center, below, above].concat()).unwrap();
    assert_eq!(left, right);
    assert_eq!(left.x, Axis { min: 400, center: 2000, max: 3500 });
    assert_eq!(left.y, Axis { min: 800, center: 2100, max: 3500 });
    assert_eq!([400, 2000, 3500].map(|v| left.x.apply(v)), [-32767, 0, 32767]);
    assert_eq!([0, 1200, 4095].map(|v| left.x.apply(v)), [-32767, -16383, 32767]);
}

#[test]
fn unusable_calibration_is_rejected() {
    assert_eq!(Stick::parse_left(&[0xFF; 9]), None);
    assert_eq!(Stick::parse_right(&[0; 9]), None);
    assert_eq!(Stick::parse_left(&[1; 8]), None);
    assert_eq!(Motion::parse(&[0xFF; 24]), None);
    assert_eq!(Motion::parse(&[0; 23]), None);
}

#[test]
fn motion_units() {
    let raw = RawMotion { accel: [4096, -4096, 0], gyro: [14247, -100, i16::MIN] };
    let s = Motion::DEFAULT.apply(&raw);
    assert_eq!(s.accel, [4096, -4096, 0]);
    assert_eq!(s.gyro, [14_247_000, -100_000, -32_768_000]);

    let mut b = [0; 24];
    for i in 0..3 {
        b[6 + i * 2..][..2].copy_from_slice(&16384i16.to_le_bytes());
        b[12 + i * 2..][..2].copy_from_slice(&(-10i16).to_le_bytes());
        b[18 + i * 2..][..2].copy_from_slice(&13371i16.to_le_bytes());
    }
    let s = Motion::parse(&b).unwrap().apply(&RawMotion { accel: [0; 3], gyro: [-10, 990, 0] });
    // The offset is the resting value: 1000 * 1000 * 13371 / 13381.
    assert_eq!(s.gyro, [0, 999_252, 9_992]);
}

#[test]
fn packets() {
    assert_eq!(switchpad_core::command::usb(usb::NO_TIMEOUT).as_bytes(), [0x80, 0x04]);
    let mut s = Sender::default();
    let neutral = [0x00, 0x01, 0x40, 0x40, 0x00, 0x01, 0x40, 0x40];
    let expect = |head: &[u8], tail: &[u8]| [head, &neutral, tail].concat();
    assert_eq!(s.device_info().as_bytes(), expect(&[1, 0], &[0x02]));
    assert_eq!(s.flash_read(0x603D, 9).as_bytes(), expect(&[1, 1], &[0x10, 0x3D, 0x60, 0, 0, 9]));
    assert_eq!(s.full_report_mode().as_bytes(), expect(&[1, 2], &[0x03, 0x30]));
    assert_eq!(s.player_lights(1).as_bytes(), expect(&[1, 3], &[0x30, 1]));
    for _ in 4..16 {
        s.enable_motion();
    }
    assert_eq!(s.enable_vibration().as_bytes()[1], 0);
    let strong = Rumble::new(u16::MAX, 0);
    assert_eq!(s.rumble(strong).as_bytes(), [&[0x10, 1][..], &strong.0].concat());
    assert_eq!(&s.enable_motion().as_bytes()[2..10], strong.0);
}

#[test]
fn rumble_sides_and_limits() {
    assert_eq!(Rumble::new(u16::MAX, 0).0, [0x00, 0xC9, 0x40, 0x72, 0x00, 0x01, 0x40, 0x40]);
    assert_eq!(Rumble::new(0, u16::MAX).0, [0x00, 0x01, 0x40, 0x40, 0x00, 0xC9, 0x40, 0x72]);
}

#[test]
fn xbox_mapping() {
    let mut r = state();
    r[3] = 0x04 | 0x80; // B, ZR
    r[4] = 0x02 | 0x10; // Plus, Home
    r[5] = 0x02; // Up
    r[6..9].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
    r[9..12].copy_from_slice(&[0, 0, 0]);
    let d = Stick::DEFAULT;
    let pad = convert(&full(&r), &d, &d, Layout::Position);
    assert_eq!(pad.buttons, xinput::A | xinput::START | xinput::GUIDE | xinput::DPAD_UP);
    assert_eq!((pad.left_trigger, pad.right_trigger), (0, 255));
    assert_eq!((pad.left, pad.right), ((32767, 32767), (-32767, -32767)));
    let pad = convert(&full(&r), &d, &d, Layout::Label);
    assert_eq!(pad.buttons & 0xF000, xinput::B);
}

#[test]
fn xbox_hid_report() {
    use xinput::{Gamepad, guide_report, hid_report, parse_rumble};
    let idle = hid_report(&Gamepad::default());
    assert_eq!(idle, [1, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0, 0, 0, 0, 0, 0]);
    let r = hid_report(&Gamepad {
        buttons: xinput::A | xinput::GUIDE | xinput::DPAD_UP | xinput::DPAD_RIGHT,
        left_trigger: 255,
        right_trigger: 0,
        left: (32767, 32767),
        right: (-32767, -32768),
    });
    assert_eq!(r, [1, 0xFF, 0xFF, 1, 0, 1, 0, 0xFF, 0xFF, 0xFF, 3, 0, 0, 2, 0x01, 0]);
    assert_eq!(guide_report(&Gamepad { buttons: xinput::GUIDE, ..Default::default() }), [2, 1]);
    assert_eq!(guide_report(&Gamepad { buttons: xinput::A, ..Default::default() }), [2, 0]);
    for (buttons, hat) in [
        (xinput::DPAD_UP, 1),
        (xinput::DPAD_RIGHT, 3),
        (xinput::DPAD_DOWN, 5),
        (xinput::DPAD_LEFT, 7),
        (xinput::DPAD_LEFT | xinput::DPAD_UP, 8),
        (xinput::DPAD_LEFT | xinput::DPAD_RIGHT, 0),
    ] {
        assert_eq!(hid_report(&Gamepad { buttons, ..Default::default() })[13], hat);
    }
    assert_eq!(parse_rumble(&[3, 0x0F, 9, 9, 100, 50, 255, 0, 0]), Some((65535, 32767)));
    assert_eq!(parse_rumble(&[3, 0x01, 0, 0, 100, 255, 1, 0, 0]), Some((0, 65535)));
    assert_eq!(parse_rumble(&[1, 3, 0, 0, 1, 1]), None);
    assert_eq!(parse_rumble(&[3, 3]), None);
}

/// Every button on its own and in every pair, in both layouts, down to the bits
/// of the report that Windows reads.
#[test]
fn every_button_and_pair() {
    use xinput::*;
    const LT: u32 = 1 << 16;
    const RT: u32 = 1 << 17;
    // Byte and bit in the report of the controller, Xbox button by position and by label.
    let map: [(usize, u8, u32, u32); 18] = [
        (3, 0x01, X.into(), Y.into()), // Y
        (3, 0x02, Y.into(), X.into()), // X
        (3, 0x04, A.into(), B.into()), // B
        (3, 0x08, B.into(), A.into()), // A
        (3, 0x40, RIGHT_SHOULDER.into(), RIGHT_SHOULDER.into()),
        (3, 0x80, RT, RT),
        (4, 0x01, BACK.into(), BACK.into()),
        (4, 0x02, START.into(), START.into()),
        (4, 0x04, RIGHT_THUMB.into(), RIGHT_THUMB.into()),
        (4, 0x08, LEFT_THUMB.into(), LEFT_THUMB.into()),
        (4, 0x10, GUIDE.into(), GUIDE.into()),
        (4, 0x20, 0, 0), // Capture: XInput has no such button
        (5, 0x01, DPAD_DOWN.into(), DPAD_DOWN.into()),
        (5, 0x02, DPAD_UP.into(), DPAD_UP.into()),
        (5, 0x04, DPAD_RIGHT.into(), DPAD_RIGHT.into()),
        (5, 0x08, DPAD_LEFT.into(), DPAD_LEFT.into()),
        (5, 0x40, LEFT_SHOULDER.into(), LEFT_SHOULDER.into()),
        (5, 0x80, LT, LT),
    ];
    let hid_order =
        [A, B, X, Y, LEFT_SHOULDER, RIGHT_SHOULDER, BACK, START, LEFT_THUMB, RIGHT_THUMB];
    let d = Stick::DEFAULT;
    for first in &map {
        for second in &map {
            let mut r = state();
            r[3..6].fill(0);
            r[first.0] |= first.1;
            r[second.0] |= second.1;
            for (layout, want) in
                [(Layout::Position, first.2 | second.2), (Layout::Label, first.3 | second.3)]
            {
                let pad = convert(&full(&r), &d, &d, layout);
                let triggers = u32::from(pad.left_trigger / 255) << 16
                    | u32::from(pad.right_trigger / 255) << 17;
                assert_eq!(u32::from(pad.buttons) | triggers, want, "{first:?} {second:?}");
                let report = hid_report(&pad);
                let bits = u16::from_le_bytes([report[14], report[15]]);
                for (i, button) in hid_order.iter().enumerate() {
                    assert_eq!(bits >> i & 1 != 0, want & u32::from(*button) != 0);
                }
                assert_eq!(guide_report(&pad)[1] != 0, want & u32::from(GUIDE) != 0);
            }
        }
    }
}
