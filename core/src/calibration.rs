// SPDX-License-Identifier: GPL-2.0-or-later
//! Stick and motion sensor calibration stored in the controller's flash.

use crate::report::{RawMotion, RawStick, unpack12, vec3};

pub const STICK_LEN: u8 = 9;
pub const MOTION_LEN: u8 = 24;
pub const MAGIC: [u8; 2] = [0xB2, 0xA1];

const STICK_MAX: i32 = 32767;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    pub min: i32,
    pub center: i32,
    pub max: i32,
}

impl Axis {
    pub const DEFAULT: Self = Self { min: 500, center: 2000, max: 3500 };

    fn new(center: u16, below: u16, above: u16) -> Option<Self> {
        // Differs from Linux: 0xFFF is erased flash. Linux accepts it, and the
        // stick would then never reach its centre.
        if [center, below, above].contains(&0xFFF) || below == 0 || above == 0 {
            return None;
        }
        let center = i32::from(center);
        Some(Self { min: center - i32::from(below), center, max: center + i32::from(above) })
    }

    /// Maps a raw value to -32767..=32767.
    pub fn apply(self, raw: u16) -> i32 {
        let delta = i32::from(raw) - self.center;
        let range = if delta > 0 { self.max - self.center } else { self.center - self.min };
        (delta * STICK_MAX / range).clamp(-STICK_MAX, STICK_MAX)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stick {
    pub x: Axis,
    pub y: Axis,
}

impl Stick {
    pub const DEFAULT: Self = Self { x: Axis::DEFAULT, y: Axis::DEFAULT };

    /// Left stick order in flash: above, centre, below.
    pub fn parse_left(b: &[u8]) -> Option<Self> {
        let [above, center, below] = triples(b)?;
        Self::new(center, below, above)
    }

    /// Right stick order in flash: centre, below, above.
    pub fn parse_right(b: &[u8]) -> Option<Self> {
        let [center, below, above] = triples(b)?;
        Self::new(center, below, above)
    }

    fn new(c: (u16, u16), below: (u16, u16), above: (u16, u16)) -> Option<Self> {
        Some(Self { x: Axis::new(c.0, below.0, above.0)?, y: Axis::new(c.1, below.1, above.1)? })
    }

    /// Calibrated position, up and right are positive.
    pub fn apply(&self, raw: RawStick) -> (i32, i32) {
        (self.x.apply(raw.x), self.y.apply(raw.y))
    }
}

fn triples(b: &[u8]) -> Option<[(u16, u16); 3]> {
    let b = b.get(..usize::from(STICK_LEN))?;
    Some([0, 3, 6].map(|i| unpack12([b[i], b[i + 1], b[i + 2]])))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    pub accel_offset: [i16; 3],
    pub accel_scale: [i16; 3],
    pub gyro_offset: [i16; 3],
    pub gyro_scale: [i16; 3],
}

/// Calibrated sample. Axes follow the right-hand rule: X points to the
/// triggers, Y to the left, Z out of the buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionSample {
    /// 4096 units per g.
    pub accel: [i32; 3],
    /// 14247 units per degree per second.
    pub gyro: [i32; 3],
}

impl Motion {
    pub const DEFAULT: Self = Self {
        accel_offset: [0; 3],
        accel_scale: [16384; 3],
        gyro_offset: [0; 3],
        gyro_scale: [13371; 3],
    };

    /// Differs from Linux: a zero divisor means the data is unusable, so the
    /// caller falls back to the defaults instead of dividing by one.
    pub fn parse(b: &[u8]) -> Option<Self> {
        let b = b.get(..usize::from(MOTION_LEN))?;
        let cal = Self {
            accel_offset: vec3(b),
            accel_scale: vec3(&b[6..]),
            gyro_offset: vec3(&b[12..]),
            gyro_scale: vec3(&b[18..]),
        };
        let usable = (0..3).all(|i| {
            cal.accel_scale[i] != cal.accel_offset[i] && cal.gyro_scale[i] != cal.gyro_offset[i]
        });
        usable.then_some(cal)
    }

    pub fn apply(&self, raw: &RawMotion) -> MotionSample {
        let mut out = MotionSample { accel: [0; 3], gyro: [0; 3] };
        for i in 0..3 {
            // As in Linux, the accelerometer offset only affects the divisor.
            out.accel[i] = scale(raw.accel[i].into(), self.accel_scale[i], self.accel_offset[i]);
            let gyro = i64::from(raw.gyro[i]) - i64::from(self.gyro_offset[i]);
            out.gyro[i] = scale(gyro * 1000, self.gyro_scale[i], self.gyro_offset[i]);
        }
        out
    }
}

fn scale(value: i64, scale: i16, offset: i16) -> i32 {
    let divisor = match i64::from(scale) - i64::from(offset) {
        0 => 1,
        d => d,
    };
    (value * i64::from(scale) / divisor).clamp(i32::MIN.into(), i32::MAX.into()) as i32
}
