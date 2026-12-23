// SPDX-License-Identifier: GPL-2.0-or-later
//! Input reports sent by the controller.

pub const SUBCOMMAND_REPLY: u8 = 0x21;
pub const FULL_STATE: u8 = 0x30;
pub const USB_RESPONSE: u8 = 0x81;

/// Header, plus three motion samples or a subcommand reply.
pub const MIN_LEN: usize = 49;

/// Pressed buttons, 24 bits in the order the controller sends them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons(pub u32);

impl Buttons {
    pub const Y: Self = Self(1 << 0);
    pub const X: Self = Self(1 << 1);
    pub const B: Self = Self(1 << 2);
    pub const A: Self = Self(1 << 3);
    pub const R: Self = Self(1 << 6);
    pub const ZR: Self = Self(1 << 7);
    pub const MINUS: Self = Self(1 << 8);
    pub const PLUS: Self = Self(1 << 9);
    pub const RIGHT_STICK: Self = Self(1 << 10);
    pub const LEFT_STICK: Self = Self(1 << 11);
    pub const HOME: Self = Self(1 << 12);
    pub const CAPTURE: Self = Self(1 << 13);
    pub const DOWN: Self = Self(1 << 16);
    pub const UP: Self = Self(1 << 17);
    pub const RIGHT: Self = Self(1 << 18);
    pub const LEFT: Self = Self(1 << 19);
    pub const L: Self = Self(1 << 22);
    pub const ZL: Self = Self(1 << 23);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// Uncalibrated 12-bit stick position. Up and right are larger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawStick {
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawMotion {
    pub accel: [i16; 3],
    pub gyro: [i16; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryLevel {
    Critical,
    Low,
    Normal,
    High,
    Full,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub level: BatteryLevel,
    pub charging: bool,
    pub host_powered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullState {
    pub timer: u8,
    pub battery: Battery,
    pub buttons: Buttons,
    pub left_stick: RawStick,
    pub right_stick: RawStick,
    /// Three samples, oldest first.
    pub motion: [RawMotion; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply<'a> {
    pub acknowledged: bool,
    pub subcommand: u8,
    pub data: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report<'a> {
    State(FullState),
    /// Differs from Linux: buttons and sticks of this report are not exposed,
    /// because the 8BitDo 2.4G adapter fills them with a placeholder.
    Reply(Reply<'a>),
    Usb(u8),
}

/// Two 12-bit little-endian values packed in three bytes.
pub(crate) fn unpack12(b: [u8; 3]) -> (u16, u16) {
    let [a, b, c] = b.map(u16::from);
    (a | (b & 0x0F) << 8, b >> 4 | c << 4)
}

fn stick(b: &[u8]) -> RawStick {
    let (x, y) = unpack12([b[0], b[1], b[2]]);
    RawStick { x, y }
}

pub(crate) fn vec3(b: &[u8]) -> [i16; 3] {
    [0, 2, 4].map(|i| i16::from_le_bytes([b[i], b[i + 1]]))
}

fn battery(b: u8) -> Battery {
    Battery {
        level: match b >> 5 {
            0 => BatteryLevel::Critical,
            1 => BatteryLevel::Low,
            2 => BatteryLevel::Normal,
            3 => BatteryLevel::High,
            4 => BatteryLevel::Full,
            _ => BatteryLevel::Unknown,
        },
        charging: b & 0x10 != 0,
        host_powered: b & 0x01 != 0,
    }
}

/// Returns `None` for unknown or truncated reports.
pub fn parse(r: &[u8]) -> Option<Report<'_>> {
    match *r.first()? {
        USB_RESPONSE => Some(Report::Usb(*r.get(1)?)),
        SUBCOMMAND_REPLY if r.len() >= MIN_LEN => Some(Report::Reply(Reply {
            acknowledged: r[13] & 0x80 != 0,
            subcommand: r[14],
            data: &r[15..],
        })),
        FULL_STATE if r.len() >= MIN_LEN => Some(Report::State(FullState {
            timer: r[1],
            battery: battery(r[2]),
            buttons: Buttons(u32::from_le_bytes([r[3], r[4], r[5], 0])),
            left_stick: stick(&r[6..9]),
            right_stick: stick(&r[9..12]),
            motion: [13, 25, 37]
                .map(|i| RawMotion { accel: vec3(&r[i..]), gyro: vec3(&r[i + 6..]) }),
        })),
        _ => None,
    }
}
