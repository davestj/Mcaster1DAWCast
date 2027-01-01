// SPDX-License-Identifier: GPL-3.0-or-later
//! The Ogg container (RFC 3533), for one stream at a time. Streams that follow
//! each other, as after a song change, are supported.

const CONTINUED: u8 = 1;
const FIRST: u8 = 2;
const LAST: u8 = 4;
const HEADER: usize = 27;
/// Pages this large are sent even if they hold little time.
const FULL: usize = 8192;

const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            value = (value << 1) ^ (if value >> 31 == 1 { 0x04c1_1db7 } else { 0 });
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
};

fn crc(parts: &[&[u8]]) -> u32 {
    parts
        .iter()
        .flat_map(|part| part.iter())
        .fold(0, |crc, byte| {
            (crc << 8) ^ TABLE[((crc >> 24) as u8 ^ byte) as usize]
        })
}

pub struct Writer {
    serial: u32,
    sequence: u32,
    /// Samples since the start.
    granule: u64,
    /// Samples on the page that is being filled.
    waiting: u64,
    /// A page is sent when it holds this many samples.
    per_page: u64,
    sizes: Vec<u8>,
    body: Vec<u8>,
    /// The page starts in the middle of a packet.
    continued: bool,
    /// A packet ends on this page.
    ends: bool,
}

impl Writer {
    pub fn new(serial: u32, per_page: u32) -> Self {
        Self {
            serial,
            sequence: 0,
            granule: 0,
            waiting: 0,
            per_page: per_page.into(),
            sizes: Vec::new(),
            body: Vec::new(),
            continued: false,
            ends: false,
        }
    }

    /// The first header gets a page of its own, and sound starts on a new one.
    pub fn headers(&mut self, headers: &[Vec<u8>], out: &mut Vec<u8>) {
        for (i, header) in headers.iter().enumerate() {
            self.add(header, out);
            if i == 0 {
                self.flush(0, out);
            }
        }
        if !self.sizes.is_empty() {
            self.flush(0, out);
        }
    }

    pub fn packet(&mut self, data: &[u8], samples: u32, out: &mut Vec<u8>) {
        // Sent now and not after the packet before, so `finish` has a page to mark.
        if self.ends && (self.waiting >= self.per_page || self.body.len() >= FULL) {
            self.flush(0, out);
        }
        self.add(data, out);
        self.granule += u64::from(samples);
        self.waiting += u64::from(samples);
    }

    pub fn finish(&mut self, out: &mut Vec<u8>) {
        self.flush(LAST, out);
    }

    fn add(&mut self, data: &[u8], out: &mut Vec<u8>) {
        // A size below 255 ends the packet, so an exact multiple needs a 0.
        for piece in 0..=data.len() / 255 {
            if self.sizes.len() == 255 {
                self.flush(0, out);
                self.continued = piece > 0;
            }
            let from = piece * 255;
            let to = data.len().min(from + 255);
            self.sizes.push((to - from) as u8);
            self.body.extend(&data[from..to]);
        }
        self.ends = true;
    }

    fn flush(&mut self, flag: u8, out: &mut Vec<u8>) {
        let mut flags = flag;
        if self.continued {
            flags |= CONTINUED;
        }
        if self.sequence == 0 {
            flags |= FIRST;
        }
        // -1 when no packet ends here.
        let granule = if self.ends || flag == LAST {
            self.granule
        } else {
            u64::MAX
        };
        let mut head = Vec::with_capacity(HEADER + self.sizes.len());
        head.extend(b"OggS\0");
        head.push(flags);
        head.extend(granule.to_le_bytes());
        head.extend(self.serial.to_le_bytes());
        head.extend(self.sequence.to_le_bytes());
        head.extend([0; 4]);
        head.push(self.sizes.len() as u8);
        head.extend(&self.sizes);
        let crc = crc(&[&head, &self.body]);
        head[22..26].copy_from_slice(&crc.to_le_bytes());
        out.extend(head);
        out.append(&mut self.body);
        self.sizes.clear();
        self.sequence += 1;
        self.waiting = 0;
        self.continued = false;
        self.ends = false;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub data: Vec<u8>,
    /// The first packet of a stream: a new decoder is needed.
    pub first: bool,
    /// The number of the page. Its other fields are the same for the whole page.
    pub page: u64,
    /// Samples up to the end of the page.
    pub granule: Option<u64>,
    /// The page is the last of its stream.
    pub last: bool,
}

#[derive(Default)]
pub struct Reader {
    data: Vec<u8>,
    partial: Vec<u8>,
    /// `partial` is good: nothing is missing before it.
    whole: bool,
    serial: Option<u32>,
    sequence: u32,
    pages: u64,
}

impl Reader {
    /// Takes pieces of any size. Damaged pages are left out.
    pub fn push(&mut self, data: &[u8], mut packet: impl FnMut(Packet)) {
        self.data.extend(data);
        let mut at = 0;
        loop {
            let rest = &self.data[at..];
            let Some(start) = rest.windows(4).position(|w| w == b"OggS") else {
                at = self.data.len().saturating_sub(3).max(at);
                break;
            };
            at += start;
            let page = &self.data[at..];
            if page.len() < HEADER || page.len() < HEADER + page[26] as usize {
                break;
            }
            let head = HEADER + page[26] as usize;
            let size = head
                + page[HEADER..head]
                    .iter()
                    .map(|s| *s as usize)
                    .sum::<usize>();
            if page.len() < size {
                break;
            }
            let page = &page[..size];
            let word =
                |i: usize| u32::from_le_bytes([page[i], page[i + 1], page[i + 2], page[i + 3]]);
            if page[4] != 0 || crc(&[&page[..22], &[0; 4], &page[26..]]) != word(22) {
                at += 4;
                continue;
            }
            let flags = page[5];
            let first = flags & FIRST != 0;
            if first {
                self.serial = Some(word(14));
                self.partial.clear();
                self.whole = true;
            } else if self.serial != Some(word(14)) {
                // Another stream beside ours, or we came in the middle.
                if self.serial.is_some() {
                    at += size;
                    continue;
                }
                self.serial = Some(word(14));
                self.whole = false;
            } else if word(18) != self.sequence.wrapping_add(1) {
                self.partial.clear();
                self.whole = false;
            }
            self.sequence = word(18);
            self.pages += 1;
            if flags & CONTINUED == 0 {
                self.partial.clear();
                self.whole = true;
            }
            let granule = u64::from(word(6)) | u64::from(word(10)) << 32;
            let mut body = head;
            for size in &page[HEADER..head] {
                self.partial.extend(&page[body..body + *size as usize]);
                body += *size as usize;
                if *size < 255 {
                    let data = std::mem::take(&mut self.partial);
                    if self.whole {
                        packet(Packet {
                            data,
                            first,
                            page: self.pages,
                            granule: (granule != u64::MAX).then_some(granule),
                            last: flags & LAST != 0,
                        });
                    }
                    self.whole = true;
                }
            }
            at += size;
        }
        self.data.drain(..at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(data: &[u8], piece: usize) -> Vec<Packet> {
        let mut reader = Reader::default();
        let mut found = Vec::new();
        for piece in data.chunks(piece) {
            reader.push(piece, |p| found.push(p));
        }
        found
    }

    /// Sizes around the limits of a segment and of a page.
    fn packets() -> Vec<Vec<u8>> {
        [1, 0, 254, 255, 256, 510, 65_024, 65_025, 65_026, 200_000, 7]
            .iter()
            .enumerate()
            .map(|(i, size)| (0..*size).map(|n| (n * 7 + i) as u8).collect())
            .collect()
    }

    fn stream(serial: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut writer = Writer::new(serial, 1000);
        writer.headers(&[b"one".to_vec(), b"two".to_vec()], &mut out);
        for packet in packets() {
            writer.packet(&packet, 960, &mut out);
        }
        writer.finish(&mut out);
        out
    }

    #[test]
    fn packets_survive_in_any_pieces() {
        let data = stream(5);
        for piece in [1, 100, data.len()] {
            let found = read(&data, piece);
            let bodies: Vec<_> = found.iter().skip(2).map(|p| p.data.clone()).collect();
            assert_eq!(bodies, packets());
            assert!(found[0].first && !found[1].first);
            let last = found.last().map(|p| (p.last, p.granule));
            assert_eq!(last, Some((true, Some(960 * 11))));
        }
    }

    #[test]
    fn damage_costs_only_what_it_hits() {
        let mut data = stream(5);
        let middle = data.len() / 2;
        data[middle] ^= 1;
        let found = read(&data, 4096);
        assert!(found.len() < 13);
        assert!(found.iter().skip(2).all(|p| packets().contains(&p.data)));
        assert_eq!(found.last().map(|p| p.data.len()), Some(7));
    }

    #[test]
    fn a_second_stream_can_follow() {
        let data = [stream(5), stream(6)].concat();
        let found = read(&data, 1000);
        assert_eq!(found.iter().filter(|p| p.first).count(), 2);
        assert_eq!(found.len(), 26);
    }
}
