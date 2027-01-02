// SPDX-License-Identifier: GPL-3.0-or-later
//! The guide in the program.

use eframe::egui::{self, RichText, Ui, vec2};

use crate::app::App;
use crate::brand;

/// The window, while it is open.
#[derive(Default)]
pub struct Help {
    topic: usize,
    search: String,
}

/// Name and text. Lines that begin with "- " are steps or points, others paragraphs.
pub const TOPICS: [(&str, &str); 18] = [
    ("First steps", "Mcaster1DAWCast records, edits, mixes and masters sound.\n\
        - Press Add files, or drop sound files on the window. Each one gets a track.\n\
        - Press Play, or the space bar. Click the ruler at the top to go to another place.\n\
        - Drag clips to move them, and their ends to make them shorter. Drag the small handles at the top corners for fades.\n\
        - Press Export to make a finished file.\n\
        Nothing you do changes your sound files. Undo takes back every step, as far as you like.\n\
        The buttons at the top right choose what you see: Basic for the essentials, Pro for music and mastering, Podcaster for shows, Guitar for playing through an amp, Publishing for sending files out. Changing between them never changes your project."),
    ("Recording", "- Choose your microphone beside In, at the top. A device with many inputs shows each of them.\n\
        - Press Test and speak. The level should reach green, never red.\n\
        - Put the playhead where the recording should begin, then press Record, or R.\n\
        - Press Record or Stop again to end it. The recording appears on a new track.\n\
        You hear the other tracks while you record. Use headphones, or the microphone picks them up too.\n\
        Recordings are in the folder Recordings of Mcaster1DAWCaster, or beside your project once it is saved.\n\
        If only silence is recorded on a Mac, allow the microphone for Mcaster1DAWCast in System Settings, Privacy & Security."),
    ("Cutting and fades", "- Click a clip to choose it.\n\
        - Split cuts it at the playhead. Delete takes the chosen clip away.\n\
        - Clips that you move catch the ends of others and the playhead. Hold Alt to move them freely.\n\
        - Clips on the same track may overlap: both are heard.\n\
        For cuts inside a sound, use the wave editor."),
    ("Loops and tempo", "In Pro, below the master, are the tempo of the song and the chosen clip.\n\
        - Set the tempo, or press Tap along with the song. Bars and beats shows them on the timeline, and clips are caught by them. Hold Alt to move freely.\n\
        - Click a clip and press Loop, or L. From then on it follows the tempo, and its pitch stays. Drag its end to repeat it as often as you like.\n\
        - If a loop plays at half or double speed, choose another number of beats beside Loop. Loops made for ACID know their beats by themselves.\n\
        - Pitch moves a clip up or down by semitones.\n\
        - D puts the same clip once more behind itself.\n\
        - Change tempo here sets another tempo from the bar at the playhead on. Each change has a row of its own, where you can move or remove it.\n\
        If you change the tempo, loops and notes stay on their beats. Ordinary clips stay where they are. Loops are cut where the tempo changes."),
    ("Notes and MIDI", "Add an instrument, in Pro below the tempo, makes a track for notes and opens the piano roll. MIDI files can be dropped into the window; each part gets a track of its own.\n\
        - Double-click adds a note or removes it. Drag a note to move it, or its end to make it longer. Notes are caught by the lines; hold Alt to move freely.\n\
        - Drag over empty space to choose several notes, or click them with Shift. Cmd+C and Cmd+V copy them to the playhead.\n\
        - Below the notes is their loudness. Drag the dots.\n\
        - Up and Down move the chosen notes by a semitone, with Shift by an octave.\n\
        - The list at the top chooses what plays: a built-in instrument, or any instrument plugin on this computer.\n\
        - A MIDI keyboard plays the notes that are open, and so do the keys at the left. Record keys counts one bar, then records from the playhead on.\n\
        - Drag the end of the clip on its track to repeat the pattern.\n\
        - Save MIDI writes all notes of the song to a file for other programs. Pitch bends are neither read nor written."),
    ("Wave editor", "Double click a clip, or choose it and press Edit.\n\
        - Drag over the wave to select a part. Without a selection, a tool works on the whole clip.\n\
        - Cut, copy, paste, delete, silence, change the level, normalize, fade or reverse it.\n\
        - Spectrum shows high and low sounds over time. Drag a box around a whistle or hum to make only that quieter.\n\
        - Mark names a place, or a region if something is selected. Export regions makes a file of each.\n\
        - Measure tells loudness and true peak.\n\
        Escape leads back to the tracks. Your file stays as it was; the changes are in the project."),
    ("Mixer and effects", "Press X, or Show mixer in Pro.\n\
        - Every track has a fader, a balance, a level meter and a list of effects.\n\
        - Press + Effect, then search, or choose a maker, a type or a format. Click the name of an effect to open its window.\n\
        - Sound goes through the effects from top to bottom, so their order matters.\n\
        - A bus brings several tracks together, with effects and a fader in common. A send gives a copy of a track to a bus, such as one with a reverb.\n\
        Plugins run in a program of their own. If one crashes, the music goes on without it."),
    ("Mastering with LANDR", "- In Pro, press Add LANDR Mastering Pro, then click its name to open it. It asks for your license the first time.\n\
        - Play the loudest part of the song, and start the mastering in LANDR's window.\n\
        - Save the project, so that LANDR's settings are kept.\n\
        LANDR should be the last effect on the master. Equalizers, exciters and bass effects belong before it: behind it, they push the sound over the limit that LANDR has just set.\n\
        If CLIP lights up, or the export says that the mix is too loud, turn down what comes after LANDR, or move it up in the list."),
    ("Automation", "Faders, knobs and effects can move along the song.\n\
        - Press A beside a track to see its line. Click on the line to add a point, and drag points.\n\
        - Or press Write moves, play, and move a fader: what you do is written down.\n\
        Lines stay where they are when you move a clip."),
    ("Podcast shows", "Choose Podcaster, then New show.\n\
        - Give every person a microphone in the list at the right. Everyone is recorded into a file of their own.\n\
        - Add guest is for somebody beside you, Remote guest for somebody in a call.\n\
        - Music goes down by itself while somebody talks.\n\
        - The soundboard plays jingles with the keys 1 to 9. They become part of the show while it plays or is recorded.\n\
        - C adds a chapter at the playhead. Players show chapters and your notes.\n\
        - Export episode makes the file at -16 LUFS, the usual loudness of podcasts."),
    ("Guitar sessions", "Choose Guitar, then a guitar or a bass session.\n\
        - Put the cable into the instrument input of your audio interface, often called Hi-Z or INST. Choose the interface beside In, at the top, and the input on the right.\n\
        - Press Plug in, and tune: play one string at a time until it is green.\n\
        - Press Match my guitar and strum hard for five seconds. Then the amp is driven as by your guitar itself.\n\
        - Press Hear the amp to play through it. Turn off direct monitoring on the interface, or you hear the clean guitar too.\n\
        - Delay is the time from the string to your ear. Smaller blocks make it shorter. If it crackles, choose larger ones.\n\
        - On Windows, choose the ASIO device of your interface beside In and Out, the same for both. It is the fastest way. Driver settings opens its own window for the size of blocks.\n\
        - Set the tempo, or tap it. The metronome and the count-in are only for your ears.\n\
        - Press Record guitar. The clean guitar is recorded, so you can choose another amp afterwards.\n\
        Recording again over the same place replaces what was there."),
    ("GuitarSmith", "MC1 - GuitarSmith is an amp with its cabinet, pedals, microphones and room. In a guitar session, press Open amp. On other tracks, add it as an effect.\n\
        - Amp and room: choose one of six amps, the cabinet and the room, and turn the knobs on the amp itself.\n\
        - Microphones: drag both in front of the speaker. The middle is brighter, the edge darker, and further away more of the room is heard.\n\
        - Pedals: press + for a new one, drag a pedal to another place, and step on its switch to turn it on or off. Pedals behind the amp are for echo and room.\n\
        - Captured Amp plays a file of Neural Amp Modeler (.nam), of which there are thousands on the internet. Drop it on the window, or put it into the folder that the list opens. Cabinet File does the same with the sound of a cabinet (an IR, as WAV). Both stay in their folder, and a project needs them there.\n\
        - Guitar Level fits your guitar to the amp. Match my guitar sets it."),
    ("Live shows", "Live shows go out through Mcaster1 DSP Encoder 2, a program of its own. Open it once by hand, so that it can be found.\n\
        - In the encoder, set up your server, and choose \"A player with our plugin\" as the input.\n\
        - In Podcaster mode, press Go on air. The button turns red when the encoder gets your sound.\n\
        - Connect to your server in the encoder. Its window tells whether the server takes the stream.\n\
        Listeners hear the microphones with their effects, the music and the soundboard. Mute a track to cough: M beside its name.\n\
        You don't hear your own microphone here, because it would come late."),
    ("Exporting", "- Choose the format. WAV and FLAC lose nothing, MP3 plays everywhere, M4A and Opus are smaller.\n\
        - A loudness makes files equally loud: -14 LUFS for streaming services, -16 for podcasts. Peaks stay below -1 dB.\n\
        - Title, artist and cover are shown by players.\n\
        Many files at once converts or masters a whole list.\n\
        If the mix is too loud for the file, you are told, and can make it again without distortion."),
    ("Publishing", "Publishing mode sends finished files to the places you add.\n\
        - Press Add a place. A server takes files by SFTP, SCP or HTTPS. WordPress and the Mcaster1 blog get a post with a player.\n\
        - For WordPress, make an application password there, under Users, Profile. Your usual password doesn't work.\n\
        - Press Test to see whether the server lets you in. Passwords are kept in the keychain of this computer.\n\
        - After an export the new file is chosen already. Or press Choose files.\n\
        - A post is a draft that only you see, unless you choose Public.\n\
        - Send starts at once, and more files can wait behind it. If the connection breaks, it is tried again.\n\
        Sent and waiting is the history. Removing something there doesn't remove it from the server."),
    ("Saving and recovery", "Save keeps the project: clips, mixer, effects and notes. Your sound files stay where they are, so don't move or delete them.\n\
        Unsaved work is kept every few seconds. After a crash, you are asked whether to bring it back.\n\
        Projects, recordings and settings are in the folder Mcaster1DAWCaster, in your own folder. On Windows it is in Program Files, Mcaster1."),
    ("If something is wrong", "- No sound: look at Out at the top, and at the M and S buttons of your tracks. S lets you hear only that track.\n\
        - Distortion: CLIP beside the meters means that it is too loud. Turn the master or an effect down.\n\
        - A plugin is missing: it has to be an Audio Unit or VST3. On Windows and Linux there are only VST3 plugins.\n\
        - Use our MC1 effects in another program: the installer puts them there too, as VST3, and on a Mac also as Audio Units. Look for the maker Mcaster1.\n\
        - A file is missing: put it back where it was, then open the project again.\n\
        - Crackling: close other programs, or bypass effects that need much power."),
    ("Keys", "Space: play or stop\nHome: go to the start\nR: record\nS: split at the playhead\nE: edit the chosen clip\nDelete: take the chosen clip away\nF: show everything\nL: loop the chosen clip\nD: the chosen clip once more\nB: bars and beats, or minutes\nX: mixer or tracks\nW: write moves of faders and knobs\nC: add a chapter, in Podcaster\n1 to 9: soundboard, in Podcaster\nF1: this help\nCmd+S: save\nCmd+Z: undo\nShift+Cmd+Z: redo\nIn the wave editor\nCmd+A: select everything\nM: mark\nZ: ends to zero crossings\nEscape: back to the tracks"),
];

fn text(ui: &mut Ui, all: &str) {
    for line in all.lines().map(brand::keys) {
        if let Some(point) = line.strip_prefix("- ") {
            ui.horizontal_top(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new("•").color(brand::CORP_BLUE));
                ui.add(egui::Label::new(point).wrap());
            });
        } else {
            ui.add(egui::Label::new(line).wrap());
        }
        ui.add_space(3.0);
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1)) {
        app.help = if app.help.is_some() { None } else { Some(Help::default()) };
    }
    let Some(h) = &mut app.help else { return };
    let mut open = true;
    egui::Window::new("Help").open(&mut open).collapsible(false).resizable(false).default_pos([120.0, 90.0]).show(ctx, |ui| {
        ui.set_width(600.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(170.0, 420.0), |ui| ui.vertical(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut h.search).hint_text("Search").desired_width(160.0)).on_hover_text("Show only topics with this word");
                brand::name(ui, &r, "Search the help");
                let word = h.search.trim().to_lowercase();
                let found: Vec<usize> = (0..TOPICS.len()).filter(|n| word.is_empty() || format!("{} {}", TOPICS[*n].0, TOPICS[*n].1).to_lowercase().contains(&word)).collect();
                if !found.contains(&h.topic) && let Some(first) = found.first() { h.topic = *first }
                if found.is_empty() { ui.label(RichText::new("Nothing found").color(brand::MUTED)); }
                for n in found {
                    if ui.add_sized([160.0, 23.0], egui::Button::selectable(h.topic == n, TOPICS[n].0)).clicked() { h.topic = n }
                }
            }));
            ui.separator();
            egui::ScrollArea::vertical().id_salt(h.topic).max_height(420.0).auto_shrink(false).show(ui, |ui| ui.vertical(|ui| {
                ui.label(brand::heading(TOPICS[h.topic].0, 17.0));
                ui.add_space(6.0);
                text(ui, TOPICS[h.topic].1);
            }));
        });
    });
    if !open { app.help = None }
}
