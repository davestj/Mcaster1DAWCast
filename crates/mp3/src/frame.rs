// SPDX-License-Identifier: GPL-3.0-or-later

/// What the 4 bytes at the start of a frame say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// In bytes, with the header.
    pub size: usize,
    pub samples: u32,
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate_kbps: u32,
}

impl Header {
    /// Layer III only, and not the rare "free" bitrate.
    pub fn parse(b: &[u8]) -> Option<Self> {
        let &[a, b, c, d, ..] = b else { return None };
        if a != 0xff || b & 0xe0 != 0xe0 || b >> 1 & 3 != 1 {
            return None;
        }
        // 0: MPEG 1, 1: MPEG 2, 2: MPEG 2.5
        let version = match b >> 3 & 3 {
            3 => 0,
            2 => 1,
            0 => 2,
            _ => return None,
        };
        const FIRST: [u32; 14] = [
            32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ];
        const SECOND: [u32; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        let list = if version == 0 { FIRST } else { SECOND };
        let bitrate_kbps = *list.get(usize::from(c >> 4).checked_sub(1)?)?;
        let sample_rate = *[44_100, 48_000, 32_000].get(usize::from(c >> 2 & 3))? >> version;
        let samples = if version == 0 { 1152 } else { 576 };
        let padding = u32::from(c >> 1 & 1);
        Some(Self {
            size: (samples / 8 * bitrate_kbps * 1000 / sample_rate + padding) as usize,
            samples,
            sample_rate,
            channels: if d >> 6 == 3 { 1 } else { 2 },
            bitrate_kbps,
        })
    }
}

/// Cuts a stream into whole frames, and skips tags and damage between them.
#[derive(Default)]
pub struct Splitter(Vec<u8>);

impl Splitter {
    pub fn push(&mut self, data: &[u8], mut frame: impl FnMut(Header, &[u8])) {
        self.0.extend(data);
        let mut at = 0;
        while self.0.len() - at >= 4 {
            let rest = &self.0[at..];
            let Some(header) = Header::parse(rest) else {
                at += 1;
                continue;
            };
            if rest.len() < header.size {
                break;
            }
            // Sound can look like a header. Where the next one can be seen, it must fit.
            let next = &rest[header.size..];
            if next.len() >= 4 && Header::parse(next).is_none() && !next.starts_with(b"TAG") {
                at += 1;
                continue;
            }
            frame(header, &rest[..header.size]);
            at += header.size;
        }
        self.0.drain(..at);
    }
}
