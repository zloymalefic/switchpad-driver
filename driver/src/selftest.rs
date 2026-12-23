// SPDX-License-Identifier: GPL-3.0-or-later
//! Test builds only (feature `selftest`): lets selftest.ps1 press buttons. Any
//! program can use it, so it must not be part of a release.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use switchpad_core::report::FULL_STATE;

use crate::link::lock;

/// Declared in the controller's descriptor, not used by anybody.
const REPORT_ID: u8 = 0x82;
const MAGIC: &[u8] = b"SPT!";

static PRESSED: Mutex<Option<([u8; 3], Instant)>> = Mutex::new(None);

/// Returns true if the report was a command for this module.
pub fn command(report: &[u8]) -> bool {
    let Some(command) = report.strip_prefix(&[REPORT_ID]).and_then(|r| r.strip_prefix(MAGIC))
    else {
        return false;
    };
    if let [a, b, c, lo, hi, ..] = *command {
        let time = Duration::from_millis(u16::from_le_bytes([lo, hi]).into());
        *lock(&PRESSED) = Some(([a, b, c], Instant::now() + time));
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
