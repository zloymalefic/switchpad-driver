// SPDX-License-Identifier: GPL-2.0-or-later
//! Lets programs talk to the controller without breaking it for the others.
//!
//! SDL sends 80 04 on every poll once it has seen no USB reports for 100 ms.
//! Windows withholds reports from programs while Game Bar is open, and the
//! 8BitDo adapter then answers the commands instead of sending buttons.
//! The driver sees every report, so it knows when the command is pointless.
//!
//! SDL also switches the controller to the simple report format on exit, which
//! would leave the Xbox gamepad without input.

use crate::command::{SUBCOMMAND, USB, sub, usb};
use crate::report::FULL_STATE;

/// Reports arrive about every 12 ms while the controller is streaming.
const STREAMING_MS: u64 = 100;
/// Pause between commands to a controller that is really silent.
const RETRY_MS: u64 = 1000;

#[derive(Clone, Copy, Debug, Default)]
pub struct Guard {
    last_state: Option<u64>,
    last_forwarded: Option<u64>,
}

impl Guard {
    /// Call for every report read from the controller.
    pub fn on_input(&mut self, report: &[u8], now_ms: u64) {
        if report.first() == Some(&FULL_STATE) {
            self.last_state = Some(now_ms);
        }
    }

    /// Adjusts a program's output report. If it returns `false`, complete the
    /// write successfully without sending it.
    pub fn filter_output(&mut self, report: &mut [u8], now_ms: u64) -> bool {
        match report {
            [USB, usb::NO_TIMEOUT, ..] => {
                let within = |t: Option<u64>, ms| t.is_some_and(|t| now_ms.saturating_sub(t) < ms);
                if within(self.last_forwarded, RETRY_MS)
                    || (self.last_forwarded.is_some() && within(self.last_state, STREAMING_MS))
                {
                    return false;
                }
                self.last_forwarded = Some(now_ms);
            }
            // These stop the stream for everyone and have no reply.
            [USB, usb::ENABLE_TIMEOUT | usb::RESET, ..] => return false,
            // A handshake may stop the stream, so the next start command has to
            // go through.
            [USB, ..] => *self = Self::default(),
            // Still acknowledged by the controller, so the program is content.
            [SUBCOMMAND, _, _, _, _, _, _, _, _, _, sub::SET_REPORT_MODE, mode, ..] => {
                *mode = FULL_STATE;
            }
            _ => {}
        }
        true
    }
}
