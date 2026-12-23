// SPDX-License-Identifier: GPL-2.0-or-later
//! Reproduces the Game Bar failure with a model of the 8BitDo adapter: each
//! 80 04 is answered, and answers take the slots of button reports.

use switchpad_core::guard::Guard;

const START: [u8; 2] = [0x80, 0x04];
const STATE: [u8; 1] = [0x30];

/// Returns button reports per ten seconds of an open Game Bar.
fn game_bar(guarded: bool) -> usize {
    let mut guard = Guard::default();
    let (mut answers, mut states) = (0, 0);
    assert!(guard.filter_output(&mut START.clone(), 0));
    for ms in 1..10_000 {
        // SDL has seen nothing for 100 ms and now writes on every poll.
        if ms > 100 && ms % 4 == 0 {
            let passes = guard.filter_output(&mut START.clone(), ms);
            if passes || !guarded {
                answers = 1;
            }
        }
        if ms % 12 == 0 {
            let report: &[u8] = if answers > 0 { &[0x81, 0x02] } else { &STATE };
            answers = 0;
            guard.on_input(report, ms);
            states += usize::from(report == STATE);
        }
    }
    states
}

#[test]
fn buttons_survive_game_bar() {
    assert!(game_bar(false) < 10, "the model must show the failure");
    assert_eq!(game_bar(true), 833);
}

#[test]
fn silent_controller_is_woken_once_a_second() {
    let mut g = Guard::default();
    let sent = (0..5000).filter(|&ms| g.filter_output(&mut START.clone(), ms)).count();
    assert_eq!(sent, 5);
}

#[test]
fn start_passes_again_after_other_usb_commands() {
    for command in [0x01, 0x02, 0x03] {
        let mut g = Guard::default();
        assert!(g.filter_output(&mut START.clone(), 0));
        g.on_input(&STATE, 10);
        assert!(!g.filter_output(&mut START.clone(), 20));
        assert!(g.filter_output(&mut [0x80, command], 30));
        g.on_input(&STATE, 35); // was already on its way
        assert!(g.filter_output(&mut START.clone(), 40));
    }
}

#[test]
fn other_reports_are_never_held_back() {
    let mut g = Guard::default();
    g.filter_output(&mut START.clone(), 0);
    g.on_input(&STATE, 1);
    for r in [&mut [0x01, 0][..], &mut [0x10, 0], &mut [0x80], &mut []] {
        assert!(g.filter_output(r, 2));
    }
}

#[test]
fn programs_cannot_stop_the_stream() {
    let mut g = Guard::default();
    assert!(!g.filter_output(&mut [0x80, 0x05], 0));
    assert!(!g.filter_output(&mut [0x80, 0x06], 0));
    let mut r = [0x01, 0, 0, 1, 0x40, 0x40, 0, 1, 0x40, 0x40, 0x03, 0x3F, 0];
    assert!(g.filter_output(&mut r, 0));
    assert_eq!(r[10..], [0x03, 0x30, 0]);
    let mut other = [0x01, 0, 0, 1, 0x40, 0x40, 0, 1, 0x40, 0x40, 0x40, 0x00];
    assert!(g.filter_output(&mut other, 0));
    assert_eq!(other[10..], [0x40, 0x00]);
}
