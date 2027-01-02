//! Plugin windows on Windows.

use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Ole::OleInitialize;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::Effect;

const CLASS: *const u16 = w!("Mcaster1DAWCastPlugin");
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;

pub struct Screen;

pub struct Window(HWND);

/// How much larger than usual this screen wants things.
pub fn density() -> f32 {
    unsafe { GetDpiForSystem() as f32 / 96.0 }
}

unsafe extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_CLOSE {
            ShowWindow(window, SW_HIDE); // the host notices, and lets the plugin close first
            return 0;
        }
        DefWindowProcW(window, message, w, l)
    }
}

impl Screen {
    pub fn new() -> Result<Self> {
        unsafe {
            // One density for all screens; Windows adapts the picture on the others.
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
            OleInitialize(null()); // plugins expect this for dragging and file windows
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(answer),
                hInstance: GetModuleHandleW(null()),
                hIcon: LoadIconW(GetModuleHandleW(null()), 1 as *const u16),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: GetStockObject(WHITE_BRUSH),
                lpszClassName: CLASS,
                ..std::mem::zeroed()
            };
            ensure!(RegisterClassExW(&class) != 0, "no window class: {}", std::io::Error::last_os_error());
        }
        Ok(Self)
    }

    /// Give the plugin and its window this many seconds for what they have to do.
    pub fn rest(&mut self, seconds: f64) {
        pass_on(Duration::from_secs_f64(seconds));
    }

    /// A window with the plugin's own editor in it, not shown yet.
    pub fn open(&mut self, title: &str, effect: &dyn Effect) -> Result<Window> {
        let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let (at, unset) = (CW_USEDEFAULT, null_mut());
        let window = unsafe { CreateWindowExW(0, CLASS, title.as_ptr(), STYLE, at, at, 640, 400, unset, unset, GetModuleHandleW(null()), null()) };
        ensure!(!window.is_null(), "no window: {}", std::io::Error::last_os_error());
        let window = Window(window);
        effect.open(window.0.cast())?;
        window.fit(effect.size().unwrap_or((640.0, 400.0)));
        Ok(window)
    }
}

impl Window {
    /// Show it in front of all others.
    pub fn present(&self) {
        unsafe {
            ShowWindow(self.0, SW_SHOWNORMAL);
            // Windows may refuse to let a process in the background come forward, but not to lift its window for a moment.
            for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
                SetWindowPos(self.0, place, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            }
            SetForegroundWindow(self.0);
        }
    }

    pub fn hide(&self) {
        unsafe { ShowWindow(self.0, SW_HIDE) };
    }

    pub fn unhide(&self) {
        // Right behind the window that came to the front.
        unsafe { SetWindowPos(self.0, GetForegroundWindow(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) };
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.0) != 0 }
    }

    /// Whether the app in front is Mcaster1DAWCast or one of its plugins, which are all the same program.
    pub fn ours_in_front() -> bool {
        unsafe {
            let mut id = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut id);
            let front = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
            if front.is_null() {
                return true;
            }
            let same = program(front) == program(GetCurrentProcess());
            CloseHandle(front);
            same
        }
    }

    fn inner_size(&self) -> (i32, i32) {
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(self.0, &mut r);
            (r.right, r.bottom)
        }
    }

    /// Make it as large as the plugin wants it.
    pub fn fit(&self, (width, height): (f64, f64)) {
        let size = (width.clamp(1.0, 16_000.0) as i32, height.clamp(1.0, 16_000.0) as i32);
        if self.inner_size() == size {
            return;
        }
        unsafe {
            let mut r = RECT { left: 0, top: 0, right: size.0, bottom: size.1 };
            AdjustWindowRectEx(&mut r, STYLE, 0, 0);
            SetWindowPos(self.0, null_mut(), 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// A hidden window has nothing to photograph, so it is shown for as long as that takes.
    pub fn picture(&self, file: &str) -> bool {
        let hidden = !self.visible();
        if hidden {
            self.unhide();
            pass_on(Duration::from_millis(500)); // time to draw itself
        }
        let done = self.save(file).is_ok();
        if hidden {
            self.hide();
        }
        done
    }

    fn save(&self, file: &str) -> Result<()> {
        const INSIDE_ONLY: u32 = 1;
        const WITH_GRAPHICS_CARD: u32 = 2;
        let (w, h) = self.inner_size();
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let screen = GetDC(self.0);
            let (page, sheet) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, w, h));
            let before = SelectObject(page, sheet);
            let drawn = PrintWindow(self.0, page, INSIDE_ONLY | WITH_GRAPHICS_CARD);
            SelectObject(page, before);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // from the top down
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let lines = GetDIBits(page, sheet, 0, h as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
            DeleteObject(sheet);
            DeleteDC(page);
            ReleaseDC(self.0, screen);
            ensure!(drawn != 0 && lines == h, "no picture");
        }
        super::save_png(file, w as u32, h as u32, &pixels)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

/// Wait for messages for this long, and hand them to the windows they are for.
fn pass_on(time: Duration) {
    let until = Instant::now() + time;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        unsafe {
            MsgWaitForMultipleObjectsEx(0, null(), left.as_micros().div_ceil(1000) as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut m: MSG = std::mem::zeroed();
            while Instant::now() < until && PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}

fn program(process: HANDLE) -> Option<Vec<u16>> {
    let (mut name, mut length) = (vec![0; 1024], 1024);
    let known = unsafe { QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut length) };
    name.truncate(length as usize);
    (known != 0).then_some(name)
}
