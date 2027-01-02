//! Sound device discovery, recording and playback for whatever hardware the system reports.

#[allow(unsafe_code, clippy::undocumented_unsafe_blocks)]
pub mod asio;
mod hear;
mod keys;
mod latency;
mod playback;
mod rate;
mod record;
mod wav;

pub use hear::{Heard, Hearing, hurry};
pub use latency::{RoundTrip, calibrate, round_trip};
pub use keys::{Keyboards, REST, Struck};
pub use playback::{Feed, OutputSettings, Playback};
pub use record::{Event, Input, InputFormat, InputSettings, Part, Take, Tap, record};
pub use wav::TakeWriter;

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub host: String,
    /// Stable identifier, safe to store in settings.
    pub id: String,
    pub name: String,
    pub manufacturer: Option<String>,
    pub interface: String,
    pub input: Option<Capability>,
    pub output: Option<Capability>,
}

#[derive(Debug, Clone)]
pub struct Capability {
    pub channels: u16,
    pub rates: Vec<u32>,
    pub default_rate: u32,
    pub buffer: Option<(u32, u32)>,
}

const RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

/// How many channels to open a device with: all it has. The converting devices of Linux, "default"
/// among them, take any number up to 64 or more; those get the number they are normally used with.
pub(crate) fn channels_of(counts: impl Iterator<Item = u16>, normal: u16) -> u16 {
    let counts: std::collections::BTreeSet<u16> = counts.collect();
    if counts.len() >= 32 && counts.contains(&normal) { normal } else { counts.last().copied().unwrap_or(0) }
}

#[test]
fn converting_devices_are_not_opened_with_every_channel() {
    assert_eq!(channels_of(1..=64, 2), 2);
    assert_eq!(channels_of([2, 18].into_iter(), 2), 18);
    assert_eq!(channels_of([2, 2].into_iter(), 2), 2);
    assert_eq!(channels_of([].into_iter(), 2), 0);
}

/// The number of channels a device is normally used with. A converting device of Linux doesn't
/// know how many the hardware behind it has, so that is asked instead.
pub(crate) fn normal_channels(device: &cpal::Device, input: bool) -> u16 {
    let default = |d: &cpal::Device| if input { d.default_input_config() } else { d.default_output_config() }.map(|c| c.channels());
    let normal = default(device).unwrap_or(2);
    let Some(hardware) = device.id().ok().and_then(|id| Some(format!("hw:{}", id.id().strip_prefix("plughw:")?))) else { return normal };
    let all = cpal::default_host().devices().ok().and_then(|mut all| all.find(|d| d.id().is_ok_and(|id| id.id() == hardware)));
    let counts = |d: cpal::Device| -> Option<u16> {
        if input { d.supported_input_configs().ok()?.map(|c| c.channels()).max() } else { d.supported_output_configs().ok()?.map(|c| c.channels()).max() }
    };
    all.and_then(counts).unwrap_or(normal)
}

/// Linux lists every device many times over, once for each way to reach it. Worth offering are the
/// system's choice, sound servers, and each piece of hardware by the way that converts formats.
fn worth_listing(host: cpal::HostId, id: &str) -> bool {
    let numbered = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
    !format!("{host:?}").eq_ignore_ascii_case("alsa")
        || matches!(id, "default" | "pipewire" | "pulse" | "jack")
        || id.strip_prefix("plughw:CARD=").is_some_and(|rest| !numbered(rest))
}

fn capability(
    ranges: Vec<cpal::SupportedStreamConfigRange>,
    default: Option<cpal::SupportedStreamConfig>,
    normal: u16,
) -> Option<Capability> {
    let channels = channels_of(ranges.iter().map(|r| r.channels()), normal);
    if channels == 0 {
        return None;
    }
    let rates = RATES
        .into_iter()
        .filter(|hz| ranges.iter().any(|r| (r.min_sample_rate()..=r.max_sample_rate()).contains(hz)))
        .collect();
    let buffer = ranges.iter().find_map(|r| match r.buffer_size() {
        cpal::SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        _ => None,
    });
    Some(Capability { channels, rates, default_rate: default.map_or(0, |d| d.sample_rate()), buffer })
}

/// Check that the system's sound service answers. If it has locked up, any audio call blocks
/// forever, so the first contact is made on a thread that can be abandoned.
pub(crate) fn check_responding() -> Result<()> {
    let (tx, rx) = channel();
    std::thread::spawn(move || tx.send(cpal::default_host().devices().map(|d| d.count())));
    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(r) => r.map(|_| ()).context("listing sound devices"),
        Err(_) => anyhow::bail!("the system's sound service is not responding"),
    }
}

/// Every audio device from every driver system compiled in. Devices that fail to answer are
/// skipped so that one broken driver cannot hide the rest.
pub fn devices() -> Result<Vec<DeviceInfo>> {
    check_responding()?;
    let mut found = Vec::new();
    for host_id in cpal::available_hosts() {
        let Ok(host) = cpal::host_from_id(host_id) else { continue };
        let Ok(list) = host.devices() else { continue };
        for d in list {
            let (Ok(desc), Ok(id)) = (d.description(), d.id()) else { continue };
            if !worth_listing(host_id, id.id()) {
                continue;
            }
            let input = d.supported_input_configs().map(|c| c.collect()).unwrap_or_default();
            let output = d.supported_output_configs().map(|c| c.collect()).unwrap_or_default();
            found.push(DeviceInfo {
                host: format!("{host_id:?}"),
                id: id.to_string(),
                name: if id.id() == "default" { "Default device".into() } else { desc.name().to_owned() },
                manufacturer: desc.manufacturer().map(str::to_owned),
                interface: format!("{:?}", desc.interface_type()),
                input: capability(input, d.default_input_config().ok(), normal_channels(&d, true)),
                output: capability(output, d.default_output_config().ok(), normal_channels(&d, false)),
            });
        }
    }
    // What a driver has is only known once it was open. Until then, two of each are offered.
    for d in asio::drivers() {
        let (ins, outs, rate) = asio::known(&d.id).unwrap_or((2, 2, 0));
        let can = |channels: u16| (channels > 0).then(|| Capability { channels, rates: Vec::new(), default_rate: rate, buffer: None });
        found.push(DeviceInfo { host: "ASIO".into(), name: format!("{} (ASIO)", d.name), id: d.id, manufacturer: None, interface: "ASIO".into(), input: can(ins), output: can(outs) });
    }
    Ok(found)
}

/// Watches for devices coming and going. Sends the full list at first and after every change,
/// until the receiver is dropped.
pub fn watch_devices() -> Receiver<Result<Devices>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            // Only names and defaults: cheap, and asks nothing of the hardware.
            let now = check_responding().map(|_| {
                let host = cpal::default_host();
                let id = |d: Option<cpal::Device>| d.and_then(|d| d.id().ok()).map(|i| i.to_string());
                let mut all: Vec<_> = host.devices().map(|l| l.map(|d| id(Some(d))).collect()).unwrap_or_default();
                all.extend(asio::drivers().into_iter().map(|d| Some(format!("{} {:?}", d.id, asio::known(&d.id)))));
                (all, id(host.default_input_device()), id(host.default_output_device()))
            });
            let failed = now.is_err();
            let sent = match now {
                Err(e) => {
                    last = None;
                    tx.send(Err(e))
                }
                Ok(now) if last.as_ref() != Some(&now) => {
                    let found = devices().map(|all| Devices { all, default_input: now.1.clone(), default_output: now.2.clone() });
                    last = Some(now);
                    tx.send(found)
                }
                // An empty message can't be sent, so a dropped receiver is noticed at the next change.
                Ok(_) => Ok(()),
            };
            if sent.is_err() {
                return;
            }
            std::thread::sleep(Duration::from_secs(if failed { 30 } else { 2 }));
        }
    });
    rx
}

#[derive(Debug, Clone, Default)]
pub struct Devices {
    pub all: Vec<DeviceInfo>,
    pub default_input: Option<String>,
    pub default_output: Option<String>,
}

/// Nanoseconds on a clock that recording and playback share.
pub fn clock_nanos() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

/// Find a device by exact id, or by a case-insensitive part of its name; `None` is the default.
fn find(query: Option<&str>, need_input: bool) -> Result<cpal::Device> {
    let host = cpal::default_host();
    let Some(query) = query else {
        let d = if need_input { host.default_input_device() } else { host.default_output_device() };
        return d.with_context(|| format!("there is no sound {}", if need_input { "input" } else { "output" }));
    };
    let q = query.to_lowercase();
    let fits: Vec<_> = host.devices()?.filter(|d| if need_input { d.supports_input() } else { d.supports_output() }).collect();
    let exact = fits.iter().position(|d| d.id().is_ok_and(|id| id.to_string() == query));
    let named = || fits.iter().position(|d| d.description().is_ok_and(|n| n.name().to_lowercase().contains(&q)));
    let at = exact.or_else(named).with_context(|| format!("the sound device \"{query}\" isn't connected"))?;
    Ok(fits.into_iter().nth(at).unwrap())
}
