//! Finds installed plugins. VST3 files that don't say what they hold are asked, once, each in a process of its own.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Format, Found, HOST};

/// A file that takes longer to say what it is isn't waited for.
const PATIENCE: Duration = Duration::from_secs(20);

/// What a VST3 file offers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub maker: String,
    pub classes: Vec<Class>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Class {
    pub id: String,
    pub name: String,
    /// Such as "Fx" or "Instrument".
    pub kinds: Vec<String>,
}

/// Answers by file, with the time the file was changed.
type Known = HashMap<PathBuf, (u64, Card)>;

/// Every installed plugin, by maker and name. Files that have to be asked what they hold are only asked if there is a file
/// to remember the answers in; otherwise they count as effects.
pub fn list(memory: Option<&Path>) -> Vec<Found> {
    let mut all = Vec::new();
    #[cfg(target_os = "macos")]
    all.extend(crate::au::list_audio_units());
    let mut files = Vec::new();
    for folder in vst3_folders() {
        bundles(&folder, &folder, &mut files);
    }
    let known = memory.map(|m| ask(&files, m)).unwrap_or_default();
    all.extend(files.iter().flat_map(|(root, file)| describe(root, file, known.get(file).map(|k| &k.1))));
    all.sort_by_cached_key(|f| (f.maker.to_lowercase(), f.name.to_lowercase(), f.format));
    all.dedup();
    all
}

fn vst3_folders() -> Vec<PathBuf> {
    let var = |v: &str| std::env::var_os(v).map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") {
        vec![var("HOME").join("Library/Audio/Plug-Ins/VST3"), "/Library/Audio/Plug-Ins/VST3".into()]
    } else if cfg!(windows) {
        vec![var("CommonProgramFiles").join("VST3"), var("LOCALAPPDATA").join("Programs/Common/VST3")]
    } else {
        vec![var("HOME").join(".vst3"), "/usr/lib/vst3".into(), "/usr/local/lib/vst3".into()]
    }
}

fn changed(file: &Path) -> u64 {
    // Installers may leave the bundle's own time alone.
    let inside = ["Contents/Info.plist", "Contents"].iter().map(|f| file.join(f));
    let times = inside.chain([file.to_owned()]).filter_map(|f| f.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok());
    times.map(|t| t.as_secs()).max().unwrap_or(0)
}

/// Ask all files that don't tell by themselves and aren't known yet.
fn ask(files: &[(PathBuf, PathBuf)], memory: &Path) -> Known {
    let mut known: Known = std::fs::read(memory).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let before = known.len();
    known.retain(|f, (time, _)| changed(f) == *time);
    let new: Vec<&PathBuf> = files.iter().map(|f| &f.1).filter(|f| info(f).is_none() && !known.contains_key(*f)).collect();
    if new.is_empty() && known.len() == before {
        return known;
    }
    let (left, known) = (Mutex::new(new.into_iter()), Mutex::new(known));
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                loop {
                    let Some(file) = left.lock().unwrap().next() else { break };
                    // One that has no answer is remembered as such, or it would hold up every search.
                    let card = card_of(file).unwrap_or_default();
                    known.lock().unwrap().insert(file.clone(), (changed(file), card));
                }
            });
        }
    });
    let known = known.into_inner().unwrap();
    if let Ok(text) = serde_json::to_vec(&known) {
        let _ = std::fs::write(memory, text);
    }
    known
}

fn card_of(file: &Path) -> Option<Card> {
    let mut command = Command::new(crate::remote::program().ok()?);
    let mut child = command.arg(HOST).arg(file).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        out.read_to_end(&mut text).map(|_| text)
    });
    let begun = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if begun.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    serde_json::from_slice(&reader.join().ok()?.ok()?).ok()
}

/// VST3 bundles, each with the plugin folder it is in.
fn bundles(root: &Path, folder: &Path, all: &mut Vec<(PathBuf, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "vst3") {
            #[cfg(not(target_os = "macos"))]
            if crate::module::program(&path).is_none() {
                continue; // for another kind of computer
            }
            all.push((root.to_owned(), path));
        } else if path.is_dir() && path.components().count() < root.components().count() + 4 {
            bundles(root, &path, all);
        }
    }
}

/// What a bundle says about itself without being loaded.
fn info(path: &Path) -> Option<Card> {
    let files = ["Contents/Resources/moduleinfo.json", "Contents/moduleinfo.json"];
    let info = relaxed(&files.iter().find_map(|f| std::fs::read_to_string(path.join(f)).ok())?)?;
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
    // Some files have the second spelling.
    let audio = |c: &&serde_json::Value| ["Category", "Catetory"].iter().any(|k| c[k] == "Audio Module Class");
    let class = |c: &serde_json::Value| Class {
        id: text(&c["CID"]).to_uppercase(),
        name: text(&c["Name"]),
        kinds: c["Sub Categories"].as_array().into_iter().flatten().map(text).collect(),
    };
    let classes = info["Classes"].as_array().into_iter().flatten().filter(audio).map(class).collect();
    Some(Card { maker: text(&info["Factory Info"]["Vendor"]), classes })
}

/// What to list for a bundle, from what it says or has answered. A silent one is taken for an effect.
fn describe(root: &Path, path: &Path, asked: Option<&Card>) -> Vec<Found> {
    let Some(name) = path.file_stem() else { return Vec::new() };
    let mut name = name.to_string_lossy().into_owned();
    let id = path.to_string_lossy().into_owned();
    // Makers often have a folder of their own.
    let below: Vec<_> = path.strip_prefix(root).unwrap_or(path).components().collect();
    let mut maker = if below.len() > 1 { below[0].as_os_str().to_string_lossy().into_owned() } else { "Other".into() };
    let (mut instrument, mut kinds) = (false, Vec::new());
    if let Some(card) = info(path).or_else(|| asked.cloned()).filter(|c| !c.classes.is_empty()) {
        if !card.maker.is_empty() {
            maker = card.maker;
        }
        let is = |c: &Class, kind: &str| c.kinds.iter().any(|k| k == kind);
        let [c] = &card.classes[..] else {
            // Many come in a mono and a stereo version; only the second works here.
            let fits = card.classes.iter().filter(|c| !is(c, "Mono") || is(c, "Stereo"));
            let one = |c: &Class| {
                let id = format!("{id}|{}", c.id);
                split_id(&id).1.filter(|_| !c.name.is_empty())?; // or it could not be found again
                Some(Found { format: Format::Vst3, id, maker: maker.clone(), name: c.name.clone(), instrument: is(c, "Instrument"), kind: kind(&c.name, &c.kinds) })
            };
            return fits.filter_map(one).collect();
        };
        if !c.name.is_empty() {
            name.clone_from(&c.name);
        }
        instrument = is(c, "Instrument");
        kinds.clone_from(&c.kinds);
    } else if let Some(rest) = name.strip_prefix("uaudio_") {
        name = rest.replace('_', " ");
        maker = "Universal Audio (UADx)".into();
    }
    vec![Found { format: Format::Vst3, id, maker, instrument, kind: kind(&name, &kinds), name }]
}

/// Of an effect, from what it says it is, or else from words in its name.
pub fn kind(name: &str, kinds: &[String]) -> &'static str {
    const SAID: [(&str, &str); 17] = [
        ("Analyzer", "Analyzer"), ("Channel Strip", "Channel strip"), ("Mastering", "Mastering"), ("Reverb", "Reverb"), ("Delay", "Delay"), ("EQ", "Equalizer"), ("Filter", "Equalizer"),
        ("Dynamics", "Dynamics"), ("Pitch Shift", "Pitch"), ("Vocals", "Channel strip"), ("Distortion", "Saturation"), ("Modulation", "Modulation"), ("Restoration", "Restoration"),
        ("Microphone", "Channel strip"), ("Spatial", "Spatial"), ("Surround", "Spatial"), ("Instrument", "Instrument"),
    ];
    // Words that say most come first. Short ones have to stand alone.
    const WORDS: [(&str, &[&str]); 18] = [
        ("Dynamics", &["compressor", "limiter", "gate", "expander"]),
        ("Studio", &["studios", "hemisphere", "mic collection"]),
        ("Saturation", &["guitar studio", "vibe analog"]),
        ("Instrument", &["electra", "opal", "minimoog", "polymax", "ravel", "anthem", "waterfall b3", "synth", "piano"]),
        ("Analyzer", &["analy", "scope", "tuner", "meter", "loudness", "key finder"]),
        ("Mastering", &["mastering"]),
        ("Channel strip", &["channel strip", "preamp", "console", "610", "api vision", "ssl", "neve 1073", "century", "voxbox", "avalon", "helios", "6176", "vocal suite"]),
        ("Restoration", &["denois", "de-nois", "declick", "de-click", "repair", "restor", "voice isolation", "soundisolation"]),
        ("Reverb", &["reverb", "plate", "chamber", "224", "480", "emt", "room", "hall", "verb", "capitol"]),
        ("Delay", &["delay", "echo", "galaxy"]),
        ("Equalizer", &["eq", "equal", "pultec", "passive", "filter", "pass", "shelf", "bandpass", "comb"]),
        ("Dynamics", &["compress", "limit", "gate", "expand", "1176", "la-2a", "la-3a", "la2a", "la3a", "fairchild", "distressor", "dbx", "175", "176", "2500", "la-2", "dynamic", "mu", "multiband", "leveler", "ducker", "transient", "agc", "maxim", "peak", "bus comp"]),
        ("Modulation", &["chorus", "flanger", "phaser", "tremolo", "rotary", "vibrato", "ringmod", "ring mod", "modulat", "autopan", "dimension", "brigade", "freqshift"]),
        ("Pitch", &["pitch", "tune", "harmon", "octav", "vocoder", "timepitch"]),
        ("Saturation", &["studer", "ampex", "tape", "amp", "saturat", "wavefold", "bitfun", "distort", "overdrive", "fuzz", "drive", "waveshaper", "bitcrush", "lofi", "tube", "oxide", "verve", "ruby", "woodrow", "dream", "lion", "showtime", "anti"]),
        ("Spatial", &["stereo", "spatial", "panner", "pan", "width", "matrix", "surround", "mixer"]),
        ("Enhancer", &["excit", "enhanc", "bass"]),
        ("Creative", &["noise", "speech", "generator", "oscillator"]),
    ];
    if let Some((_, k)) = SAID.iter().find(|(s, _)| kinds.iter().any(|k| k == s)) { return k }
    let name = name.to_lowercase();
    let alone: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let fits = |w: &str| if w.len() < 5 && !w.contains(['-', ' ']) { alone.contains(&w) || alone.iter().any(|a| (w.len() > 2 || w == "eq") && a.ends_with(w) || w.starts_with(|c: char| c.is_ascii_digit()) && a.starts_with(w)) } else { name.contains(w) };
    WORDS.iter().find(|(_, words)| words.iter().any(|w| fits(w))).map_or("Other", |(k, _)| k)
}

/// The file, and which of its effects if it names one.
pub fn split_id(id: &str) -> (&str, Option<&str>) {
    match id.rsplit_once('|') {
        Some((file, class)) if class.len() == 32 && class.bytes().all(|b| b.is_ascii_hexdigit()) => (file, Some(class)),
        _ => (id, None),
    }
}

/// These files may have commas before closing brackets, which JSON doesn't.
fn relaxed(text: &str) -> Option<serde_json::Value> {
    let mut out = String::with_capacity(text.len());
    let (mut quoted, mut escaped) = (false, false);
    for c in text.chars() {
        if !quoted && matches!(c, '}' | ']') {
            let kept = out.trim_end();
            if kept.ends_with(',') {
                out.truncate(kept.len() - 1);
            }
        }
        if c == '"' && !escaped {
            quoted = !quoted;
        }
        escaped = quoted && c == '\\' && !escaped;
        out.push(c);
    }
    serde_json::from_str(&out).ok()
}

#[test]
fn types_are_told_from_names() {
    for (name, k) in [
        ("SSL G Bus Compressor", "Dynamics"), ("UADx Capitol Chambers", "Reverb"), ("UADx Pultec EQP-1A EQ", "Equalizer"), ("AUGraphicEQ", "Equalizer"), ("LANDR Mastering Pro", "Mastering"),
        ("UADx Studer A800 Tape Recorder", "Saturation"), ("UADx Galaxy Tape Echo", "Delay"), ("UADx LA-2A Tube Compressor", "Dynamics"), ("UADx Ocean Way Studios Deluxe", "Studio"), ("MNotepad", "Other"),
        ("UADx Dream 65 Reverb Amp", "Reverb"), ("MStereoScope", "Analyzer"), ("UADx Paradise Guitar Studio", "Saturation"), ("AURogerBeep", "Other"),
    ] { assert_eq!(kind(name, &[]), k, "{name}") }
    assert_eq!(kind("Anything", &["Fx".into(), "Reverb".into()]), "Reverb");
}

#[test]
fn reads_relaxed_json() {
    let v = relaxed("{\"a\": [\"x,]\", \"\\\"\",\n],\n}").unwrap();
    assert_eq!(v["a"][0], "x,]");
}

#[test]
fn every_stereo_plugin_of_a_file_is_listed() {
    let root = std::env::temp_dir().join(format!("dawcast-find-{}", std::process::id()));
    let bundle = root.join("Many.vst3");
    std::fs::create_dir_all(bundle.join("Contents/Resources")).unwrap();
    let class = |key: &str, n: u32, name: &str, kinds: &str| {
        format!(r#"{{"CID": "{n:032x}", "{key}": "Audio Module Class", "Name": "{name}", "Sub Categories": [{kinds}],}},"#)
    };
    let classes = [
        class("Catetory", 1, "EQ Mono", r#""Fx", "Mono""#),
        class("Catetory", 2, "EQ Stereo", r#""Fx", "Stereo""#),
        class("Category", 3, "Synth", r#""Instrument""#),
        class("Category", 10, "Reverb", r#""Fx""#),
        class("Other", 5, "Window", ""),
    ];
    let info = format!(r#"{{"Factory Info": {{"Vendor": "Maker"}}, "Classes": [{}]}}"#, classes.concat());
    std::fs::write(bundle.join("Contents/Resources/moduleinfo.json"), info).unwrap();
    let found = describe(&root, &bundle, None);
    let names: Vec<_> = found.iter().map(|f| (&*f.maker, &*f.name, f.instrument)).collect();
    assert_eq!(names, [("Maker", "EQ Stereo", false), ("Maker", "Synth", true), ("Maker", "Reverb", false)]);
    assert_eq!(split_id(&found[2].id), (bundle.to_str().unwrap(), Some("0000000000000000000000000000000A")));
    assert_eq!(split_id("/a|b/c.vst3"), ("/a|b/c.vst3", None));
    std::fs::remove_dir_all(root).unwrap();
}
