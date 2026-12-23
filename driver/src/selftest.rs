// SPDX-License-Identifier: GPL-3.0-or-later
//! Test builds only (feature `selftest`): lets selftest.ps1 press buttons and
//! switch between variants of the virtual gamepad. Any program can use it, so
//! it must not be part of a release.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use switchpad_core::report::FULL_STATE;

use crate::link::{Link, lock};

/// Declared in the controller's descriptor, not used by anybody.
const REPORT_ID: u8 = 0x82;
const MAGIC: &[u8] = b"SPT!";

/// Send the state with every report of the controller, not only on changes.
pub const CONTINUOUS: u8 = 1;
/// Answer requests for the current state.
pub const GET_INPUT: u8 = 2;
/// Report the IDs of an Xbox gamepad.
pub const XBOX_IDS: u8 = 4;

static VARIANT: AtomicU8 = AtomicU8::new(0);
static PRESSED: Mutex<Option<([u8; 3], Instant)>> = Mutex::new(None);

pub fn variant(flag: u8) -> bool {
    VARIANT.load(Ordering::Relaxed) & flag != 0
}

/// Returns true if the report was a command for this module.
pub fn command(report: &[u8], link: &Link) -> bool {
    let Some(command) = report.strip_prefix(&[REPORT_ID]).and_then(|r| r.strip_prefix(MAGIC))
    else {
        return false;
    };
    match *command {
        [1, a, b, c, lo, hi, ..] => {
            let time = Duration::from_millis(u16::from_le_bytes([lo, hi]).into());
            *lock(&PRESSED) = Some(([a, b, c], Instant::now() + time));
        }
        [2, flags, ..] => {
            let old = VARIANT.swap(flags, Ordering::Relaxed);
            if (old ^ flags) & XBOX_IDS != 0 {
                // Windows reads the IDs only when the device starts.
                link.restart_pad();
            }
        }
        _ => {}
    }
    true
}

/// Adds the pressed buttons to a report of the controller.
pub fn press(report: &mut [u8]) {
    let mut pressed = lock(&PRESSED);
    let Some((buttons, end)) = *pressed else { return };
    if Instant::now() >= end {
        *pressed = None;
    } else if let [FULL_STATE, _, _, held @ ..] = report {
        held.iter_mut().zip(buttons).for_each(|(h, b)| *h |= b);
    }
}
