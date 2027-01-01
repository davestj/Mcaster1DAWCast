# Third-party libraries

The code in this repository is our own. The program also contains these libraries, which
`tools/build-codecs.sh` builds from their official sources. Their licenses ask for this notice; the
texts are in `licenses/`.

| Library | For | License |
|---|---|---|
| LAME 4.1 | MP3 encoding | LGPL |
| mpg123 1.34.1 | MP3 decoding | LGPL 2.1 |
| libopus 1.6.1 | Opus | BSD |
| libogg 1.3.6, libvorbis 1.3.7 | Vorbis | BSD |

Rust crates are listed in `Cargo.lock`. `fdk-aac.dll` and `libfdk-aac.so.2`, for AAC on Windows and Linux, are separate
files and not part of the program. A release that ships them must include `licenses/fdk-aac.txt` and say
where their source is. `LICENSE-EXCEPTION.md` allows using them with this program.
