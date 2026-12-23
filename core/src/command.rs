// SPDX-License-Identifier: GPL-2.0-or-later
//! Output reports sent to the controller.

use crate::rumble::Rumble;

pub const SUBCOMMAND: u8 = 0x01;
pub const RUMBLE_ONLY: u8 = 0x10;
pub const USB: u8 = 0x80;

/// Commands of the 0x80 family, which only exist over USB.
pub mod usb {
    pub const HANDSHAKE: u8 = 0x02;
    pub const BAUDRATE_3M: u8 = 0x03;
    /// Linux: NO_TIMEOUT, SDL: ForceUSB. Starts the stream of reports.
    pub const NO_TIMEOUT: u8 = 0x04;
    pub const ENABLE_TIMEOUT: u8 = 0x05;
    pub const RESET: u8 = 0x06;
}

pub mod sub {
    pub const DEVICE_INFO: u8 = 0x02;
    pub const SET_REPORT_MODE: u8 = 0x03;
    pub const FLASH_READ: u8 = 0x10;
    pub const SET_PLAYER_LIGHTS: u8 = 0x30;
    pub const ENABLE_MOTION: u8 = 0x40;
    pub const ENABLE_VIBRATION: u8 = 0x48;
}

/// The lights for each player, from Linux: bit 0 is the first light.
const PLAYER_LIGHTS: [u8; 8] = [0b0001, 0b0011, 0b0111, 0b1111, 0b1001, 0b0101, 0b1101, 0b0110];

const MAX_LEN: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    buf: [u8; MAX_LEN],
    len: usize,
}

impl Packet {
    fn new(parts: &[&[u8]]) -> Self {
        let mut p = Self { buf: [0; MAX_LEN], len: 0 };
        for part in parts {
            p.buf[p.len..p.len + part.len()].copy_from_slice(part);
            p.len += part.len();
        }
        p
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

pub fn usb(command: u8) -> Packet {
    Packet::new(&[&[USB, command]])
}

/// Builds numbered packets. The number runs from 0 to 15.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sender {
    number: u8,
    rumble: Rumble,
}

impl Sender {
    fn next(&mut self) -> u8 {
        let n = self.number;
        self.number = (n + 1) & 0x0F;
        n
    }

    fn subcommand(&mut self, id: u8, data: &[u8]) -> Packet {
        Packet::new(&[&[SUBCOMMAND, self.next()], &self.rumble.0, &[id], data])
    }

    /// Later subcommands repeat this rumble, so they do not interrupt it.
    pub fn rumble(&mut self, rumble: Rumble) -> Packet {
        self.rumble = rumble;
        Packet::new(&[&[RUMBLE_ONLY, self.next()], &rumble.0])
    }

    pub fn device_info(&mut self) -> Packet {
        self.subcommand(sub::DEVICE_INFO, &[])
    }

    pub fn full_report_mode(&mut self) -> Packet {
        self.subcommand(sub::SET_REPORT_MODE, &[crate::report::FULL_STATE])
    }

    pub fn enable_motion(&mut self) -> Packet {
        self.subcommand(sub::ENABLE_MOTION, &[1])
    }

    pub fn enable_vibration(&mut self) -> Packet {
        self.subcommand(sub::ENABLE_VIBRATION, &[1])
    }

    /// Shows the number of the player, counted from 0.
    pub fn player_lights(&mut self, player: usize) -> Packet {
        self.subcommand(sub::SET_PLAYER_LIGHTS, &[PLAYER_LIGHTS[player % PLAYER_LIGHTS.len()]])
    }

    pub fn flash_read(&mut self, address: u32, len: u8) -> Packet {
        let a = address.to_le_bytes();
        self.subcommand(sub::FLASH_READ, &[a[0], a[1], a[2], a[3], len])
    }
}
