// SPDX-License-Identifier: GPL-3.0-or-later
//! Connects each controller with its own virtual gamepad.
//!
//! The virtual gamepad is a child of the controller, so the instance ID of the
//! controller names the pair. The INF puts all devices into one host process.
//! HidClass owns both stacks and lets no other driver open them, so shared
//! memory is the way for the two to talk.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use switchpad_core::xinput::Gamepad;

use crate::{pad::Pad, usb::Usb};

/// Only finds the partner. Everything about a pair is in its `Link`.
static LINKS: Mutex<Vec<(String, Weak<Link>)>> = Mutex::new(Vec::new());

/// Holds a device only while it is powered.
///
/// The lock is held during calls into a device. So once `disconnect_*` returns,
/// no call is running and none will start, and the framework may delete the
/// handles of that device. A device must not hold its own locks when it calls
/// in here.
#[derive(Default)]
pub struct Link(Mutex<Ends>);

#[derive(Default)]
struct Ends {
    usb: Option<Arc<Usb>>,
    pad: Option<Arc<Pad>>,
    state: Gamepad,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// True if `end` is this very device. After a quick reconnect the old device may
/// still be leaving while the new one is already connected.
fn is<T>(end: &Option<Arc<T>>, device: &T) -> bool {
    end.as_ref().is_some_and(|e| std::ptr::eq(Arc::as_ptr(e), device))
}

impl Link {
    /// The link of the controller with this instance ID.
    pub fn of(controller: &str) -> Arc<Self> {
        let mut links = lock(&LINKS);
        links.retain(|(_, link)| link.strong_count() > 0);
        // Instance IDs are not case-sensitive.
        let found = links.iter().find(|(id, _)| id.eq_ignore_ascii_case(controller));
        if let Some(link) = found.and_then(|(_, link)| link.upgrade()) {
            return link;
        }
        let link = Arc::new(Self::default());
        links.push((controller.to_owned(), Arc::downgrade(&link)));
        link
    }

    pub fn connect_usb(&self, usb: Arc<Usb>) {
        let mut ends = lock(&self.0);
        ends.usb = Some(usb);
        ends.set_state(Gamepad::default());
    }

    /// Also releases all buttons.
    pub fn disconnect_usb(&self, usb: &Usb) {
        let mut ends = lock(&self.0);
        if is(&ends.usb, usb) {
            ends.usb = None;
            ends.set_state(Gamepad::default());
        }
    }

    /// Returns whether the controller is there.
    pub fn connect_pad(&self, pad: Arc<Pad>) -> bool {
        let mut ends = lock(&self.0);
        pad.publish(ends.state);
        ends.pad = Some(pad);
        ends.usb.is_some()
    }

    pub fn disconnect_pad(&self, pad: &Pad) {
        let mut ends = lock(&self.0);
        if is(&ends.pad, pad) {
            ends.pad = None;
        }
    }

    /// Ignored unless `usb` is connected.
    pub fn publish(&self, usb: &Usb, state: Gamepad) {
        let mut ends = lock(&self.0);
        if is(&ends.usb, usb) {
            ends.set_state(state);
        }
    }

    pub fn rumble(&self, strong: u16, weak: u16) {
        if let Some(usb) = &lock(&self.0).usb {
            usb.rumble(strong, weak);
        }
    }

    #[cfg(feature = "selftest")]
    pub fn restart_pad(&self) {
        if let Some(pad) = &lock(&self.0).pad {
            pad.restart();
        }
    }
}

impl Ends {
    fn set_state(&mut self, state: Gamepad) {
        self.state = state;
        if let Some(pad) = &self.pad {
            pad.publish(state);
        }
    }
}
