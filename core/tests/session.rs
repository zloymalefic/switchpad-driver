// SPDX-License-Identifier: GPL-2.0-or-later
//! Runs a session against a simulated controller, one millisecond at a time.

use switchpad_core::command::Packet;
use switchpad_core::rumble::Rumble;
use switchpad_core::session::{Notice, Output, RETRY_MS, RUMBLE_MIN_MS, SILENT_MS, Send, Session};
use switchpad_core::xinput::{B, Gamepad, Layout};

struct Sim {
    now: u64,
    session: Session,
    sent: Vec<(u64, Vec<u8>)>,
    /// Packets the controller has already dealt with.
    seen: usize,
    answers: bool,
    streams: bool,
    buttons: u8,
    states: Vec<(u64, Gamepad)>,
    notices: Vec<(u64, Notice)>,
}

impl Sim {
    fn new(answers: bool, streams: bool) -> Self {
        let mut sent = vec![];
        let mut send = |p: &Packet| sent.push((0, p.as_bytes().to_vec()));
        let session = Session::start(Layout::Label, 0, 0, &mut send);
        Self {
            now: 0,
            session,
            sent,
            seen: 0,
            answers,
            streams,
            buttons: 0,
            states: vec![],
            notices: vec![],
        }
    }

    fn event(&mut self, event: impl FnOnce(&mut Session, u64, Send) -> Output) {
        let (now, sent) = (self.now, &mut self.sent);
        let mut send = |p: &Packet| sent.push((now, p.as_bytes().to_vec()));
        let out = event(&mut self.session, now, &mut send);
        self.states.extend(out.gamepad.map(|g| (now, g)));
        self.notices.extend(out.notice.map(|n| (now, n)));
    }

    fn rumble(&mut self, strong: u16) {
        self.event(|s, now, send| {
            s.rumble(Rumble::new(strong, 0), now, send);
            Output::default()
        });
    }

    fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.now += 1;
            if self.session.next_wake() <= self.now {
                self.event(|s, now, send| s.on_timer(now, send));
                assert!(self.session.next_wake() > self.now, "the timer would spin");
            }
            if self.now.is_multiple_of(12)
                && let Some(report) = self.report()
            {
                self.event(|s, now, send| s.on_input(&report, now, send));
            }
        }
    }

    /// As with the 8BitDo adapter, a reply takes the slot of a button report.
    fn report(&mut self) -> Option<[u8; 64]> {
        let mut r = [0; 64];
        let new = &self.sent[self.seen..];
        self.seen = self.sent.len();
        let command = new.iter().map(|(_, p)| p).find(|p| p[0] == 1 || p[0] == 0x80 && p[1] != 4);
        if let Some(p) = command.filter(|_| self.answers) {
            if p[0] == 0x80 {
                r[..2].copy_from_slice(&[0x81, p[1]]);
            } else {
                (r[0], r[13], r[14]) = (0x21, 0x80, p[10]);
                r[15..4 + p.len()].copy_from_slice(&p[11..]);
            }
        } else if self.streams {
            (r[0], r[3]) = (0x30, self.buttons);
            r[6..12].copy_from_slice(&[0xD0, 0x07, 0x7D, 0xD0, 0x07, 0x7D]); // centred
        } else {
            return None;
        }
        Some(r)
    }

    fn rumbles(&self, from: u64) -> Vec<&(u64, Vec<u8>)> {
        self.sent.iter().filter(|(t, p)| *t >= from && p[0] == 0x10).collect()
    }

    /// How often the start-up began: a handshake that follows anything but the
    /// baud rate command.
    fn starts(&self, from: u64) -> usize {
        let first = |i: usize| i == 0 || self.sent[i - 1].1 != [0x80, 3];
        (0..self.sent.len())
            .filter(|&i| self.sent[i].0 >= from && self.sent[i].1 == [0x80, 2] && first(i))
            .count()
    }

    fn last_notice(&self) -> Notice {
        self.notices.last().unwrap().1
    }

    fn running() -> Self {
        let mut sim = Self::new(true, true);
        sim.run(1000);
        assert_eq!((sim.notices.len(), sim.last_notice()), (1, Notice::Ready));
        sim
    }
}

#[test]
fn held_button_is_released_when_the_controller_vanishes() {
    let mut sim = Sim::running();
    sim.buttons = 0x04;
    sim.run(100);
    let (last, held) = *sim.states.last().unwrap();
    assert_eq!(held.buttons, B);

    (sim.answers, sim.streams) = (false, false);
    sim.states.clear();
    sim.run(20_000);
    assert_eq!(sim.states, [(last + SILENT_MS, Gamepad::default())]);
    assert_eq!(sim.notices[1], (last + SILENT_MS, Notice::Silent));

    // It comes back, is set up again and the button works.
    (sim.answers, sim.streams) = (true, true);
    sim.run(10_000);
    assert_eq!(sim.last_notice(), Notice::Ready);
    assert_eq!(sim.states.last().unwrap().1.buttons, B);
}

#[test]
fn stopped_stream_is_started_again() {
    let mut sim = Sim::running();
    sim.streams = false;
    let from = sim.now;
    sim.run(SILENT_MS + 20);
    assert_eq!(sim.starts(from), 1);
    sim.streams = true;
    sim.run(5000);
    assert_eq!((sim.starts(from), sim.last_notice()), (1, Notice::Ready));
}

#[test]
fn short_gaps_and_an_idle_controller_change_nothing() {
    let mut sim = Sim::running();
    sim.buttons = 0x04;
    let from = sim.now;
    for _ in 0..20 {
        sim.run(100);
        sim.streams = false;
        sim.run(SILENT_MS - 50);
        sim.streams = true;
    }
    sim.run(60_000);
    assert_eq!((sim.starts(from), sim.notices.len()), (0, 1));
    let states: Vec<_> = sim.states.iter().filter(|(t, _)| *t > from).collect();
    assert!(states.len() > 5000 && states.iter().all(|(_, g)| g.buttons == B));
}

#[test]
fn controller_without_buttons_is_not_flooded() {
    let mut sim = Sim::new(true, false);
    sim.run(30_000);
    let starts = sim.starts(0) as u64;
    assert!((5..=30_000 / (RETRY_MS + SILENT_MS)).contains(&starts), "{starts}");
}

#[test]
fn vibration_is_limited_and_the_last_value_arrives() {
    let mut sim = Sim::running();
    let from = sim.now;
    for i in 0..1000 {
        sim.rumble(20_000 + i * 40);
        sim.run(1);
    }
    let count = sim.rumbles(from).len();
    assert!((25..=41).contains(&count), "{count}");

    sim.rumble(0);
    let stop = sim.now;
    sim.run(2000);
    let all = sim.rumbles(from);
    assert!(all.windows(2).all(|w| w[1].0 - w[0].0 >= RUMBLE_MIN_MS));
    let zero: Vec<_> = all.iter().filter(|(_, p)| p[2..] == Rumble::default().0).collect();
    assert_eq!(zero.len(), 5);
    assert!((stop..=stop + RUMBLE_MIN_MS).contains(&zero[0].0));
    assert_eq!(all.last().unwrap().0, zero[4].0, "nothing follows the stop");
}

#[test]
fn steady_vibration_is_repeated_whether_or_not_the_game_does() {
    for repeat in [false, true] {
        let mut sim = Sim::running();
        let from = sim.now;
        sim.rumble(u16::MAX);
        assert_eq!(sim.rumbles(from).len(), 1, "the first packet does not wait");
        for _ in 0..1000 {
            sim.run(1);
            if repeat {
                sim.rumble(u16::MAX);
            }
        }
        let count = sim.rumbles(from).len();
        assert!((15..=21).contains(&count), "{count}");
    }
}
