// SPDX-License-Identifier: GPL-3.0-or-later
//! Title, artist, cover and so on, in the way of each kind of file.

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use dawcast_core::Project;

pub struct Written {
    /// Names as in Vorbis comments, with values that aren't empty.
    texts: Vec<(&'static str, String)>,
    cover: Option<(&'static str, Vec<u8>)>,
    /// Where each begins and ends, in milliseconds.
    chapters: Vec<(u64, u64, String)>,
}

fn sized(data: &[u8]) -> Vec<u8> {
    [&(data.len() as u32).to_be_bytes()[..], data].concat()
}

/// A box of an MP4 file.
pub fn atom(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    [&(content.len() as u32 + 8).to_be_bytes()[..], name, &content].concat()
}

impl Written {
    pub fn new(p: &Project) -> Result<Self> {
        let t = &p.tags;
        // Players show it as the description of an episode.
        let comment = if t.comment.trim().is_empty() { &p.notes } else { &t.comment };
        let (told, ms) = (p.told_chapters(), |frame: u64| frame * 1000 / u64::from(p.rate));
        let ends = told.iter().skip(1).map(|c| c.at).chain([p.length()]);
        let chapters = told.iter().zip(ends).map(|(c, end)| (ms(c.at), ms(end), c.title.clone())).collect();
        let all = [("TITLE", &t.title), ("ARTIST", &t.artist), ("ALBUM", &t.album), ("DATE", &t.year), ("GENRE", &t.genre), ("COMMENT", comment)];
        let texts = all.into_iter().map(|(n, v)| (n, v.trim().replace('\0', ""))).filter(|(_, v)| !v.is_empty()).collect();
        let cover = match &t.cover {
            None => None,
            Some(file) => {
                let data = std::fs::read(file).with_context(|| format!("the cover {} can't be read", file.display()))?;
                let kind = match &data[..] {
                    [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
                    [0x89, b'P', b'N', b'G', ..] => "image/png",
                    _ => bail!("the cover has to be a JPEG or PNG picture"),
                };
                // MP4 and FLAC count in 32 and 24 bits.
                anyhow::ensure!(data.len() < 15 << 20, "the cover is larger than 15 MB");
                Some((kind, data))
            }
        };
        Ok(Self { texts, cover, chapters })
    }

    fn empty(&self) -> bool {
        self.texts.is_empty() && self.cover.is_none() && self.chapters.is_empty()
    }

    /// The content of a picture block of FLAC.
    fn picture(&self) -> Option<Vec<u8>> {
        let (kind, data) = self.cover.as_ref()?;
        // Front cover; size and colors may stay unknown.
        Some([&3u32.to_be_bytes()[..], &sized(kind.as_bytes()), &[0; 20], &sized(data)].concat())
    }

    pub fn flac_picture(&self) -> Option<Vec<u8>> {
        let p = self.picture()?;
        Some([&[0x86], &(p.len() as u32).to_be_bytes()[1..], &p].concat())
    }

    /// `picture` adds the cover, which Ogg keeps in a comment.
    pub fn comments(&self, picture: bool) -> Vec<(String, String)> {
        let mut all: Vec<_> = self.texts.iter().map(|(n, v)| (n.to_string(), v.clone())).collect();
        for (n, (at, _, title)) in self.chapters.iter().enumerate() {
            let s = at / 1000;
            all.push((format!("CHAPTER{n:03}"), format!("{:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, at % 1000)));
            all.push((format!("CHAPTER{n:03}NAME"), title.clone()));
        }
        if let Some(p) = self.picture().filter(|_| picture) {
            all.push(("METADATA_BLOCK_PICTURE".into(), base64::engine::general_purpose::STANDARD.encode(p)));
        }
        all
    }

    /// ID3 version 2.3, which everything reads. Empty without tags.
    pub fn id3(&self) -> Vec<u8> {
        if self.empty() {
            return Vec::new();
        }
        let wide = |s: &str| -> Vec<u8> { [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect() };
        let mut frames = Vec::new();
        let mut add = |name: &str, content: Vec<u8>| {
            frames.extend(name.as_bytes());
            frames.extend((content.len() as u32).to_be_bytes());
            frames.extend([0, 0]);
            frames.extend(content);
        };
        for (name, value) in &self.texts {
            let id = match *name {
                "TITLE" => "TIT2",
                "ARTIST" => "TPE1",
                "ALBUM" => "TALB",
                "DATE" => "TYER",
                "GENRE" => "TCON",
                _ => {
                    add("COMM", [&b"\x01eng"[..], &[0xFF, 0xFE, 0, 0], &wide(value)].concat());
                    continue;
                }
            };
            add(id, [&[1], &wide(value)[..]].concat());
        }
        if let Some((kind, data)) = &self.cover {
            add("APIC", [b"\0", kind.as_bytes(), &[0, 3, 0], data].concat());
        }
        // The list counts in one byte.
        let chapters = &self.chapters[..self.chapters.len().min(255)];
        if !chapters.is_empty() {
            let names: String = (0..chapters.len()).map(|n| format!("chp{n}\0")).collect();
            add("CTOC", [b"toc\0\x03", &[chapters.len() as u8][..], names.as_bytes()].concat());
        }
        for (n, (from, to, title)) in chapters.iter().enumerate() {
            let text = [&[1], &wide(title)[..]].concat();
            let title = [b"TIT2", &(text.len() as u32).to_be_bytes()[..], &[0, 0], &text].concat();
            let times = [*from as u32, *to as u32, u32::MAX, u32::MAX].map(u32::to_be_bytes).concat();
            add("CHAP", [format!("chp{n}\0").as_bytes(), &times, &title].concat());
        }
        let n = frames.len() as u32;
        let size = [(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127];
        [b"ID3\x03\0\0", &size[..], &frames].concat()
    }

    /// The `LIST` chunk of WAV.
    pub fn info(&self) -> Vec<u8> {
        let mut list = b"INFO".to_vec();
        for (name, value) in &self.texts {
            let id = match *name { "TITLE" => b"INAM", "ARTIST" => b"IART", "ALBUM" => b"IPRD", "DATE" => b"ICRD", "GENRE" => b"IGNR", _ => b"ICMT" };
            list.extend(id);
            list.extend((value.len() as u32 + 1).to_le_bytes());
            list.extend(value.as_bytes());
            list.extend(vec![0; 2 - value.len() % 2]);
        }
        if self.texts.is_empty() { Vec::new() } else { [b"LIST", &(list.len() as u32).to_le_bytes()[..], &list].concat() }
    }

    /// The `udta` box of MP4, as iTunes writes it.
    pub fn itunes(&self) -> Vec<u8> {
        let data = |kind: u32, v: &[u8]| atom(b"data", &[&kind.to_be_bytes(), &[0; 4], v]);
        let mut list = atom(b"\xA9too", &[&data(1, concat!("Mcaster1DAWCast ", env!("CARGO_PKG_VERSION")).as_bytes())]);
        for (name, value) in &self.texts {
            let id = match *name { "TITLE" => b"\xA9nam", "ARTIST" => b"\xA9ART", "ALBUM" => b"\xA9alb", "DATE" => b"\xA9day", "GENRE" => b"\xA9gen", _ => b"\xA9cmt" };
            list.extend(atom(id, &[&data(1, value.as_bytes())]));
        }
        if let Some((kind, picture)) = &self.cover {
            list.extend(atom(b"covr", &[&data(if *kind == "image/png" { 14 } else { 13 }, picture)]));
        }
        let handler = atom(b"hdlr", &[&[0; 8], b"mdirappl", &[0; 9]]);
        let meta = atom(b"meta", &[&[0; 4], &handler, &atom(b"ilst", &[&list])]);
        let chapters = &self.chapters[..self.chapters.len().min(255)];
        if chapters.is_empty() {
            return atom(b"udta", &[&meta]);
        }
        let mut names = [&[1, 0, 0, 0, 0, 0, 0, 0], &[chapters.len() as u8][..]].concat();
        for (at, _, title) in chapters {
            let mut end = title.len().min(255);
            while !title.is_char_boundary(end) { end -= 1 }
            names.extend((at * 10_000).to_be_bytes());
            names.push(end as u8);
            names.extend(&title.as_bytes()[..end]);
        }
        atom(b"udta", &[&atom(b"chpl", &[&names]), &meta])
    }
}
