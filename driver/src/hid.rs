// SPDX-License-Identifier: GPL-3.0-or-later
//! The part of a HID minidriver that both devices share.

use std::{collections::VecDeque, sync::Mutex};

use wdk_sys::{
    _WDF_IO_QUEUE_DISPATCH_TYPE, _WDF_TRI_STATE, NTSTATUS, STATUS_NOT_SUPPORTED, STATUS_SUCCESS,
    WDF_IO_QUEUE_CONFIG, WDFDEVICE, WDFQUEUE, WDFREQUEST,
};

use crate::{
    link::lock,
    wdf::{call, check, complete, complete_with, input, zeroed_with_size},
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
#[cfg(feature = "selftest")]
const UMDF_GET_INPUT_REPORT: u32 = code(23);

pub const VENDOR: u16 = 0x057E;
pub const PRODUCT: u16 = 0x2009;

pub struct Strings {
    pub manufacturer: String,
    pub product: String,
    pub serial: String,
}

/// Reports waiting for a reader and readers waiting for a report.
pub struct Reports {
    readers: WDFQUEUE,
    waiting: Mutex<VecDeque<Vec<u8>>>,
    limit: usize,
}

// SAFETY: framework handles may be used from any thread.
unsafe impl Send for Reports {}
unsafe impl Sync for Reports {}

impl Reports {
    pub fn new(device: WDFDEVICE, limit: usize) -> Result<Self, NTSTATUS> {
        let mut config = queue_config(_WDF_IO_QUEUE_DISPATCH_TYPE::WdfIoQueueDispatchManual);
        let mut readers: WDFQUEUE = std::ptr::null_mut();
        check(call!(WdfIoQueueCreate, device, &mut config, std::ptr::null_mut(), &mut readers))?;
        Ok(Self { readers, waiting: Mutex::default(), limit })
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
        while !waiting.is_empty() {
            let mut request: WDFREQUEST = std::ptr::null_mut();
            if call!(WdfIoQueueRetrieveNextRequest, self.readers, &mut request) < 0 {
                return;
            }
            if let Some(report) = waiting.pop_front() {
                complete_with(request, &report);
            }
        }
    }

    fn read(&self, request: WDFREQUEST) {
        let mut waiting = lock(&self.waiting);
        let status = call!(WdfRequestForwardToIoQueue, request, self.readers);
        if status < 0 {
            complete(request, status);
        }
        self.deliver(&mut waiting);
    }

    pub fn clear(&self) {
        lock(&self.waiting).clear();
    }
}

fn queue_config(dispatch: i32) -> WDF_IO_QUEUE_CONFIG {
    let mut config = zeroed_with_size!(WDF_IO_QUEUE_CONFIG);
    config.PowerManaged = _WDF_TRI_STATE::WdfUseDefault;
    config.DispatchType = dispatch;
    config
}

type ControlHandler =
    unsafe extern "C" fn(queue: WDFQUEUE, request: WDFREQUEST, _: usize, _: usize, code: u32);

pub fn create_default_queue(device: WDFDEVICE, handler: ControlHandler) -> Result<(), NTSTATUS> {
    let mut config = queue_config(_WDF_IO_QUEUE_DISPATCH_TYPE::WdfIoQueueDispatchParallel);
    config.DefaultQueue = 1;
    config.Settings.Parallel.NumberOfPresentedRequests = u32::MAX;
    config.EvtIoDeviceControl = Some(handler);
    check(call!(WdfIoQueueCreate, device, &mut config, std::ptr::null_mut(), std::ptr::null_mut()))
}

pub trait Device {
    fn descriptor(&self) -> &[u8];
    fn version(&self) -> u16;
    fn ids(&self) -> (u16, u16) {
        (VENDOR, PRODUCT)
    }
    #[cfg(feature = "selftest")]
    fn current(&self, _id: u8) -> Option<Vec<u8>> {
        None
    }
    fn strings(&self) -> &Strings;
    fn reports(&self) -> &Reports;
    /// Takes over the request.
    fn write(&self, request: WDFREQUEST, report: Vec<u8>);
}

pub fn handle(device: &impl Device, request: WDFREQUEST, code: u32) {
    match code {
        GET_DEVICE_DESCRIPTOR => {
            // HID_DESCRIPTOR: length, type, version, country, count, report type.
            let [lo, hi] = (device.descriptor().len() as u16).to_le_bytes();
            complete_with(request, &[9, 0x21, 0x11, 0x01, 0, 1, 0x22, lo, hi]);
        }
        GET_REPORT_DESCRIPTOR => complete_with(request, device.descriptor()),
        GET_DEVICE_ATTRIBUTES => {
            // HID_DEVICE_ATTRIBUTES: 32-bit size, three ids, 11 reserved words.
            let mut a = [0; 32];
            let (vendor, product) = device.ids();
            a[0] = 32;
            a[4..6].copy_from_slice(&vendor.to_le_bytes());
            a[6..8].copy_from_slice(&product.to_le_bytes());
            a[8..10].copy_from_slice(&device.version().to_le_bytes());
            complete_with(request, &a);
        }
        READ_REPORT => device.reports().read(request),
        WRITE_REPORT | UMDF_SET_OUTPUT_REPORT => match input(request) {
            Ok(report) => device.write(request, report),
            Err(status) => complete(request, status),
        },
        #[cfg(feature = "selftest")]
        UMDF_GET_INPUT_REPORT => {
            let id = input(request).ok().and_then(|i| i.first().copied());
            match id.and_then(|id| device.current(id)) {
                Some(report) => complete_with(request, &report),
                None => complete(request, STATUS_NOT_SUPPORTED),
            }
        }
        GET_STRING => match input(request) {
            Ok(id) if id.len() >= 2 => {
                let s = device.strings();
                // HID_STRING_ID_IMANUFACTURER, IPRODUCT, ISERIALNUMBER.
                let text = match u16::from_le_bytes([id[0], id[1]]) {
                    14 => &s.manufacturer,
                    15 => &s.product,
                    16 => &s.serial,
                    _ => return complete(request, STATUS_NOT_SUPPORTED),
                };
                let bytes: Vec<u8> =
                    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                complete_with(request, &bytes);
            }
            _ => complete(request, STATUS_NOT_SUPPORTED),
        },
        _ => complete(request, STATUS_NOT_SUPPORTED),
    }
}

pub fn complete_write(request: WDFREQUEST, len: usize) {
    call!(WdfRequestSetInformation, request, len as u64);
    complete(request, STATUS_SUCCESS);
}
