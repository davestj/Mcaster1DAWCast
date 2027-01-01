// SPDX-License-Identifier: GPL-3.0-or-later

#[derive(Default)]
pub struct Writer {
    pub bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Writer {
    /// Up to 32 bits.
    pub fn put(&mut self, value: u32, bits: u32) {
        if bits == 0 {
            return;
        }
        let value = u64::from(value) & ((1 << bits) - 1);
        self.held = self.held << bits | value;
        self.count += bits;
        while self.count >= 8 {
            self.count -= 8;
            self.bytes.push((self.held >> self.count) as u8);
        }
    }

    pub fn signed(&mut self, value: i32, bits: u32) {
        self.put(value as u32, bits);
    }

    /// Zeros, and then a one.
    pub fn unary(&mut self, mut zeros: u32) {
        while zeros >= 32 {
            self.put(0, 32);
            zeros -= 32;
        }
        self.put(1, zeros + 1);
    }

    pub fn align(&mut self) {
        self.put(0, (8 - self.count) % 8);
    }
}

pub struct Reader<'a> {
    bytes: &'a [u8],
    /// In bits.
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// Up to 32 bits. `None` at the end of the data.
    pub fn get(&mut self, bits: u32) -> Option<u32> {
        if bits == 0 {
            return Some(0);
        }
        let first = self.at / 8;
        let end = self.at + bits as usize;
        let mut value = 0u64;
        for byte in self.bytes.get(first..end.div_ceil(8))? {
            value = value << 8 | u64::from(*byte);
        }
        value >>= end.div_ceil(8) * 8 - end;
        self.at = end;
        Some((value & ((1 << bits) - 1)) as u32)
    }

    pub fn signed(&mut self, bits: u32) -> Option<i32> {
        if bits == 0 {
            return Some(0);
        }
        let shift = 32 - bits;
        Some((self.get(bits)? << shift) as i32 >> shift)
    }

    pub fn unary(&mut self) -> Option<u32> {
        let start = self.at;
        loop {
            let byte = *self.bytes.get(self.at / 8)?;
            let rest = byte << (self.at % 8);
            if rest == 0 {
                self.at = (self.at / 8 + 1) * 8;
            } else {
                self.at += rest.leading_zeros() as usize + 1;
                return u32::try_from(self.at - start - 1).ok();
            }
        }
    }

    pub fn align(&mut self) {
        self.at = self.at.div_ceil(8) * 8;
    }

    /// Whole bytes read so far.
    pub fn position(&self) -> usize {
        self.at / 8
    }
}

const fn table(polynomial: u16, width: u32) -> [u16; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = (i as u16) << (width - 8);
        let mut bit = 0;
        while bit < 8 {
            let high = value >> (width - 1) & 1 == 1;
            value <<= 1;
            if high {
                value ^= polynomial;
            }
            bit += 1;
        }
        table[i] = if width == 8 { value & 0xff } else { value };
        i += 1;
    }
    table
}

static CRC8: [u16; 256] = table(0x07, 8);
static CRC16: [u16; 256] = table(0x8005, 16);

pub fn crc8(bytes: &[u8]) -> u8 {
    bytes
        .iter()
        .fold(0, |crc, b| CRC8[(crc ^ b) as usize] as u8)
}

pub fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, b| {
        crc << 8 ^ CRC16[((crc >> 8) as u8 ^ b) as usize]
    })
}
