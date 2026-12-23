// SPDX-License-Identifier: GPL-3.0-or-later
//! The real controller, or its 2.4G adapter.

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

use switchpad_core::{
    command::Packet,
    rumble::Rumble,
    session::{self, Notice, Output, Session},
    xinput::Layout,
};
use wdk_sys::STATUS_DEVICE_NOT_READY;

use crate::{
    hid::{self, Reports, Strings},
    link::{Link, lock},
    player::Player,
    wdf::{
        self, ContextType, Device, DeviceInit, Request, Timer,
        usb::{PACKET_LEN, Pipes, UsbDevice},
    },
};

static CONTEXT: ContextType<Usb> = ContextType::new(c"SwitchPadUsb", &CONTEXT);

/// Set by layout.ps1. Without it the labels count, so that A confirms as on a
/// Switch. Programs that read the controller itself have a setting of their own.
const BY_POSITION: &str = "ButtonsByPosition";

struct Hardware {
    pipes: Pipes,
    /// The controller's own HID descriptor, so programs see no change.
    descriptor: Vec<u8>,
    version: u16,
    strings: Strings,
}

#[derive(Default)]
struct State {
    /// Present while the controller is powered.
    session: Option<Session>,
    /// Keeps the number taken for as long as the session.
    player: Option<Player>,
    /// When the timer fires next.
    armed: Option<u64>,
}

pub struct Usb {
    link: Arc<Link>,
    timer: Timer,
    started: Instant,
    reports: Reports,
    hardware: OnceLock<Hardware>,
    state: Mutex<State>,
}

pub fn add(init: DeviceInit) -> wdf::Result<()> {
    init.create(|device| {
        Ok(Usb {
            link: Link::of(&device.id(&wdf::INSTANCE_ID)?),
            timer: Timer::new::<Usb>(device)?,
            started: Instant::now(),
            reports: Reports::new(device, 32)?,
            hardware: OnceLock::new(),
            state: Mutex::default(),
        })
    })
}

impl wdf::Driver for Usb {
    const CONTEXT: &'static ContextType<Self> = &CONTEXT;

    fn prepare(&self, device: Device) -> wdf::Result<()> {
        if self.hardware.get().is_none() {
            let hardware = open(device)
                .inspect_err(|status| wdf::log(&format!("USB setup failed: {status:#x}")))?;
            let _ = self.hardware.set(hardware);
        }
        Ok(())
    }

    fn power_up(self: &Arc<Self>, device: Device) -> wdf::Result<()> {
        let pipes = &self.hardware.get().ok_or(STATUS_DEVICE_NOT_READY)?.pipes;
        pipes.input.start()?;
        pipes.output.start()?;
        self.link.connect_usb(self.clone());
        let by_position = device.setting(BY_POSITION).unwrap_or(0) != 0;
        self.start(if by_position { Layout::Position } else { Layout::Label });
        Ok(())
    }

    fn power_down(&self) {
        // From here on, reports no longer reach the gamepad and rumble does not come in.
        self.link.disconnect_usb(self);
        *lock(&self.state) = State::default();
        self.timer.stop();
        if let Some(hw) = self.hardware.get() {
            hw.pipes.input.stop();
            hw.pipes.output.stop();
        }
        self.reports.clear();
    }

    fn control(&self, request: Request, code: u32) {
        hid::handle(self, request, code);
    }

    fn timer(&self) {
        lock(&self.state).armed = None;
        self.event(|session, now, send| session.on_timer(now, send));
    }
}

impl wdf::usb::Reader for Usb {
    fn received(&self, data: &[u8]) {
        // HidClass expects reports of full length.
        let mut report = [0; PACKET_LEN];
        let len = data.len().min(PACKET_LEN);
        report[..len].copy_from_slice(&data[..len]);
        #[cfg(feature = "selftest")]
        crate::selftest::press(&mut report);
        self.event(|session, now, send| session.on_input(&report, now, send));
        self.reports.push(&report);
    }
}

fn open(device: Device) -> wdf::Result<Hardware> {
    let (usb, pipes) = UsbDevice::open(device)?;
    pipes.input.read_continuously::<Usb>(device)?;
    let info = usb.descriptor();
    Ok(Hardware {
        pipes,
        descriptor: usb.report_descriptor()?,
        version: info.bcdDevice,
        strings: Strings {
            manufacturer: usb.string(info.iManufacturer),
            product: usb.string(info.iProduct),
            serial: usb.string(info.iSerialNumber),
        },
    })
}

impl Usb {
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn start(&self, layout: Layout) {
        let mut s = lock(&self.state);
        let now = self.now();
        s.player = Player::new();
        let player = s.player.as_ref().map_or(0, Player::number);
        s.session = Some(Session::start(layout, player, now, &mut |p| self.send(p)));
        self.arm(&mut s, now);
    }

    /// Makes sure that the timer fires in time. It may fire too early, which saves
    /// setting it again for every report.
    fn arm(&self, s: &mut State, now: u64) {
        let Some(wake) = s.session.as_ref().map(Session::next_wake) else { return };
        if s.armed.is_none_or(|t| wake < t) {
            s.armed = Some(wake);
            self.timer.start(wake.saturating_sub(now).max(1));
        }
    }

    /// Hands an event to the session and passes on the result.
    fn event(&self, event: impl FnOnce(&mut Session, u64, session::Send) -> Output) {
        let out = {
            let mut s = lock(&self.state);
            let now = self.now();
            let Some(session) = &mut s.session else { return };
            let out = event(session, now, &mut |p| self.send(p));
            self.arm(&mut s, now);
            out
        };
        if let Some(notice) = out.notice {
            wdf::log(match notice {
                Notice::Ready => "controller is ready",
                Notice::NoAnswer => "controller does not answer, will retry",
                Notice::Silent => "controller fell silent, starting it again",
            });
        }
        // Not under the lock: `rumble` is called with the link locked.
        if let Some(gamepad) = out.gamepad {
            self.link.publish(self, gamepad);
        }
    }

    pub fn rumble(&self, strong: u16, weak: u16) {
        let mut s = lock(&self.state);
        let now = self.now();
        if let Some(session) = &mut s.session {
            session.rumble(Rumble::new(strong, weak), now, &mut |p| self.send(p));
            self.arm(&mut s, now);
        }
    }

    fn send(&self, packet: &Packet) {
        if let Some(hw) = self.hardware.get()
            && let Err(status) = hw.pipes.output.write(packet.as_bytes(), None)
        {
            wdf::log(&format!("write failed: {status:#x}"));
        }
    }
}

impl hid::Device for Usb {
    fn descriptor(&self) -> &[u8] {
        self.hardware.get().map_or(&[], |h| &h.descriptor)
    }
    fn version(&self) -> u16 {
        self.hardware.get().map_or(0, |h| h.version)
    }
    fn strings(&self) -> &Strings {
        static NONE: Strings =
            Strings { manufacturer: String::new(), product: String::new(), serial: String::new() };
        self.hardware.get().map_or(&NONE, |h| &h.strings)
    }
    fn reports(&self) -> &Reports {
        &self.reports
    }
    fn write(&self, request: Request, mut report: Vec<u8>) {
        #[cfg(feature = "selftest")]
        if crate::selftest::command(&report) {
            return hid::complete_write(request, report.len());
        }
        let forward = {
            let mut s = lock(&self.state);
            let now = self.now();
            s.session.as_mut().map(|session| session.filter_output(&mut report, now))
        };
        match (forward, self.hardware.get()) {
            (Some(false), _) => hid::complete_write(request, report.len()),
            (Some(true), Some(hw)) => {
                request.set_len(report.len());
                // An error completes the request, so the program learns of it.
                let _ = hw.pipes.output.write(&report, Some(request));
            }
            _ => request.complete(STATUS_DEVICE_NOT_READY),
        }
    }
}
