// SPDX-License-Identifier: GPL-3.0-or-later
//! ADTS, the framing of AAC in a stream without a container.

use codec::{Error, error};

/// The first two bytes of an AudioSpecificConfig: what the AAC-LC core has.
/// AAC+ and AAC+ v2 are not mentioned in ADTS; a decoder finds them in the sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adts {
    profile: u8,
    rate_index: u8,
    channels: u8,
}

impl Adts {
    pub fn new(config: &[u8]) -> Result<Self, Error> {
        let &[a, b, ..] = config else {
            return error("AAC: no configuration");
        };
        let adts = Self {
            profile: a >> 3,
            rate_index: (a & 7) << 1 | b >> 7,
            channels: b >> 3 & 15,
        };
        if adts.profile != 2 || adts.rate_index > 12 || !(1..=7).contains(&adts.channels) {
            return error("AAC: this configuration does not fit ADTS");
        }
        Ok(adts)
    }

    pub fn header(&self, size: usize) -> Result<[u8; 7], Error> {
        let size = size + 7;
        if size >= 1 << 13 {
            return error("AAC: a frame is too large");
        }
        Ok([
            0xff,
            0xf1,
            (self.profile - 1) << 6 | self.rate_index << 2 | self.channels >> 2,
            (self.channels & 3) << 6 | (size >> 11) as u8,
            (size >> 3) as u8,
            (size << 5) as u8 | 0x1f,
            0xfc,
        ])
    }
}

/// The AudioSpecificConfig inside an `esds` descriptor.
#[cfg(any(target_os = "macos", test))]
pub fn specific_config(mut data: &[u8]) -> Option<&[u8]> {
    loop {
        let (tag, rest) = data.split_first()?;
        let mut size = 0;
        let mut at = 0;
        loop {
            let byte = *rest.get(at)?;
            at += 1;
            size = size << 7 | usize::from(byte & 0x7f);
            if byte & 0x80 == 0 {
                break;
            }
            if at == 4 {
                return None;
            }
        }
        let body = rest.get(at..)?;
        data = match tag {
            // The outer descriptors, after their own fields.
            3 => body.get(3..)?,
            4 => body.get(13..)?,
            5 => return body.get(..size),
            _ => return None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both from the encoder of macOS: AAC-LC and AAC+ v2 at 44100 Hz stereo.
    #[test]
    fn configuration_and_header() {
        let hex = |s: &str| -> Vec<u8> {
            let digit = |b: &u8| (*b as char).to_digit(16).unwrap_or(0) as u8;
            s.as_bytes()
                .chunks(2)
                .map(|p| digit(&p[0]) << 4 | digit(&p[1]))
                .collect()
        };
        let lc =
            hex("0380808022000000048080801440140018000001f4000001f40005808080021210068080800102");
        let v2 = hex(
            "0380808027000000048080801940140018000000bb800000bb800580808007138856e5a54880068080800102",
        );
        assert_eq!(specific_config(&lc), Some(&[0x12, 0x10][..]));
        let v2 = specific_config(&v2).unwrap_or_default();
        assert_eq!(v2, [0x13, 0x88, 0x56, 0xe5, 0xa5, 0x48, 0x80]);
        // The core has half the rate and one channel.
        let core = Adts {
            profile: 2,
            rate_index: 7,
            channels: 1,
        };
        assert_eq!(Adts::new(v2), Ok(core));
        assert_eq!(
            core.header(100),
            Ok([0xff, 0xf1, 0x5c, 0x40, 0x0d, 0x7f, 0xfc])
        );
        assert!(core.header(8185).is_err());
    }
}
