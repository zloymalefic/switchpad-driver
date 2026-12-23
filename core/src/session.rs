// SPDX-License-Identifier: GPL-2.0-or-later
//! One powered period of the controller: start-up, vibration and what to do when
//! it falls silent. The caller owns the clock, the timer and the pipe. Times are
//! milliseconds of a clock that never goes back.

use crate::calibration::Stick;
use crate::command::{Packet, Sender};
use crate::guard::Guard;
use crate::init::{Action, Init};
use crate::report::{Report, parse};
use crate::rumble::Rumble;
use crate::xinput::{Gamepad, Layout, convert};

/// Reports arrive about every 12 ms, so this is no hiccup: the controller is off,
/// out of range or no longer streaming.
/// Differs from Linux, which keeps the last buttons pressed.
pub const SILENT_MS: u64 = 500;
/// Pause before the next try when the controller does not respond.
pub const RETRY_MS: u64 = 2000;
/// Like Linux: vibration fades unless it is repeated.
pub const RUMBLE_PERIOD_MS: u64 = 50;
/// Least time between vibration packets. Linux has a limit of 20 to 25 ms,
/// because the controller disconnects more often when flooded.
pub const RUMBLE_MIN_MS: u64 = 25;
const RUMBLE_STOP_REPEATS: u8 = 5;

pub type Send<'a> = &'a mut dyn FnMut(&Packet);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Ready,
    /// Start-up failed and will be tried again.
    NoAnswer,
    /// The reports stopped. Start-up runs again.
    Silent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The new state of the Xbox gamepad.
    pub gamepad: Option<Gamepad>,
    pub notice: Option<Notice>,
}

#[derive(Debug)]
enum Phase {
    Starting { init: Init, deadline: u64 },
    Pause { until: u64 },
    Running { since: u64 },
}

#[derive(Debug)]
pub struct Session {
    layout: Layout,
    player: usize,
    guard: Guard,
    sender: Sender,
    phase: Phase,
    /// Calibration of the last complete start-up.
    sticks: (Stick, Stick),
    gamepad: Gamepad,
    last_state: Option<u64>,
    /// Whether buttons have arrived since the last start-up began.
    streamed: bool,
    rumble: Rumble,
    rumble_pending: bool,
    rumble_repeats: u8,
    rumble_sent: Option<u64>,
}

impl Session {
    /// `player`: number to show on the controller, from 0.
    pub fn start(layout: Layout, player: usize, now: u64, send: Send) -> Self {
        let mut session = Self {
            layout,
            player,
            guard: Guard::default(),
            sender: Sender::default(),
            phase: Phase::Pause { until: now },
            sticks: (Stick::DEFAULT, Stick::DEFAULT),
            gamepad: Gamepad::default(),
            last_state: None,
            streamed: false,
            rumble: Rumble::default(),
            rumble_pending: false,
            rumble_repeats: 0,
            rumble_sent: None,
        };
        session.begin_init(now, send);
        session
    }

    fn begin_init(&mut self, now: u64, send: Send) {
        self.streamed = false;
        let (init, action) = Init::start(self.player, &mut self.sender);
        self.phase = Phase::Starting { init, deadline: now };
        self.act(action, now, send);
    }

    fn act(&mut self, action: Action, now: u64, send: Send) -> Option<Notice> {
        let Phase::Starting { init, deadline } = &mut self.phase else { return None };
        match action {
            Action::Send { packet, timeout_ms } => {
                *deadline = now + u64::from(timeout_ms);
                send(&packet);
                None
            }
            Action::Done => {
                self.sticks = (init.setup().left, init.setup().right);
                self.phase = Phase::Running { since: now };
                Some(Notice::Ready)
            }
            Action::Failed => {
                self.phase = Phase::Pause { until: now + RETRY_MS };
                Some(Notice::NoAnswer)
            }
        }
    }

    /// Call for every report of the controller.
    pub fn on_input(&mut self, report: &[u8], now: u64, send: Send) -> Output {
        self.guard.on_input(report, now);
        let mut out = Output::default();
        if let Phase::Starting { init, .. } = &mut self.phase
            && let Some(action) = init.on_report(report, &mut self.sender)
        {
            out.notice = self.act(action, now, send);
        }
        if let Some(Report::State(state)) = parse(report) {
            self.last_state = Some(now);
            self.streamed = true;
            self.gamepad = convert(&state, &self.sticks.0, &self.sticks.1, self.layout);
            out.gamepad = Some(self.gamepad);
        }
        // Repeats need no timer: a controller that sends nothing gets none.
        if self.rumble_repeats > 0 && self.rumble_age(now) >= RUMBLE_PERIOD_MS {
            self.rumble_pending = true;
        }
        self.send_rumble(now, send);
        out
    }

    /// Call at `next_wake`. Earlier or later calls do no harm.
    pub fn on_timer(&mut self, now: u64, send: Send) -> Output {
        let mut out = Output::default();
        if self.release_at().is_some_and(|t| t <= now) {
            self.gamepad = Gamepad::default();
            out.gamepad = Some(self.gamepad);
        }
        self.send_rumble(now, send);
        if self.phase_ends() <= now {
            out.notice = match &mut self.phase {
                Phase::Starting { init, .. } => {
                    let action = init.on_timeout(&mut self.sender);
                    self.act(action, now, send)
                }
                Phase::Pause { .. } => {
                    self.begin_init(now, send);
                    None
                }
                Phase::Running { .. } => {
                    if self.streamed {
                        self.begin_init(now, send);
                    } else {
                        // It answers commands but sends no buttons. Do not hurry.
                        self.phase = Phase::Pause { until: now + RETRY_MS };
                    }
                    Some(Notice::Silent)
                }
            };
        }
        out
    }

    /// When to call `on_timer`. Ask again after every other call.
    pub fn next_wake(&self) -> u64 {
        let rumble = self.rumble_pending.then(|| self.rumble_sent.unwrap_or(0) + RUMBLE_MIN_MS);
        [self.release_at(), rumble].into_iter().flatten().fold(self.phase_ends(), u64::min)
    }

    fn phase_ends(&self) -> u64 {
        match self.phase {
            Phase::Starting { deadline, .. } => deadline,
            Phase::Pause { until } => until,
            Phase::Running { since } => since.max(self.last_state.unwrap_or(0)) + SILENT_MS,
        }
    }

    fn release_at(&self) -> Option<u64> {
        let held = self.gamepad != Gamepad::default();
        self.last_state.filter(|_| held).map(|t| t + SILENT_MS)
    }

    /// Sets the vibration. Between two packets only the latest value counts.
    pub fn rumble(&mut self, rumble: Rumble, now: u64, send: Send) {
        if rumble == self.rumble {
            return; // already repeated for as long as needed
        }
        self.rumble = rumble;
        self.rumble_repeats = RUMBLE_STOP_REPEATS;
        self.rumble_pending = true;
        self.send_rumble(now, send);
    }

    fn rumble_age(&self, now: u64) -> u64 {
        self.rumble_sent.map_or(u64::MAX, |t| now.saturating_sub(t))
    }

    fn send_rumble(&mut self, now: u64, send: Send) {
        if !self.rumble_pending || self.rumble_age(now) < RUMBLE_MIN_MS {
            return;
        }
        self.rumble_pending = false;
        self.rumble_sent = Some(now);
        if self.rumble == Rumble::default() {
            self.rumble_repeats = self.rumble_repeats.saturating_sub(1);
        }
        send(&self.sender.rumble(self.rumble));
    }

    /// See `Guard::filter_output`.
    pub fn filter_output(&mut self, report: &mut [u8], now: u64) -> bool {
        self.guard.filter_output(report, now)
    }
}
