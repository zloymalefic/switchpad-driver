// SPDX-License-Identifier: GPL-2.0-or-later
//! Protocol of the Nintendo Switch Pro Controller, without any I/O or OS calls.
//!
//! Ported from `drivers/hid/hid-nintendo.c` of the Linux kernel:
//! Copyright (c) 2019-2021 Daniel J. Ogorchock
//! Portions Copyright (c) 2020 Nadia Holmquist Pedersen
//! Copyright (c) 2022 Emily Strickland
//! Copyright (c) 2023 Ryan McClelland
//! Copyright (c) 2026 Valve Software
//!
//! Places that differ from Linux on purpose are marked "Differs from Linux".
#![no_std]
#![forbid(unsafe_code)]

pub mod calibration;
pub mod command;
pub mod guard;
pub mod init;
pub mod report;
pub mod rumble;
mod rumble_tables;
pub mod session;
pub mod xinput;
