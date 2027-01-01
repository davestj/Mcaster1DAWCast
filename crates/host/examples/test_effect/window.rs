//! The effect's window. Only once it has been asked to draw, and a timer has rung three times,
//! does it turn its knob and grow: a host that delivers neither is found out.

use std::cell::{Cell, RefCell};

use super::*;

const SMALL: (i32, i32) = (300, 200);
const LARGE: (i32, i32) = (500, 300);

struct Knob {
    drawn: Cell<bool>,
    rings: Cell<u32>,
    frame: ComPtr<IPlugFrame>,
    view: *mut IPlugView,
    handler: Option<ComPtr<IComponentHandler>>,
}

impl Knob {
    fn ring(&self) {
        if !self.drawn.get() {
            return;
        }
        self.rings.set(self.rings.get() + 1);
        if self.rings.get() != 3 {
            return;
        }
        unsafe {
            if let Some(h) = &self.handler {
                h.beginEdit(0);
                h.performEdit(0, 0.25);
                h.endEdit(0);
            }
            let mut r = ViewRect { left: 0, top: 0, right: LARGE.0, bottom: LARGE.1 };
            self.frame.resizeView(self.view, &mut r);
        }
    }
}

pub struct View {
    handler: Option<ComPtr<IComponentHandler>>,
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    works: RefCell<Option<works::Works>>,
    me: Cell<*mut IPlugView>,
}

pub fn create(handler: Option<ComPtr<IComponentHandler>>) -> *mut IPlugView {
    let view = View { handler, frame: RefCell::default(), works: RefCell::default(), me: Cell::new(std::ptr::null_mut()) };
    let view = ComWrapper::new(view);
    let raw = view.to_com_ptr::<IPlugView>().unwrap().into_raw();
    view.me.set(raw);
    raw
}

impl Class for View {
    type Interfaces = (IPlugView,);
}

impl IPlugViewTrait for View {
    unsafe fn isPlatformTypeSupported(&self, kind: FIDString) -> tresult {
        let ours = unsafe { CStr::from_ptr(kind) == CStr::from_ptr(works::KIND) };
        if ours { kResultOk } else { kResultFalse }
    }
    unsafe fn attached(&self, parent: *mut c_void, _: FIDString) -> tresult {
        let Some(frame) = self.frame.borrow().clone() else { return kInternalError };
        let knob = Knob { drawn: Cell::default(), rings: Cell::default(), frame, view: self.me.get(), handler: self.handler.clone() };
        let works = works::open(parent, knob);
        let good = works.is_some();
        self.works.replace(works);
        if good { kResultOk } else { kInternalError }
    }
    unsafe fn removed(&self) -> tresult {
        let Some(works) = self.works.take() else { return kResultFalse };
        works::close(works);
        kResultOk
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
    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        unsafe { *size = ViewRect { left: 0, top: 0, right: SMALL.0, bottom: SMALL.1 } };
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
    unsafe fn checkSizeConstraint(&self, _: *mut ViewRect) -> tresult {
        kResultOk
    }
}

/// X11 with a connection of its own, whose news and timer come through the host.
#[cfg(target_os = "linux")]
mod works {
    use std::os::fd::AsRawFd;

    use vst3::Steinberg::Linux::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::*;
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    use super::*;

    pub const KIND: FIDString = kPlatformTypeX11EmbedWindowID;

    pub struct Inner {
        x: RustConnection,
        id: u32,
        knob: Knob,
    }

    pub type Works = ComWrapper<Inner>;

    impl Class for Inner {
        type Interfaces = (IEventHandler, ITimerHandler);
    }

    impl IEventHandlerTrait for Inner {
        unsafe fn onFDIsSet(&self, _: FileDescriptor) {
            while let Ok(Some(e)) = self.x.poll_for_event() {
                self.knob.drawn.set(self.knob.drawn.get() || matches!(e, Event::Expose(_)));
            }
        }
    }

    impl ITimerHandlerTrait for Inner {
        unsafe fn onTimer(&self) {
            self.knob.ring();
        }
    }

    pub fn open(parent: *mut c_void, knob: Knob) -> Option<Works> {
        let (x, _) = x11rb::connect(None).ok()?;
        let id = x.generate_id().ok()?;
        let look = CreateWindowAux::new().background_pixel(0x0ea5e9).event_mask(EventMask::EXPOSURE);
        let (w, h) = (LARGE.0 as u16, LARGE.1 as u16);
        x.create_window(0, id, parent as usize as u32, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, 0, &look).ok()?;
        x.map_window(id).ok()?;
        x.sync().ok()?;
        let turns = knob.frame.cast::<IRunLoop>()?;
        let fd = x.stream().as_raw_fd();
        let works = ComWrapper::new(Inner { x, id, knob });
        unsafe {
            turns.registerEventHandler(works.as_com_ref::<IEventHandler>()?.as_ptr(), fd);
            turns.registerTimer(works.as_com_ref::<ITimerHandler>()?.as_ptr(), 20);
        }
        Some(works)
    }

    pub fn close(works: Works) {
        let turns = works.knob.frame.cast::<IRunLoop>().unwrap();
        unsafe {
            turns.unregisterEventHandler(works.as_com_ref::<IEventHandler>().unwrap().as_ptr());
            turns.unregisterTimer(works.as_com_ref::<ITimerHandler>().unwrap().as_ptr());
        }
        let _ = works.x.destroy_window(works.id);
        let _ = works.x.sync();
    }
}

/// A child window, whose messages the host's loop has to pass on.
#[cfg(windows)]
mod works {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::w;

    use super::*;

    pub const KIND: FIDString = kPlatformTypeHWND;

    pub struct Works {
        window: HWND,
        _knob: Box<Knob>,
    }

    unsafe extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            let knob = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Knob).as_ref();
            match (message, knob) {
                (WM_PAINT, Some(k)) => k.drawn.set(true),
                (WM_TIMER, Some(k)) => k.ring(),
                _ => {}
            }
            DefWindowProcW(window, message, w, l)
        }
    }

    pub fn open(parent: *mut c_void, knob: Knob) -> Option<Works> {
        let knob = Box::new(knob);
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(answer),
                hbrBackground: CreateSolidBrush(0xe9a50e), // blue comes first here
                lpszClassName: w!("Mcaster1DAWCastTestEffect"),
                ..std::mem::zeroed()
            };
            RegisterClassW(&class); // fails harmlessly the second time
            let style = WS_CHILD | WS_VISIBLE;
            let window = CreateWindowExW(0, class.lpszClassName, null(), style, 0, 0, LARGE.0, LARGE.1, parent, null_mut(), null_mut(), null());
            if window.is_null() {
                return None;
            }
            SetWindowLongPtrW(window, GWLP_USERDATA, &raw const *knob as isize);
            SetTimer(window, 1, 20, None);
            Some(Works { window, _knob: knob })
        }
    }

    pub fn close(works: Works) {
        unsafe { DestroyWindow(works.window) };
    }
}
