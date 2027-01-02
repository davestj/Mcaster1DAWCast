// SPDX-License-Identifier: GPL-3.0-or-later
//! A view in the host's window. Its class is made while running: a program may load us as VST3 and as Audio Unit at the same
//! time, and two classes can't have one name.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_void};
use std::ptr::NonNull;
use std::sync::{Arc, OnceLock};

use egui::{Modifiers, PointerButton, vec2};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSView};
use objc2_foundation::{NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSTimer};
use wgpu::rwh::{AppKitDisplayHandle, AppKitWindowHandle, RawDisplayHandle, RawWindowHandle};

use crate::Core;
use crate::face::{Face, Hands};

const INNER: &std::ffi::CStr = c"mc1Inner";

#[derive(Default)]
struct Inner {
    face: RefCell<Option<Face>>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    busy: Cell<bool>,
}

/// A class of ours under a name that nobody else has.
fn named(what: &str, above: &AnyClass, fill: impl FnOnce(&mut ClassBuilder)) -> &'static AnyClass {
    static HERE: u8 = 0;
    let mut builder = (0..).find_map(|n| {
        let name = CString::new(format!("MC1{what}_{:x}_{n}", &raw const HERE as usize)).ok()?;
        ClassBuilder::new(&name, above)
    });
    // There is always a free number.
    match &mut builder {
        Some(b) => fill(b),
        None => return class!(NSObject),
    }
    builder.map_or(class!(NSObject), ClassBuilder::register)
}

fn inner(view: &NSView) -> Option<&Inner> {
    let ivar = view.class().instance_variable(INNER)?;
    // SAFETY: set once after `new` and freed in `dealloc`.
    unsafe { (*ivar.load_ptr::<*const c_void>(view)).cast::<Inner>().as_ref() }
}

/// The host may answer a change by calling us again, which must not find us at work.
fn with(view: &NSView, f: impl FnOnce(&mut Face)) {
    if let Some(Ok(mut face)) = inner(view).map(|i| i.face.try_borrow_mut()) && let Some(face) = face.as_mut() { f(face) }
}

fn place(view: &NSView, e: &NSEvent) -> (f32, f32) {
    let p = view.convertPoint_fromView(e.locationInWindow(), None);
    (p.x as f32, p.y as f32)
}

fn modifiers(e: &NSEvent) -> Modifiers {
    let f = e.modifierFlags();
    let has = |m| f.contains(m);
    let command = has(NSEventModifierFlags::Command);
    Modifiers { alt: has(NSEventModifierFlags::Option), ctrl: has(NSEventModifierFlags::Control), shift: has(NSEventModifierFlags::Shift), mac_cmd: command, command }
}

extern "C-unwind" fn yes(_: &NSView, _: Sel) -> Bool {
    Bool::YES
}
extern "C-unwind" fn yes_to(_: &NSView, _: Sel, _: *mut NSEvent) -> Bool {
    Bool::YES
}
fn press(view: &NSView, e: &NSEvent, button: PointerButton, down: bool) {
    let (x, y) = place(view, e);
    with(view, |f| f.pressed(x, y, button, down, modifiers(e)));
}
extern "C-unwind" fn down(view: &NSView, _: Sel, e: &NSEvent) {
    press(view, e, PointerButton::Primary, true);
}
extern "C-unwind" fn up(view: &NSView, _: Sel, e: &NSEvent) {
    press(view, e, PointerButton::Primary, false);
}
extern "C-unwind" fn right_down(view: &NSView, _: Sel, e: &NSEvent) {
    press(view, e, PointerButton::Secondary, true);
}
extern "C-unwind" fn right_up(view: &NSView, _: Sel, e: &NSEvent) {
    press(view, e, PointerButton::Secondary, false);
}
extern "C-unwind" fn moved(view: &NSView, _: Sel, e: &NSEvent) {
    let (x, y) = place(view, e);
    with(view, |f| f.moved(x, y));
}
extern "C-unwind" fn exited(view: &NSView, _: Sel, _: &NSEvent) {
    with(view, Face::left);
}
extern "C-unwind" fn wheel(view: &NSView, _: Sel, e: &NSEvent) {
    let by = vec2(e.scrollingDeltaX() as f32, e.scrollingDeltaY() as f32);
    with(view, |f| f.wheel(by, e.hasPreciseScrollingDeltas(), modifiers(e)));
}

extern "C-unwind" fn tick(view: &NSView, _: Sel, _: *mut AnyObject) {
    let Some(i) = inner(view) else { return };
    if i.busy.replace(true) { return }
    let (size, scale) = (view.bounds().size, view.window().map_or(2.0, |w| w.backingScaleFactor()));
    with(view, |f| {
        f.resize(((size.width * scale).round() as u32, (size.height * scale).round() as u32), scale as f32);
        f.tick();
    });
    i.busy.set(false);
}

/// The timer keeps the view alive, so it runs only while there is a window.
extern "C-unwind" fn window(view: &NSView, _: Sel) {
    let Some(i) = inner(view) else { return };
    if let Some(t) = i.timer.take() { t.invalidate() }
    if view.window().is_none() { return }
    unsafe {
        let t = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(1.0 / 60.0, view, sel!(mc1Tick:), None, true);
        NSRunLoop::currentRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
        i.timer.replace(Some(t));
        // Moves are wanted also when nothing is pressed: enter and exit, moves, in any program, all that is visible.
        const OPTIONS: usize = 0x01 | 0x02 | 0x80 | 0x200;
        let area: Allocated<AnyObject> = msg_send![class!(NSTrackingArea), alloc];
        let area: Retained<AnyObject> = msg_send![area, initWithRect: view.bounds(), options: OPTIONS, owner: view, userInfo: std::ptr::null::<AnyObject>()];
        let _: () = msg_send![view, addTrackingArea: &*area];
    }
}

extern "C-unwind" fn dealloc(view: NonNull<NSView>, _: Sel) {
    unsafe {
        let v = view.as_ref();
        if let Some(i) = inner(v) { drop(Box::from_raw(std::ptr::from_ref(i).cast_mut())) }
        let _: () = msg_send![super(view.as_ptr(), class!(NSView)), dealloc];
    }
}

fn of_view() -> &'static AnyClass {
    static CLASS: OnceLock<&AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| named("View", class!(NSView), |b| {
        b.add_ivar::<*const c_void>(INNER);
        // SAFETY: each is as the system calls it.
        unsafe {
            b.add_method(sel!(isFlipped), yes as extern "C-unwind" fn(_, _) -> _);
            b.add_method(sel!(acceptsFirstMouse:), yes_to as extern "C-unwind" fn(_, _, _) -> _);
            for (s, f) in [
                (sel!(mouseDown:), down as extern "C-unwind" fn(&NSView, Sel, &NSEvent)), (sel!(mouseUp:), up), (sel!(rightMouseDown:), right_down), (sel!(rightMouseUp:), right_up),
                (sel!(mouseMoved:), moved), (sel!(mouseDragged:), moved), (sel!(rightMouseDragged:), moved), (sel!(mouseExited:), exited), (sel!(scrollWheel:), wheel),
            ] { b.add_method(s, f as extern "C-unwind" fn(_, _, _)) }
            b.add_method(sel!(mc1Tick:), tick as extern "C-unwind" fn(_, _, _));
            b.add_method(sel!(viewDidMoveToWindow), window as extern "C-unwind" fn(_, _));
            b.add_method(sel!(dealloc), dealloc as extern "C-unwind" fn(_, _));
        }
    }))
}

/// A view that isn't in a window yet. Only on the main thread.
pub fn view(core: &Arc<Core>, hands: Hands) -> Option<Retained<NSView>> {
    let (w, h) = crate::face::size(core.about);
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w.into(), h.into()));
    let class = of_view();
    let view: Retained<NSView> = unsafe {
        let new: Allocated<NSView> = msg_send![class, alloc];
        msg_send![new, initWithFrame: frame]
    };
    let ivar = class.instance_variable(INNER)?;
    unsafe { *ivar.load_ptr::<*const c_void>(&view) = Box::into_raw(Box::new(Inner::default())).cast_const().cast() };
    view.setWantsLayer(true);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let handle = RawWindowHandle::AppKit(AppKitWindowHandle::new(NonNull::from(&*view).cast()));
    // SAFETY: the view frees the face, and with it the surface, before itself.
    let surface = unsafe { instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle: Some(RawDisplayHandle::AppKit(AppKitDisplayHandle::new())), raw_window_handle: handle }) }.inspect_err(|e| eprintln!("MC1: {e}")).ok()?;
    let face = Face::new(core.clone(), hands, instance, surface, ((w * 2.0) as u32, (h * 2.0) as u32), 2.0)?;
    inner(&view)?.face.replace(Some(face));
    Some(view)
}

/// For VST3: a view in the host's one.
pub struct Window(Retained<NSView>);

pub const KIND: vst3::Steinberg::FIDString = vst3::Steinberg::kPlatformTypeNSView;

impl Window {
    /// Units of `size` for each point.
    pub fn scale() -> f32 {
        1.0
    }

    /// # Safety
    /// `parent` has to be what the host gives.
    pub unsafe fn open(parent: *mut c_void, core: &Arc<Core>, hands: Hands, _: f32) -> Option<Self> {
        let parent = unsafe { parent.cast::<NSView>().as_ref() }?;
        let view = view(core, hands)?;
        parent.addSubview(&view);
        Some(Self(view))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.0.removeFromSuperview();
    }
}

/// For a test on the main thread: presses at a place of an effect's view, drags upwards and lets go, as a mouse would.
/// Gives back what the host was told, and how the first value changed.
#[doc(hidden)]
pub fn trial(about: &'static mc1::About, x: f64, y: f64) -> Option<(Vec<(Option<usize>, crate::Touch)>, [f32; 2])> {
    use objc2_app_kit::NSEventType;
    let (core, told) = (Core::new(about), std::rc::Rc::new(RefCell::new(Vec::new())));
    let to = told.clone();
    let view = view(&core, Box::new(move |n, t| to.borrow_mut().push((n, t))))?;
    let before = core.get(0);
    let tick = || unsafe { let _: () = msg_send![&*view, mc1Tick: std::ptr::null_mut::<AnyObject>()]; };
    let send = |kind, y| {
        let at = view.convertPoint_toView(NSPoint::new(x, y), None);
        let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind, at, NSEventModifierFlags::empty(), 0.0, 0, None, 0, 1, 1.0);
        let Some(e) = e else { return };
        match kind {
            NSEventType::LeftMouseDown => view.mouseDown(&e),
            NSEventType::LeftMouseUp => view.mouseUp(&e),
            _ => view.mouseDragged(&e),
        }
        tick();
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    (0..3).for_each(|_| tick());
    send(NSEventType::LeftMouseDown, y);
    (1..8).for_each(|n| send(NSEventType::LeftMouseDragged, y - f64::from(n) * 5.0));
    send(NSEventType::LeftMouseUp, y - 35.0);
    (0..2).for_each(|_| tick());
    let all = told.borrow().clone();
    Some((all, [before, core.get(0)]))
}
