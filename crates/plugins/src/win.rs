// SPDX-License-Identifier: GPL-3.0-or-later
//! A child window in the host's one. The host's loop brings its messages.

use std::cell::RefCell;
use std::ffi::c_void;
use std::num::NonZeroIsize;
use std::ptr::{null, null_mut};
use std::sync::Arc;

use egui::{Modifiers, PointerButton, vec2};
use wgpu::rwh::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::Core;
use crate::face::{Face, Hands};

pub const KIND: vst3::Steinberg::FIDString = vst3::Steinberg::kPlatformTypeHWND;
const CLASS: *const u16 = w!("Mcaster1MC1Effect");

struct Inner {
    face: RefCell<Option<Face>>,
    scale: f32,
}

pub struct Window {
    window: HWND,
    inner: Box<Inner>,
}

/// The file we are in, not the program that loaded it.
fn here() -> HMODULE {
    let mut all = null_mut();
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, answer as *const u16, &raw mut all) };
    all
}

/// Before the file is let go, or its next loading would find a class without a program.
pub fn forget() {
    unsafe { UnregisterClassW(CLASS, here()) };
}

fn modifiers() -> Modifiers {
    let down = |k: u16| unsafe { GetKeyState(k.into()) } < 0;
    let ctrl = down(VK_CONTROL);
    Modifiers { alt: down(VK_MENU), ctrl, shift: down(VK_SHIFT), mac_cmd: false, command: ctrl }
}

unsafe extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(inner) = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Inner).as_ref() else { return DefWindowProcW(window, message, w, l) };
        let (x, y) = (l as i16 as i32, (l >> 16) as i16 as i32);
        let at = |x: i32, y: i32| (x as f32 / inner.scale, y as f32 / inner.scale);
        // The host may answer a change by calling us again, which must not find us at work.
        let with = |f: &mut dyn FnMut(&mut Face)| if let Ok(mut face) = inner.face.try_borrow_mut() && let Some(face) = face.as_mut() { f(face) };
        let press = |button, down: bool| {
            if down { SetCapture(window); } else { ReleaseCapture(); }
            let (x, y) = at(x, y);
            with(&mut |f| f.pressed(x, y, button, down, modifiers()));
        };
        match message {
            WM_TIMER => with(&mut |f| f.tick()),
            WM_PAINT => { ValidateRect(window, null()); }
            WM_MOUSEMOVE => {
                let mut leave = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                TrackMouseEvent(&raw mut leave);
                let (x, y) = at(x, y);
                with(&mut |f| f.moved(x, y));
            }
            WM_MOUSELEAVE => with(&mut |f| f.left()),
            WM_LBUTTONDOWN => press(PointerButton::Primary, true),
            WM_LBUTTONUP => press(PointerButton::Primary, false),
            WM_RBUTTONDOWN => press(PointerButton::Secondary, true),
            WM_RBUTTONUP => press(PointerButton::Secondary, false),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let by = ((w >> 16) as i16 as f32) / 120.0;
                let mut p = POINT { x, y };
                ScreenToClient(window, &raw mut p);
                let (x, y) = at(p.x, p.y);
                with(&mut |f| {
                    f.moved(x, y);
                    f.wheel(if message == WM_MOUSEWHEEL { vec2(0.0, by) } else { vec2(-by, 0.0) }, false, modifiers());
                });
            }
            WM_ERASEBKGND => return 1,
            _ => return DefWindowProcW(window, message, w, l),
        }
        0
    }
}

impl Window {
    /// Pixels for each point, if the host hasn't said.
    pub fn scale() -> f32 {
        unsafe { GetDpiForSystem() as f32 / 96.0 }.max(1.0)
    }

    /// # Safety
    /// `parent` has to be what the host gives.
    pub unsafe fn open(parent: *mut c_void, core: &Arc<Core>, hands: Hands, scale: f32) -> Option<Self> {
        let (w, h) = crate::face::size(core.about);
        let pixels = ((w * scale).round() as u32, (h * scale).round() as u32);
        let inner = Box::new(Inner { face: RefCell::default(), scale });
        unsafe {
            let class = WNDCLASSW { lpfnWndProc: Some(answer), hInstance: here(), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: CLASS, ..std::mem::zeroed() };
            RegisterClassW(&raw const class); // fails harmlessly the second time
            let window = CreateWindowExW(0, CLASS, null(), WS_CHILD | WS_VISIBLE, 0, 0, pixels.0 as i32, pixels.1 as i32, parent, null_mut(), here(), null());
            let handle = NonZeroIsize::new(window as isize)?;
            let all = Self { window, inner }; // closes the window if the rest fails
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let target = wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())), raw_window_handle: RawWindowHandle::Win32(Win32WindowHandle::new(handle)) };
            let surface = instance.create_surface_unsafe(target).ok()?;
            let face = Face::new(core.clone(), hands, instance, surface, pixels, scale)?;
            all.inner.face.replace(Some(face));
            SetWindowLongPtrW(window, GWLP_USERDATA, &raw const *all.inner as isize);
            SetTimer(window, 1, 16, None);
            Some(all)
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { SetWindowLongPtrW(self.window, GWLP_USERDATA, 0) };
        self.inner.face.take();
        unsafe { DestroyWindow(self.window) };
    }
}
