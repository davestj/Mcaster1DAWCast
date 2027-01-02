// SPDX-License-Identifier: GPL-3.0-or-later
//! The icon in the menu bar, beside the clock or in the panel: shows whether it plays or records. Like in Mcaster1DSPEncoder2.

use std::sync::Arc;

use eframe::egui::{Context, ViewportCommand, ViewportId};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Playing,
    Recording,
}

impl State {
    #[cfg(test)]
    const ALL: [Self; 3] = [Self::Ready, Self::Playing, Self::Recording];

    pub fn of(playing: bool, recording: bool) -> Self {
        match (recording, playing) {
            (true, _) => Self::Recording,
            (_, true) => Self::Playing,
            _ => Self::Ready,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Playing => "Playing",
            Self::Recording => "Recording",
        }
    }

    /// macOS gets a black shape, which it colors to fit the menu bar.
    fn picture(self) -> Result<Icon, String> {
        let file: &[u8] = match (self, cfg!(target_os = "macos")) {
            (Self::Ready, true) => include_bytes!("../../../assets/icon/menubar-ready.png"),
            (Self::Playing, true) => include_bytes!("../../../assets/icon/menubar-playing.png"),
            (Self::Recording, true) => include_bytes!("../../../assets/icon/menubar-recording.png"),
            (Self::Ready, false) => include_bytes!("../../../assets/icon/tray-ready.png"),
            (Self::Playing, false) => include_bytes!("../../../assets/icon/tray-playing.png"),
            (Self::Recording, false) => include_bytes!("../../../assets/icon/tray-recording.png"),
        };
        let p = eframe::icon_data::from_png_bytes(file).map_err(|e| e.to_string())?;
        Icon::from_rgba(p.rgba, p.width, p.height).map_err(|e| e.to_string())
    }
}

/// Has to live on the thread of the window.
pub struct Tray {
    icon: TrayIcon,
    line: MenuItem,
    shown: State,
}

fn bring_back(ctx: &Context) {
    for command in [ViewportCommand::Visible(true), ViewportCommand::Minimized(false), ViewportCommand::Focus] {
        ctx.send_viewport_cmd_to(ViewportId::ROOT, command);
    }
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// On macOS as a template, which the system colors.
fn show_picture(icon: &TrayIcon, p: Icon) {
    #[cfg(target_os = "macos")]
    let _ = icon.set_icon_templated(Some(p));
    #[cfg(not(target_os = "macos"))]
    let _ = icon.set_icon(Some(p));
}

impl Tray {
    pub fn new(ctx: &Context) -> Result<Self, String> {
        let line = MenuItem::new(State::Ready.name(), false, None);
        let show = MenuItem::new("Show Mcaster1DAWCast", true, None);
        let quit = MenuItem::new("Quit Mcaster1DAWCast", true, None);
        let menu = Menu::with_items(&[&line, &PredefinedMenuItem::separator(), &show, &quit]).map_err(|e| e.to_string())?;
        let (show, quit, ctx) = (show.id().clone(), quit.id().clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if event.id == show || event.id == quit {
                // Also before quitting: the window may have to ask about unsaved work.
                bring_back(&ctx);
            }
            if event.id == quit {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            }
        })));
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Mcaster1DAWCast")
            .with_icon(State::Ready.picture()?)
            .build()
            .map_err(|e| e.to_string())?;
        show_picture(&icon, State::Ready.picture()?);
        Ok(Self { icon, line, shown: State::Ready })
    }

    /// Cheap when nothing changed.
    pub fn tell(&mut self, state: State) {
        if self.shown == state {
            return;
        }
        self.shown = state;
        self.line.set_text(state.name());
        // Only hints, so it does not matter if the system has no place for them.
        let _ = self.icon.set_tooltip(Some(format!("Mcaster1DAWCast: {}", state.name())));
        if let Ok(p) = state.picture() {
            show_picture(&self.icon, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_a_picture() {
        for s in State::ALL {
            assert!(s.picture().is_ok(), "{s:?}");
        }
    }

    #[test]
    fn recording_wins_over_playing() {
        assert_eq!(State::of(true, true), State::Recording);
        assert_eq!(State::of(true, false), State::Playing);
        assert_eq!(State::of(false, false), State::Ready);
    }

    /// Small icons are easy to lose: each state must look different and have enough in it.
    #[test]
    fn states_look_different() {
        let all = [
            include_bytes!("../../../assets/icon/menubar-ready.png").as_slice(), include_bytes!("../../../assets/icon/menubar-playing.png"), include_bytes!("../../../assets/icon/menubar-recording.png"),
            include_bytes!("../../../assets/icon/tray-ready.png"), include_bytes!("../../../assets/icon/tray-playing.png"), include_bytes!("../../../assets/icon/tray-recording.png"),
        ].map(|f| eframe::icon_data::from_png_bytes(f).unwrap().rgba);
        for (i, a) in all.iter().enumerate() {
            assert!(a.chunks(4).filter(|p| p[3] > 128).count() * 8 > a.len() / 4, "picture {i} is nearly empty");
            assert!(all[..i].iter().all(|b| b != a), "picture {i} is there twice");
        }
    }
}
