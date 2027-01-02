// SPDX-License-Identifier: GPL-3.0-or-later
//! The look of everything of ours: colors, 3D controls, and the fronts of the effects. The program and the plugins share it.

pub mod brand;
pub mod controls;
pub mod panels;
mod smith;
mod stage;

pub use egui;
pub use egui_wgpu;
