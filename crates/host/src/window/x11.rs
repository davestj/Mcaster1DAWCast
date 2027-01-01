//! Plugin windows on Linux. VST3 editors are X11 windows; on a Wayland desktop they go through XWayland.

use std::cell::Cell;
use std::os::fd::AsRawFd;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use x11rb::connection::Connection;
use x11rb::properties::WmSizeHints;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::turns;
use crate::Effect;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _NET_WM_NAME,
        UTF8_STRING,
        _NET_ACTIVE_WINDOW,
    }
}

struct Display {
    x: RustConnection,
    root: u32,
    white: u32,
    atoms: Atoms,
}

/// Connected when the first window opens, so that effects work without any display.
#[derive(Default)]
pub struct Screen {
    display: Option<Rc<Display>>,
    /// The open window, and whether it is shown.
    window: Option<(u32, Rc<Cell<bool>>)>,
}

pub struct Window {
    display: Rc<Display>,
    id: u32,
    shown: Rc<Cell<bool>>,
    size: Cell<(u16, u16)>,
}

impl Screen {
    pub fn new() -> Result<Self> {
        Ok(Self::default())
    }

    /// Give the plugin and its window this many seconds for what they have to do.
    pub fn rest(&mut self, seconds: f64) {
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            if let Some(d) = &self.display {
                while let Ok(Some(e)) = d.x.poll_for_event() {
                    if let (Event::ClientMessage(m), Some((id, shown))) = (e, &self.window)
                        && m.window == *id
                        && m.data.as_data32()[0] == d.atoms.WM_DELETE_WINDOW
                    {
                        shown.set(false);
                    }
                }
                let _ = d.x.flush();
            }
            turns::turn(until.saturating_duration_since(Instant::now()), self.display.as_ref().map(|d| d.x.stream().as_raw_fd()));
            if Instant::now() >= until {
                break;
            }
        }
    }

    /// A window with the plugin's own editor in it, not shown yet.
    pub fn open(&mut self, title: &str, effect: &dyn Effect) -> Result<Window> {
        let display = match &self.display {
            Some(d) => d.clone(),
            None => {
                let (x, n) = x11rb::connect(None).context("plugin windows need an X11 display or XWayland")?;
                let (root, white) = (x.setup().roots[n].root, x.setup().roots[n].white_pixel);
                let atoms = Atoms::new(&x)?.reply()?;
                self.display.insert(Rc::new(Display { x, root, white, atoms })).clone()
            }
        };
        let (x, atoms) = (&display.x, &display.atoms);
        let id = x.generate_id()?;
        let look = CreateWindowAux::new().background_pixel(display.white).event_mask(EventMask::STRUCTURE_NOTIFY);
        x.create_window(x11rb::COPY_FROM_PARENT as u8, id, display.root, 0, 0, 640, 400, 0, WindowClass::INPUT_OUTPUT, 0, &look)?;
        x.change_property32(PropMode::REPLACE, id, atoms.WM_PROTOCOLS, AtomEnum::ATOM, &[atoms.WM_DELETE_WINDOW])?;
        x.change_property8(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        x.change_property8(PropMode::REPLACE, id, atoms._NET_WM_NAME, atoms.UTF8_STRING, title.as_bytes())?;
        x.change_property8(PropMode::REPLACE, id, AtomEnum::WM_CLASS, AtomEnum::STRING, b"mcaster1dawcast\0Mcaster1DAWCast\0")?;
        // The plugin has a connection of its own and must find the window there.
        x.sync()?;
        let shown = Rc::new(Cell::new(false));
        let window = Window { display: display.clone(), id, shown: shown.clone(), size: Cell::default() };
        effect.open(id as usize as *mut _)?;
        window.fit(effect.size().unwrap_or((640.0, 400.0)));
        self.window = Some((id, shown));
        Ok(window)
    }
}

impl Window {
    /// Show it in front of all others.
    pub fn present(&self) {
        self.unhide();
        let d = &self.display;
        let _ = d.x.configure_window(self.id, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let ask = ClientMessageEvent::new(32, self.id, d.atoms._NET_ACTIVE_WINDOW, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
        let _ = d.x.send_event(false, d.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ask);
        let _ = d.x.flush();
    }

    pub fn hide(&self) {
        self.shown.set(false);
        let _ = self.display.x.unmap_window(self.id);
        let _ = self.display.x.flush();
    }

    pub fn unhide(&self) {
        self.shown.set(true);
        let _ = self.display.x.map_window(self.id);
        let _ = self.display.x.flush();
    }

    pub fn visible(&self) -> bool {
        self.shown.get()
    }

    /// Other apps' windows can't be told apart on Wayland, so plugin windows simply stay.
    pub fn ours_in_front() -> bool {
        true
    }

    /// Make it as large as the plugin wants it, and keep it so.
    pub fn fit(&self, (width, height): (f64, f64)) {
        let size = (width.clamp(1.0, 16_000.0) as u16, height.clamp(1.0, 16_000.0) as u16);
        if self.size.replace(size) == size {
            return;
        }
        let (w, h) = (size.0 as i32, size.1 as i32);
        let hints = WmSizeHints { min_size: Some((w, h)), max_size: Some((w, h)), ..Default::default() };
        let _ = hints.set_normal_hints(&self.display.x, self.id);
        let _ = self.display.x.configure_window(self.id, &ConfigureWindowAux::new().width(w as u32).height(h as u32));
        let _ = self.display.x.flush();
    }

    pub fn picture(&self, file: &str) -> bool {
        self.save(file).is_ok()
    }

    fn save(&self, file: &str) -> Result<()> {
        let (w, h) = self.size.get();
        let image = self.display.x.get_image(ImageFormat::Z_PIXMAP, self.id, 0, 0, w, h, !0)?.reply()?;
        super::save_png(file, w as u32, h as u32, &image.data)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.display.x.destroy_window(self.id);
        let _ = self.display.x.flush();
    }
}
