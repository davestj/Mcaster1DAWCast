//! The window around a plugin's own editor, and the turning of its events.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{Screen, Window};

#[cfg(target_os = "linux")]
pub mod turns;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
pub use x11::{Screen, Window};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{Screen, Window, density};

/// Pixels as X11 and Windows give them: blue, green, red and one to spare.
#[cfg(not(target_os = "macos"))]
fn save_png(file: &str, width: u32, height: u32, pixels: &[u8]) -> anyhow::Result<()> {
    let rgb: Vec<u8> = pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let mut png = png::Encoder::new(std::fs::File::create(file)?, width, height);
    png.set_color(png::ColorType::Rgb);
    png.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
