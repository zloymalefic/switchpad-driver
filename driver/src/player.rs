// SPDX-License-Identifier: GPL-3.0-or-later
//! Player numbers of the connected controllers, which their lights show.

use std::sync::Mutex;

use crate::link::lock;

/// One bit per number in use.
static USED: Mutex<u32> = Mutex::new(0);

/// The lowest number that was free, from 0. It is free again once this is dropped.
#[derive(Debug)]
pub struct Player(u32);

impl Player {
    /// `None` if 32 controllers are connected.
    pub fn new() -> Option<Self> {
        let mut used = lock(&USED);
        let number = used.trailing_ones();
        *used |= 1u32.checked_shl(number)?;
        Some(Self(number))
    }

    pub fn number(&self) -> usize {
        self.0 as usize
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        *lock(&USED) &= !(1 << self.0);
    }
}
