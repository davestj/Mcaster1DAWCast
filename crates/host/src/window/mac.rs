//! Plugin windows on macOS.

use anyhow::{Context, Result};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize, NSString};

use crate::Effect;

pub struct Screen {
    app: Retained<NSApplication>,
    mtm: MainThreadMarker,
}

pub struct Window(Retained<NSWindow>);

impl Screen {
    pub fn new() -> Result<Self> {
        let mtm = MainThreadMarker::new().context("not on the main thread")?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        Ok(Self { app, mtm })
    }

    /// Give the plugin and its window this many seconds for what they have to do.
    pub fn rest(&mut self, seconds: f64) {
        let until = NSDate::dateWithTimeIntervalSinceNow(seconds);
        let mode = unsafe { NSDefaultRunLoopMode };
        while let Some(e) = self.app.nextEventMatchingMask_untilDate_inMode_dequeue(NSEventMask::Any, Some(&until), mode, true) {
            self.app.sendEvent(&e);
            if until.timeIntervalSinceNow() <= 0.0 {
                break;
            }
        }
    }

    /// A window with the plugin's own editor in it, not shown yet.
    pub fn open(&mut self, title: &str, effect: &dyn Effect) -> Result<Window> {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(self.mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(640.0, 400.0)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(title));
        // An ordinary window: a click on Mcaster1DAWCast brings that to the front, a click on the plugin's name this one.
        let content = window.contentView().context("window has no content")?;
        effect.open(Retained::as_ptr(&content).cast_mut().cast())?;
        if let Some((w, h)) = effect.size() {
            window.setContentSize(NSSize::new(w, h));
        }
        window.center();
        Ok(Window(window))
    }
}

impl Window {
    /// Show it in front of all others.
    pub fn present(&self) {
        #[allow(deprecated)]
        NSApplication::sharedApplication(self.0.mtm()).activateIgnoringOtherApps(true);
        self.0.makeKeyAndOrderFront(None);
        self.0.orderFrontRegardless();
    }

    pub fn hide(&self) {
        self.0.orderOut(None);
    }

    pub fn unhide(&self) {
        self.0.orderFront(None);
    }

    pub fn visible(&self) -> bool {
        self.0.isVisible()
    }

    /// Whether the app in front is Mcaster1DAWCast or one of its plugins.
    pub fn ours_in_front() -> bool {
        let Some(front) = NSWorkspace::sharedWorkspace().frontmostApplication() else { return true };
        let path = |a: &NSRunningApplication| a.executableURL().and_then(|u| u.path()).map(|p| p.to_string());
        front.processIdentifier() == unsafe { libc::getppid() } || path(&front) == path(&NSRunningApplication::currentApplication())
    }

    /// Make it as large as the plugin wants it. Grows downwards, as windows are expected to.
    pub fn fit(&self, (width, height): (f64, f64)) {
        let size = NSSize::new(width, height);
        if self.0.contentView().is_none_or(|v| v.frame().size == size) {
            return;
        }
        let frame = self.0.frame();
        let mut new = self.0.frameRectForContentRect(NSRect::new(frame.origin, size));
        new.origin.y = frame.origin.y + frame.size.height - new.size.height;
        self.0.setFrame_display(new, true);
    }

    pub fn picture(&self, file: &str) -> bool {
        self.0.orderFrontRegardless();
        let program = std::process::Command::new("screencapture")
            .args(["-x", "-o", &format!("-l{}", self.0.windowNumber()), file])
            .status();
        program.is_ok_and(|s| s.success())
    }
}
