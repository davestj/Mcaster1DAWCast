// SPDX-License-Identifier: GPL-3.0-or-later
//! The window as VST3 hosts know it.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_void};
use std::rc::Rc;
use std::sync::Arc;

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper};

use crate::Core;
use crate::face::{Hands, Touch, size};
use crate::vst::BYPASS;
use crate::window::{KIND, Window};

/// The host's ear for what hands do. It may come later than the window.
pub type Handler = Rc<RefCell<Option<ComPtr<IComponentHandler>>>>;

struct View {
    core: Arc<Core>,
    handler: Handler,
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    window: RefCell<Option<Window>>,
    scale: Cell<f32>,
}

impl Class for View {
    type Interfaces = (IPlugView, IPlugViewContentScaleSupport);
}

pub fn create(core: &Arc<Core>, handler: &Handler) -> *mut IPlugView {
    let view = View { core: core.clone(), handler: handler.clone(), frame: RefCell::default(), window: RefCell::default(), scale: Cell::new(Window::scale()) };
    ComWrapper::new(view).to_com_ptr::<IPlugView>().map_or(std::ptr::null_mut(), ComPtr::into_raw)
}

fn hands(handler: &Handler) -> Hands {
    let handler = handler.clone();
    Box::new(move |n, touch| {
        let Some(h) = handler.borrow().clone() else { return };
        let id = n.map_or(BYPASS, |n| n as ParamID);
        // SAFETY: on the window's thread, as the host expects.
        unsafe {
            match touch {
                Touch::Begin => h.beginEdit(id),
                Touch::Turn(to) => h.performEdit(id, to.into()),
                Touch::End => h.endEdit(id),
            };
        }
    })
}

impl IPlugViewContentScaleSupportTrait for View {
    unsafe fn setContentScaleFactor(&self, factor: IPlugViewContentScaleSupport_::ScaleFactor) -> tresult {
        if cfg!(target_os = "macos") || !(0.5..=8.0).contains(&factor) || self.window.borrow().is_some() { return kResultFalse }
        self.scale.set(factor);
        kResultOk
    }
}

impl IPlugViewTrait for View {
    unsafe fn isPlatformTypeSupported(&self, kind: FIDString) -> tresult {
        if !kind.is_null() && unsafe { CStr::from_ptr(kind) == CStr::from_ptr(KIND) } { kResultOk } else { kResultFalse }
    }
    unsafe fn attached(&self, parent: *mut c_void, kind: FIDString) -> tresult {
        if parent.is_null() || unsafe { self.isPlatformTypeSupported(kind) } != kResultOk { return kInvalidArgument }
        #[cfg(not(target_os = "linux"))]
        let window = unsafe { Window::open(parent, &self.core, hands(&self.handler), self.scale.get()) };
        #[cfg(target_os = "linux")]
        let window = {
            let Some(turns) = self.frame.borrow().as_ref().and_then(|f| f.cast::<Linux::IRunLoop>()) else { return kInternalError };
            unsafe { Window::open(parent, &self.core, hands(&self.handler), self.scale.get(), turns) }
        };
        let good = window.is_some();
        self.window.replace(window);
        if good { kResultOk } else { kInternalError }
    }
    unsafe fn removed(&self) -> tresult {
        let window = self.window.take();
        if window.is_some() { kResultOk } else { kResultFalse }
    }
    unsafe fn onWheel(&self, _: f32) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyDown(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyUp(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }
    unsafe fn getSize(&self, to: *mut ViewRect) -> tresult {
        if to.is_null() { return kInvalidArgument }
        let (w, h) = size(self.core.about);
        let px = |v: f32| (v * self.scale.get()).round() as int32;
        unsafe { *to = ViewRect { left: 0, top: 0, right: px(w), bottom: px(h) } };
        kResultOk
    }
    unsafe fn onSize(&self, _: *mut ViewRect) -> tresult {
        kResultOk
    }
    unsafe fn onFocus(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        self.frame.replace(unsafe { ComRef::from_raw(frame) }.map(|f| f.to_com_ptr()));
        kResultOk
    }
    unsafe fn canResize(&self) -> tresult {
        kResultFalse
    }
    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        unsafe { self.getSize(rect) }
    }
}
