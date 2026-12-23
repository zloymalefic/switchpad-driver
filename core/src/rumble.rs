// SPDX-License-Identifier: GPL-2.0-or-later
//! Vibration encoding.

use crate::rumble_tables::{AMPLITUDES, FREQUENCIES};

pub(crate) struct Frequency {
    pub high: u16,
    pub low: u8,
    pub hz: u16,
}

pub(crate) struct Amplitude {
    pub high: u8,
    pub low: u16,
    pub amp: u16,
}

pub const MAX_AMPLITUDE: u16 = 1003;
const LOW_HZ: u16 = 160;
const HIGH_HZ: u16 = 320;

/// Vibration data for both sides: bytes 0-3 left, 4-7 right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rumble(pub [u8; 8]);

impl Default for Rumble {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

impl Rumble {
    /// Motor strengths as in XInput. As in Linux, the strong one drives the
    /// left side and the weak one the right side.
    pub fn new(strong: u16, weak: u16) -> Self {
        let [a, b, c, d] = side(strong);
        let [e, f, g, h] = side(weak);
        Self([a, b, c, d, e, f, g, h])
    }
}

fn side(strength: u16) -> [u8; 4] {
    let amp = (u32::from(strength) * u32::from(MAX_AMPLITUDE) / 65535) as u16;
    encode(LOW_HZ, HIGH_HZ, amp)
}

pub(crate) fn encode(low_hz: u16, high_hz: u16, amp: u16) -> [u8; 4] {
    let low = at_least(&FREQUENCIES, |f| f.hz >= low_hz);
    let high = at_least(&FREQUENCIES, |f| f.hz >= high_hz);
    let amp = at_least(&AMPLITUDES, |a| a.amp >= amp);
    let [h_hi, h_lo] = high.high.to_be_bytes();
    let [a_hi, a_lo] = amp.low.to_be_bytes();
    [h_hi, h_lo + amp.high, low.low + a_hi, a_lo]
}

/// First matching row of a sorted table, or the last row.
fn at_least<T>(table: &[T], matches: impl Fn(&T) -> bool) -> &T {
    let i = table.iter().position(matches).unwrap_or(table.len() - 1);
    &table[i]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_complete_and_sorted() {
        assert_eq!(FREQUENCIES.len(), 159);
        assert_eq!(AMPLITUDES.len(), 101);
        assert!(FREQUENCIES.is_sorted_by(|a, b| a.hz < b.hz));
        assert!(AMPLITUDES.is_sorted_by(|a, b| a.amp < b.amp));
        assert_eq!(AMPLITUDES[100].amp, MAX_AMPLITUDE);
    }

    #[test]
    fn no_table_combination_overflows() {
        for a in &AMPLITUDES {
            for low in (41..=626).step_by(5) {
                for high in (82..=1253).step_by(9) {
                    encode(low, high, a.amp);
                }
            }
        }
    }
}
