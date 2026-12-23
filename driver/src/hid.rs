// SPDX-License-Identifier: GPL-3.0-or-later
//! The part of a HID minidriver that both devices share.

use std::{collections::VecDeque, sync::Mutex};

use wdk_sys::{STATUS_NOT_SUPPORTED, STATUS_SUCCESS};

use crate::{
    link::lock,
    wdf::{self, Queue, Request},
};

// HID_CTL_CODE(n) from hidclass.h and hidport.h.
const fn code(n: u32) -> u32 {
    0xB << 16 | n << 2 | 3
}
const GET_DEVICE_DESCRIPTOR: u32 = code(0);
const GET_REPORT_DESCRIPTOR: u32 = code(1);
const READ_REPORT: u32 = code(2);
const WRITE_REPORT: u32 = code(3);
const GET_STRING: u32 = code(4);
const GET_DEVICE_ATTRIBUTES: u32 = code(9);
const UMDF_SET_OUTPUT_REPORT: u32 = code(22);

const VENDOR: u16 = 0x057E;
const PRODUCT: u16 = 0x2009;

pub struct Strings {
    pub manufacturer: String,
    pub product: String,
    pub serial: String,
}

/// Reports waiting for a reader and readers waiting for a report.
pub struct Reports {
    readers: Queue,
    waiting: Mutex<VecDeque<Vec<u8>>>,
    limit: usize,
}

impl Reports {
    pub fn new(device: wdf::Device, limit: usize) -> wdf::Result<Self> {
        Ok(Self { readers: Queue::new(device)?, waiting: Mutex::default(), limit })
    }

    /// Queues a report; when nobody reads, the oldest one is dropped.
    pub fn push(&self, report: &[u8]) {
        let mut waiting = lock(&self.waiting);
        if waiting.len() == self.limit {
            waiting.pop_front();
        }
        waiting.push_back(report.to_vec());
        self.deliver(&mut waiting);
    }

    fn deliver(&self, waiting: &mut VecDeque<Vec<u8>>) {
        while !waiting.is_empty()
            && let Some(request) = self.readers.next()
            && let Some(report) = waiting.pop_front()
        {
            request.complete_with(&report);
        }
    }

    fn read(&self, request: Request) {
        let mut waiting = lock(&self.waiting);
        request.forward(&self.readers);
        self.deliver(&mut waiting);
    }

    pub fn clear(&self) {
        lock(&self.waiting).clear();
    }
}

pub trait Device {
    fn descriptor(&self) -> &[u8];
    fn version(&self) -> u16;
    fn strings(&self) -> &Strings;
    fn reports(&self) -> &Reports;
    fn write(&self, request: Request, report: Vec<u8>);
}

pub fn handle(device: &impl Device, request: Request, code: u32) {
    match code {
        GET_DEVICE_DESCRIPTOR => {
            // HID_DESCRIPTOR: length, type, version, country, count, report type.
            let [lo, hi] = (device.descriptor().len() as u16).to_le_bytes();
            request.complete_with(&[9, 0x21, 0x11, 0x01, 0, 1, 0x22, lo, hi]);
        }
        GET_REPORT_DESCRIPTOR => request.complete_with(device.descriptor()),
        GET_DEVICE_ATTRIBUTES => {
            // HID_DEVICE_ATTRIBUTES: 32-bit size, three ids, 11 reserved words.
            let mut a = [0; 32];
            a[0] = 32;
            a[4..6].copy_from_slice(&VENDOR.to_le_bytes());
            a[6..8].copy_from_slice(&PRODUCT.to_le_bytes());
            a[8..10].copy_from_slice(&device.version().to_le_bytes());
            request.complete_with(&a);
        }
        READ_REPORT => device.reports().read(request),
        WRITE_REPORT | UMDF_SET_OUTPUT_REPORT => match request.input().map(<[u8]>::to_vec) {
            Ok(report) => device.write(request, report),
            Err(status) => request.complete(status),
        },
        GET_STRING => match string(device.strings(), &request) {
            Some(text) => {
                let bytes: Vec<u8> =
                    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                request.complete_with(&bytes);
            }
            None => request.complete(STATUS_NOT_SUPPORTED),
        },
        _ => request.complete(STATUS_NOT_SUPPORTED),
    }
}

fn string<'a>(strings: &'a Strings, request: &Request) -> Option<&'a str> {
    let id = request.input().ok()?.first_chunk()?;
    // HID_STRING_ID_IMANUFACTURER, IPRODUCT, ISERIALNUMBER.
    match u16::from_le_bytes(*id) {
        14 => Some(&strings.manufacturer),
        15 => Some(&strings.product),
        16 => Some(&strings.serial),
        _ => None,
    }
}

pub fn complete_write(request: Request, len: usize) {
    request.set_len(len);
    request.complete(STATUS_SUCCESS);
}
