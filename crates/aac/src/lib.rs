// SPDX-License-Identifier: GPL-3.0-or-later
//! AAC-LC, AAC+ (HE-AAC) and AAC+ v2 (HE-AAC v2) driver.
//!
//! On macOS the core is the encoder of the system. On Windows and Linux it is
//! fdk-aac, in a file of its own next to the program.

mod adts;
#[cfg(target_os = "macos")]
mod apple;
/// Also built on macOS, so that it can be tested there.
pub mod fdk;

pub use adts::Adts;
#[cfg(target_os = "macos")]
pub use apple::{Decoder, Encoder};
#[cfg(not(target_os = "macos"))]
pub use fdk::{Decoder, Encoder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Lc,
    /// AAC+
    He,
    /// AAC+ v2
    HeV2,
}
