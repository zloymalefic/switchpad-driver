// SPDX-License-Identifier: GPL-2.0-or-later
//! Start-up sequence as a state machine: the caller sends the packets, feeds
//! back reports and reports timeouts.

use crate::calibration::{MAGIC, MOTION_LEN, Motion, STICK_LEN, Stick};
use crate::command::{Packet, Sender, sub, usb};
use crate::report::{Report, parse};

const LEFT_USER_MAGIC: u32 = 0x8010;
const RIGHT_USER_MAGIC: u32 = 0x801B;
const LEFT_FACTORY: u32 = 0x603D;
const RIGHT_FACTORY: u32 = 0x6046;
const MOTION_USER_MAGIC: u32 = 0x8026;
const MOTION_FACTORY: u32 = 0x6020;

/// Third-party controllers whose flash layout may differ.
const TYPE_LICENSED_PRO: u8 = 0x06;

/// Differs from Linux, which tries once: the wireless adapter can lose a reply.
const ATTEMPTS: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Handshake,
    Baudrate,
    HandshakeAgain,
    StartStream,
    DeviceInfo,
    LeftMagic,
    LeftStick { user: bool },
    RightMagic,
    RightStick { user: bool },
    MotionMagic,
    Motion { user: bool },
    EnableMotion,
    ReportMode,
    EnableVibration,
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub controller_type: u8,
    pub mac: [u8; 6],
    pub left: Stick,
    pub right: Stick,
    pub motion: Motion,
    pub has_motion: bool,
    pub has_vibration: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send the packet, then call `on_timeout` if nothing was accepted in time.
    Send {
        packet: Packet,
        timeout_ms: u32,
    },
    Done,
    /// The controller did not answer a command it cannot work without.
    Failed,
}

#[derive(Clone, Debug)]
pub struct Init {
    step: Step,
    attempt: u8,
    setup: Setup,
}

impl Init {
    pub fn start(sender: &mut Sender) -> (Self, Action) {
        let mut init = Self {
            step: Step::Handshake,
            attempt: 1,
            setup: Setup {
                controller_type: 0,
                mac: [0; 6],
                left: Stick::DEFAULT,
                right: Stick::DEFAULT,
                motion: Motion::DEFAULT,
                has_motion: false,
                has_vibration: false,
            },
        };
        let action = init.enter(Step::Handshake, sender);
        (init, action)
    }

    /// Valid once `Action::Done` was returned.
    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    fn enter(&mut self, step: Step, sender: &mut Sender) -> Action {
        self.step = step;
        self.attempt = 1;
        self.action(sender)
    }

    fn flash(&self) -> Option<(u32, u8)> {
        // User calibration follows its two magic bytes.
        let pick = |user, magic, factory| if user { magic + 2 } else { factory };
        Some(match self.step {
            Step::LeftMagic => (LEFT_USER_MAGIC, 2),
            Step::RightMagic => (RIGHT_USER_MAGIC, 2),
            Step::MotionMagic => (MOTION_USER_MAGIC, 2),
            Step::LeftStick { user } => (pick(user, LEFT_USER_MAGIC, LEFT_FACTORY), STICK_LEN),
            Step::RightStick { user } => (pick(user, RIGHT_USER_MAGIC, RIGHT_FACTORY), STICK_LEN),
            Step::Motion { user } => (pick(user, MOTION_USER_MAGIC, MOTION_FACTORY), MOTION_LEN),
            _ => return None,
        })
    }

    fn action(&self, sender: &mut Sender) -> Action {
        let (packet, timeout_ms) = match self.step {
            Step::Handshake | Step::HandshakeAgain => (crate::command::usb(usb::HANDSHAKE), 1000),
            Step::Baudrate => (crate::command::usb(usb::BAUDRATE_3M), 1000),
            // A genuine controller does not answer this one.
            Step::StartStream => (crate::command::usb(usb::NO_TIMEOUT), 100),
            Step::DeviceInfo => (sender.device_info(), 1000),
            Step::EnableMotion => (sender.enable_motion(), 1000),
            Step::ReportMode => (sender.full_report_mode(), 1000),
            Step::EnableVibration => (sender.enable_vibration(), 250),
            Step::Done => return Action::Done,
            Step::Failed => return Action::Failed,
            _ => match self.flash() {
                Some((address, len)) => (sender.flash_read(address, len), 1000),
                None => return Action::Failed,
            },
        };
        Action::Send { packet, timeout_ms }
    }

    /// `None`: the report is not the awaited reply, keep waiting.
    pub fn on_report(&mut self, report: &[u8], sender: &mut Sender) -> Option<Action> {
        let next = match (self.step, parse(report)?) {
            (Step::Handshake, Report::Usb(usb::HANDSHAKE)) => Step::Baudrate,
            (Step::Baudrate, Report::Usb(usb::BAUDRATE_3M)) => Step::HandshakeAgain,
            (Step::HandshakeAgain, Report::Usb(usb::HANDSHAKE)) => Step::StartStream,
            (step, Report::Reply(r)) => match (step, r.subcommand) {
                (Step::DeviceInfo, sub::DEVICE_INFO) => {
                    self.setup.controller_type = r.data[2];
                    self.setup.mac.copy_from_slice(&r.data[4..10]);
                    if r.data[2] == TYPE_LICENSED_PRO { Step::MotionMagic } else { Step::LeftMagic }
                }
                (Step::EnableMotion, sub::ENABLE_MOTION) => {
                    self.setup.has_motion = true;
                    Step::ReportMode
                }
                (Step::ReportMode, sub::SET_REPORT_MODE) => Step::EnableVibration,
                (Step::EnableVibration, sub::ENABLE_VIBRATION) => {
                    self.setup.has_vibration = true;
                    Step::Done
                }
                (_, sub::FLASH_READ) => {
                    // The reply repeats address and length, so a late answer to
                    // an earlier request is not taken for this one.
                    let (address, len) = self.flash()?;
                    if r.data[..4] != address.to_le_bytes() || r.data[4] != len {
                        return None;
                    }
                    let data = r.data.get(5..5 + usize::from(len))?;
                    self.on_flash(data)
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(self.enter(next, sender))
    }

    fn on_flash(&mut self, data: &[u8]) -> Step {
        match self.step {
            Step::LeftMagic => Step::LeftStick { user: data == MAGIC },
            Step::RightMagic => Step::RightStick { user: data == MAGIC },
            Step::MotionMagic => Step::Motion { user: data == MAGIC },
            Step::LeftStick { .. } => {
                self.setup.left = Stick::parse_left(data).unwrap_or(Stick::DEFAULT);
                Step::RightMagic
            }
            Step::RightStick { .. } => {
                self.setup.right = Stick::parse_right(data).unwrap_or(Stick::DEFAULT);
                Step::MotionMagic
            }
            Step::Motion { .. } => {
                self.setup.motion = Motion::parse(data).unwrap_or(Motion::DEFAULT);
                Step::EnableMotion
            }
            other => other,
        }
    }

    pub fn on_timeout(&mut self, sender: &mut Sender) -> Action {
        let is_usb = matches!(
            self.step,
            Step::Handshake | Step::Baudrate | Step::HandshakeAgain | Step::StartStream
        );
        if !is_usb && self.attempt < ATTEMPTS {
            self.attempt += 1;
            return self.action(sender);
        }
        let next = match self.step {
            // No USB protocol: Linux continues as with Bluetooth.
            Step::Handshake | Step::StartStream => Step::DeviceInfo,
            Step::Baudrate => Step::HandshakeAgain,
            // Differs from Linux, which gives up here. SDL continues too.
            Step::HandshakeAgain => Step::StartStream,
            Step::LeftMagic => Step::LeftStick { user: false },
            Step::RightMagic => Step::RightStick { user: false },
            Step::MotionMagic => Step::Motion { user: false },
            Step::LeftStick { .. } => Step::RightMagic,
            Step::RightStick { .. } => Step::MotionMagic,
            Step::Motion { .. } => Step::EnableMotion,
            // Differs from Linux: buttons are useful without motion or rumble.
            Step::EnableMotion => Step::ReportMode,
            Step::EnableVibration | Step::Done => Step::Done,
            Step::DeviceInfo | Step::ReportMode | Step::Failed => Step::Failed,
        };
        self.enter(next, sender)
    }
}
