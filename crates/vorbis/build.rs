// SPDX-License-Identifier: GPL-3.0-or-later

include!("../link.rs");

fn main() {
    link(&["vorbisenc", "vorbis", "ogg"]);
}
