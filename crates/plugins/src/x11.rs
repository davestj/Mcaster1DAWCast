// SPDX-License-Identifier: GPL-3.0-or-later
//! A window in the host's one, with a connection of its own. The host tells us when there is news and when time has passed.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, AsRawFd};
use std::ptr::NonNull;
use std::sync::Arc;

use egui::{Modifiers, PointerButton, vec2};
use vst3::Steinberg::Linux::*;
use vst3::{Class, ComPtr, ComWrapper};
use wgpu::rwh::{DisplayHandle, HandleError, HasDisplayHandle, RawDisplayHandle, RawWindowHandle, XcbDisplayHandle, XcbWindowHandle};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

use crate::Core;
use crate::face::{Face, Hands};

pub const KIND: vst3::Steinberg::FIDString = vst3::Steinberg::kPlatformTypeX11EmbedWindowID;

struct Inner {
    /// Goes before the connection it draws through.
    face: RefCell<Option<Face>>,
    window: u32,
    scale: f32,
    at: Cell<(f32, f32)>,
    x: XCBConnection,
}

impl Class for Inner {
    type Interfaces = (IEventHandler, ITimerHandler);
}

fn modifiers(s: KeyButMask) -> Modifiers {
    let has = |m: KeyButMask| u16::from(s) & u16::from(m) != 0;
    let ctrl = has(KeyButMask::CONTROL);
    Modifiers { alt: has(KeyButMask::MOD1), ctrl, shift: has(KeyButMask::SHIFT), mac_cmd: false, command: ctrl }
}

impl Inner {
    /// The host may answer a change by calling us again, which must not find us at work.
    fn with(&self, f: impl FnOnce(&mut Face)) {
        if let Ok(mut face) = self.face.try_borrow_mut() && let Some(face) = face.as_mut() { f(face) }
    }

    fn news(&self) {
        while let Ok(Some(e)) = self.x.poll_for_event() {
            let place = |x: i16, y: i16| (f32::from(x) / self.scale, f32::from(y) / self.scale);
            match e {
                Event::MotionNotify(e) => { let (x, y) = place(e.event_x, e.event_y); self.at.set((x, y)); self.with(|f| f.moved(x, y)) }
                Event::ButtonPress(e) | Event::ButtonRelease(e) => {
                    let (x, y) = place(e.event_x, e.event_y);
                    let (down, m) = (e.response_type & 0x7F == BUTTON_PRESS_EVENT, modifiers(e.state));
                    let button = match e.detail { 1 => Some(PointerButton::Primary), 3 => Some(PointerButton::Secondary), _ => None };
                    // Wheels are buttons here.
                    let by = match e.detail { 4 => vec2(0.0, 1.0), 5 => vec2(0.0, -1.0), 6 => vec2(1.0, 0.0), 7 => vec2(-1.0, 0.0), _ => vec2(0.0, 0.0) };
                    self.with(|f| if let Some(b) = button { f.pressed(x, y, b, down, m) } else if down && by != vec2(0.0, 0.0) { f.wheel(by, false, m) });
                }
                Event::LeaveNotify(_) => self.with(Face::left),
                _ => {}
            }
        }
    }
}

impl IEventHandlerTrait for Inner {
    unsafe fn onFDIsSet(&self, _: FileDescriptor) {
        self.news();
    }
}

impl ITimerHandlerTrait for Inner {
    unsafe fn onTimer(&self) {
        self.news();
        self.with(Face::tick);
    }
}

#[derive(Debug)]
struct Display(RawDisplayHandle);

// SAFETY: the connection may be used from any thread, and outlives everything that draws through it.
unsafe impl Send for Display {}
unsafe impl Sync for Display {}

impl HasDisplayHandle for Display {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(unsafe { DisplayHandle::borrow_raw(self.0) })
    }
}

pub struct Window {
    inner: ComWrapper<Inner>,
    turns: ComPtr<IRunLoop>,
}

impl Window {
    /// Pixels for each point, if the host hasn't said.
    pub fn scale() -> f32 {
        1.0
    }

    /// # Safety
    /// `parent` has to be what the host gives.
    pub unsafe fn open(parent: *mut c_void, core: &Arc<Core>, hands: Hands, scale: f32, turns: ComPtr<IRunLoop>) -> Option<Self> {
        let (w, h) = crate::face::size(core.about);
        let pixels = ((w * scale).round() as u32, (h * scale).round() as u32);
        let (x, screen) = XCBConnection::connect(None).ok()?;
        let window = x.generate_id().ok()?;
        let events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW | EventMask::EXPOSURE;
        let look = CreateWindowAux::new().event_mask(events);
        x.create_window(0, window, parent as usize as u32, 0, 0, pixels.0 as u16, pixels.1 as u16, 0, WindowClass::INPUT_OUTPUT, 0, &look).ok()?.check().ok()?;
        x.map_window(window).ok()?;
        x.sync().ok()?;
        let visual = x.get_window_attributes(window).ok()?.reply().ok()?.visual;
        let display = RawDisplayHandle::Xcb(XcbDisplayHandle::new(NonNull::new(x.get_raw_xcb_connection()), screen as i32));
        let mut handle = XcbWindowHandle::new(NonZeroU32::new(window)?);
        handle.visual_id = NonZeroU32::new(visual);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(Box::new(Display(display))));
        let target = wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle: Some(display), raw_window_handle: RawWindowHandle::Xcb(handle) };
        let fd = x.as_fd().as_raw_fd();
        // SAFETY: `Inner` frees the face, and with it the surface, before the connection.
        let surface = unsafe { instance.create_surface_unsafe(target) }.ok()?;
        let face = Face::new(core.clone(), hands, instance, surface, pixels, scale)?;
        let inner = ComWrapper::new(Inner { face: RefCell::new(Some(face)), window, scale, at: Cell::default(), x });
        unsafe {
            turns.registerEventHandler(inner.as_com_ref::<IEventHandler>()?.as_ptr(), fd);
            turns.registerTimer(inner.as_com_ref::<ITimerHandler>()?.as_ptr(), 16);
        }
        Some(Self { inner, turns })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if let Some(h) = self.inner.as_com_ref::<IEventHandler>() { self.turns.unregisterEventHandler(h.as_ptr()); }
            if let Some(h) = self.inner.as_com_ref::<ITimerHandler>() { self.turns.unregisterTimer(h.as_ptr()); }
        }
        self.inner.face.take();
        let _ = self.inner.x.destroy_window(self.inner.window);
        let _ = self.inner.x.sync();
    }
}
