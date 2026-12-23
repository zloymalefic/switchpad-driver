// SPDX-License-Identifier: GPL-3.0-or-later
//! `link.rs` with stand-ins for the two devices, which need Windows' driver host.
#![allow(dead_code)]

#[path = "../src/link.rs"]
mod link;

mod pad {
    use std::sync::Mutex;
    use switchpad_core::xinput::Gamepad;

    #[derive(Default)]
    pub struct Pad(pub Mutex<Vec<Gamepad>>);
    impl Pad {
        pub fn publish(&self, state: Gamepad) {
            self.0.lock().unwrap().push(state);
        }
        pub fn restart(&self) {}
        pub fn last(&self) -> Gamepad {
            *self.0.lock().unwrap().last().expect("nothing published")
        }
    }
}

mod usb {
    use std::{sync::Mutex, sync::mpsc::Sender, time::Duration};

    #[derive(Default)]
    pub struct Usb {
        pub rumbles: Mutex<Vec<(u16, u16)>>,
        /// Reports the start of a call, which then takes a while.
        pub slow: Mutex<Option<Sender<()>>>,
    }
    impl Usb {
        pub fn rumble(&self, strong: u16, weak: u16) {
            if let Some(started) = &*self.slow.lock().unwrap() {
                started.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(100));
            }
            self.rumbles.lock().unwrap().push((strong, weak));
        }
        pub fn rumbles(&self) -> Vec<(u16, u16)> {
            self.rumbles.lock().unwrap().clone()
        }
    }
}

use std::sync::{Arc, mpsc};

use link::Link;
use pad::Pad;
use switchpad_core::xinput::{A, B, Gamepad};
use usb::Usb;

const IDLE: Gamepad =
    Gamepad { buttons: 0, left_trigger: 0, right_trigger: 0, left: (0, 0), right: (0, 0) };

fn held(buttons: u16) -> Gamepad {
    Gamepad { buttons, ..IDLE }
}

fn pair(id: &str) -> (Arc<Link>, Arc<Usb>, Arc<Pad>) {
    let (link, usb, pad) = (Link::of(id), Arc::new(Usb::default()), Arc::new(Pad::default()));
    link.connect_usb(usb.clone());
    assert!(link.connect_pad(pad.clone()));
    (link, usb, pad)
}

#[test]
fn controllers_do_not_mix() {
    let (link1, usb1, pad1) = pair(r"USB\MIX\1");
    let (link2, usb2, pad2) = pair(r"USB\MIX\2");
    link1.publish(&usb1, held(A));
    link2.publish(&usb2, held(B));
    assert_eq!((pad1.last(), pad2.last()), (held(A), held(B)));

    link1.disconnect_usb(&usb1);
    assert_eq!((pad1.last(), pad2.last()), (IDLE, held(B)));
    link1.rumble(1, 2);
    link2.rumble(3, 4);
    assert_eq!((usb1.rumbles(), usb2.rumbles()), (vec![], vec![(3, 4)]));
}

#[test]
fn partners_find_each_other_and_nothing_is_kept() {
    let link = Link::of(r"USB\VID_057E&PID_2009\Find");
    assert!(Arc::ptr_eq(&link, &Link::of(r"usb\vid_057e&pid_2009\fIND")));
    let old = Arc::downgrade(&link);
    drop(link);
    assert!(old.upgrade().is_none());

    let (link, usb, pad) = pair(r"USB\FIND\2");
    link.disconnect_usb(&usb);
    link.disconnect_pad(&pad);
    assert_eq!((Arc::strong_count(&usb), Arc::strong_count(&pad)), (1, 1));
}

#[test]
fn gamepad_that_starts_later_gets_the_current_state() {
    let (link, usb, pad) = pair(r"USB\LATE\1");
    link.disconnect_pad(&pad);
    link.publish(&usb, held(A));
    assert_eq!(pad.last(), IDLE);
    let new = Arc::new(Pad::default());
    assert!(link.connect_pad(new.clone()));
    assert_eq!(new.last(), held(A));
    link.disconnect_usb(&usb);
    assert!(!link.connect_pad(pad));
}

#[test]
fn leaving_device_does_not_disturb_its_successor() {
    let (link, old_usb, old_pad) = pair(r"USB\AGAIN\1");
    let (usb, pad) = (Arc::new(Usb::default()), Arc::new(Pad::default()));
    link.connect_usb(usb.clone());
    link.connect_pad(pad.clone());
    link.publish(&usb, held(A));
    link.publish(&old_usb, held(B));
    link.disconnect_usb(&old_usb);
    link.disconnect_pad(&old_pad);
    assert_eq!(pad.last(), held(A));
    link.rumble(1, 2);
    assert_eq!((old_usb.rumbles(), usb.rumbles()), (vec![], vec![(1, 2)]));
}

/// The framework deletes the handles after this, so no call may be left.
#[test]
fn disconnect_waits_for_a_running_call() {
    let (link, usb, _pad) = pair(r"USB\WAIT\1");
    let (sender, started) = mpsc::channel();
    *usb.slow.lock().unwrap() = Some(sender);
    std::thread::scope(|s| {
        s.spawn(|| link.rumble(1, 2));
        started.recv().unwrap();
        link.disconnect_usb(&usb);
        assert_eq!(usb.rumbles(), [(1, 2)]);
    });
}
