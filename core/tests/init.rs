// SPDX-License-Identifier: GPL-2.0-or-later
use switchpad_core::calibration::{Axis, Stick};
use switchpad_core::command::Sender;
use switchpad_core::init::{Action, Init, Setup};

/// Minimal controller. `mute` lists what it ignores: (report id, command).
struct Fake {
    flash: Vec<u8>,
    kind: u8,
    mute: Vec<(u8, u8)>,
    lose_first: bool,
}

impl Fake {
    fn new() -> Self {
        Self { flash: vec![0xFF; 0x9000], kind: 3, mute: vec![(0x80, 4)], lose_first: false }
    }

    fn answer(&mut self, p: &[u8]) -> Option<Vec<u8>> {
        let command = if p[0] == 0x80 { p[1] } else { p[10] };
        if self.mute.contains(&(p[0], command)) {
            return None;
        }
        let mut r = vec![0; 64];
        if p[0] == 0x80 {
            r[..2].copy_from_slice(&[0x81, command]);
            return Some(r);
        }
        if std::mem::take(&mut self.lose_first) {
            return None;
        }
        r[0] = 0x21;
        r[13] = 0x80;
        r[14] = command;
        match command {
            0x02 => r[15..25].copy_from_slice(&[4, 0x33, self.kind, 2, 1, 2, 3, 4, 5, 6]),
            0x10 => {
                let at = u32::from_le_bytes(p[11..15].try_into().unwrap()) as usize;
                let len = p[15] as usize;
                r[15..20].copy_from_slice(&p[11..16]);
                r[20..20 + len].copy_from_slice(&self.flash[at..at + len]);
            }
            _ => {}
        }
        Some(r)
    }

    fn run(&mut self) -> (Option<Setup>, Vec<Vec<u8>>) {
        let mut sender = Sender::default();
        let (mut init, mut action) = Init::start(1, &mut sender);
        let mut sent = vec![];
        loop {
            assert!(sent.len() < 60, "does not finish");
            action = match action {
                Action::Done => return (Some(*init.setup()), sent),
                Action::Failed => return (None, sent),
                Action::Send { packet, .. } => {
                    sent.push(packet.as_bytes().to_vec());
                    // Unrelated traffic must not move the sequence.
                    assert_eq!(init.on_report(&[0x30; 64], &mut sender), None);
                    match self.answer(packet.as_bytes()) {
                        Some(r) => init.on_report(&r, &mut sender).expect("reply accepted"),
                        None => init.on_timeout(&mut sender),
                    }
                }
            };
        }
    }
}

const STICK: [u8; 9] = [0xDC, 0xC5, 0x5D, 0xD0, 0x07, 0x7D, 0xDC, 0xC5, 0x5D]; // 1500 / 2000 / 1500

#[test]
fn genuine_controller() {
    let mut f = Fake::new();
    f.flash[0x603D..0x6046].copy_from_slice(&STICK);
    let (setup, sent) = f.run();
    let s = setup.unwrap();
    assert_eq!((s.controller_type, s.mac), (3, [1, 2, 3, 4, 5, 6]));
    assert_eq!(s.left.x, Axis { min: 500, center: 2000, max: 3500 });
    assert_eq!(s.right, Stick::DEFAULT); // erased flash
    assert!(s.has_motion && s.has_vibration);
    assert_eq!(sent[..4], [[0x80, 2], [0x80, 3], [0x80, 2], [0x80, 4]]);
    assert_eq!(sent.len(), 13);
    assert_eq!(sent[12][10..], [0x30, 0b0011]); // second player
}

#[test]
fn user_calibration_wins() {
    let mut f = Fake::new();
    let mut user = STICK;
    user[3..6].copy_from_slice(&[0x34, 0x48, 0x83]); // centre 0x834, 0x834
    f.flash[0x603D..0x6046].copy_from_slice(&STICK);
    f.flash[0x8010..0x8012].copy_from_slice(&[0xB2, 0xA1]);
    f.flash[0x8012..0x801B].copy_from_slice(&user);
    assert_eq!(f.run().0.unwrap().left.x.center, 0x834);
}

#[test]
fn optional_features_may_be_missing() {
    let mut f = Fake::new();
    f.mute = vec![(0x80, 2), (0x80, 3), (0x80, 4), (1, 0x10), (1, 0x40), (1, 0x48), (1, 0x30)];
    let (setup, sent) = f.run();
    let s = setup.unwrap();
    assert_eq!(sent.iter().filter(|p| p.get(10) == Some(&0x30)).count(), 1); // not repeated
    assert!(!s.has_motion && !s.has_vibration);
    assert_eq!(s.left, Stick::DEFAULT);
}

#[test]
fn lost_reply_is_retried_and_silence_fails() {
    let mut f = Fake::new();
    f.lose_first = true;
    assert!(f.run().0.is_some());
    for command in [0x02, 0x03] {
        let mut f = Fake::new();
        f.mute.push((1, command));
        assert_eq!(f.run().0, None);
    }
}

#[test]
fn licensed_controller_skips_stick_flash() {
    let mut f = Fake::new();
    f.kind = 6;
    let (setup, sent) = f.run();
    assert_eq!(setup.unwrap().left, Stick::DEFAULT);
    assert_eq!(sent.len(), 9);
}

#[test]
fn late_flash_reply_is_ignored() {
    let mut f = Fake::new();
    let mut sender = Sender::default();
    let (mut init, mut action) = Init::start(0, &mut sender);
    let mut previous: Option<Vec<u8>> = None;
    while let Action::Send { packet, .. } = action {
        if let Some(old) = previous.take() {
            assert_eq!(init.on_report(&old, &mut sender), None);
        }
        let reply = f.answer(packet.as_bytes());
        if packet.as_bytes().get(10) == Some(&0x10) {
            previous = reply.clone();
        }
        action = match reply {
            Some(r) => init.on_report(&r, &mut sender).unwrap(),
            None => init.on_timeout(&mut sender),
        };
    }
    assert_eq!(action, Action::Done);
}
