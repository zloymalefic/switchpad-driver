// SPDX-License-Identifier: GPL-2.0-or-later
//! Stick calibration stored in the controller's flash.

use crate::report::{RawStick, unpack12};

pub const STICK_LEN: u8 = 9;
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
