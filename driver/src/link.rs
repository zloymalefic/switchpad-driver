// SPDX-License-Identifier: GPL-3.0-or-later
//! Connects the two devices. The INF puts them into one host process, so a
//! static is enough.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use switchpad_core::xinput::Gamepad;

use crate::{pad::Pad, usb::Usb};

struct Link {
    usb: Option<Arc<Usb>>,
    pad: Option<Arc<Pad>>,
    state: Gamepad,
}

static LINK: Mutex<Link> = Mutex::new(Link {
    usb: None,
    pad: None,
    state: Gamepad { buttons: 0, left_trigger: 0, right_trigger: 0, left: (0, 0), right: (0, 0) },
});

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_usb(usb: Option<Arc<Usb>>) {
    lock(&LINK).usb = usb;
    publish(Gamepad::default());
}

pub fn set_pad(pad: Option<Arc<Pad>>) {
    let state = {
        let mut link = lock(&LINK);
        link.pad = pad.clone();
        link.state
    };
    if let Some(pad) = pad {
        pad.publish(state);
    }
}

pub fn publish(state: Gamepad) {
    let pad = {
        let mut link = lock(&LINK);
        link.state = state;
        link.pad.clone()
    };
    if let Some(pad) = pad {
        pad.publish(state);
    }
}

pub fn rumble(strong: u16, weak: u16) {
    let usb = lock(&LINK).usb.clone();
    if let Some(usb) = usb {
        usb.rumble(strong, weak);
    }
}

#[cfg(feature = "selftest")]
pub fn restart_pad() {
    let pad = lock(&LINK).pad.clone();
    if let Some(pad) = pad {
        pad.restart();
    }
}
