use std::ffi::c_void;
use std::cell::RefCell;
use std::ptr::{NonNull, null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use anyhow::{Result, ensure};
use objc2_audio_toolbox::*;
use objc2_core_audio_types::*;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::msg_send;
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use objc2_core_foundation::*;
use objc2_foundation::{NSBundle, NSSize, NSString, NSURL};

use dawcast_core::{Moment, Parameter, Strike};

use crate::{Effect, Format, Found, Held, MAX_BLOCK, fade_out, notes_in};

#[link(name = "CoreAudioKit", kind = "framework")]
unsafe extern "C" {}

fn check(what: &str, status: i32) -> Result<()> {
    ensure!(status == 0, "{what} failed with status {status}");
    Ok(())
}

fn component_name(c: AudioComponent) -> String {
    let mut s: *const CFString = null();
    unsafe {
        AudioComponentCopyName(c, NonNull::from(&mut s));
        NonNull::new(s.cast_mut()).map(|p| CFRetained::from_raw(p).to_string()).unwrap_or_default()
    }
}

fn each_plugin(mut f: impl FnMut(AudioComponent, String) -> bool) {
    for kind in [kAudioUnitType_Effect, kAudioUnitType_MusicEffect, kAudioUnitType_MusicDevice] {
        let mut want = AudioComponentDescription {
            componentType: kind,
            componentSubType: 0,
            componentManufacturer: 0,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        let mut c: AudioComponent = null_mut();
        loop {
            c = unsafe { AudioComponentFindNext(c, NonNull::from(&mut want)) };
            if c.is_null() {
                break;
            }
            if f(c, component_name(c)) {
                return;
            }
        }
    }
}

fn code(c: AudioComponent) -> String {
    let mut d = AudioComponentDescription {
        componentType: 0,
        componentSubType: 0,
        componentManufacturer: 0,
        componentFlags: 0,
        componentFlagsMask: 0,
    };
    unsafe { AudioComponentGetDescription(c, NonNull::from(&mut d)) };
    let four = |v: u32| v.to_be_bytes().map(|b| b as char).iter().collect::<String>();
    [d.componentType, d.componentSubType, d.componentManufacturer].map(four).join(":")
}

/// Codes of instruments begin with this.
const INSTRUMENT: &str = "aumu:";

/// All installed effects and instruments. Nothing is loaded for this.
pub fn list_audio_units() -> Vec<Found> {
    let mut all = Vec::new();
    each_plugin(|c, n| {
        let (maker, name) = n.split_once(": ").unwrap_or(("Other", &n));
        let id = code(c);
        let instrument = id.starts_with(INSTRUMENT);
        all.push(Found { format: Format::Au, id, maker: maker.into(), name: name.into(), instrument, kind: crate::find::kind(name, &[]) });
        false
    });
    all
}

pub struct AudioUnitPlugin {
    unit: AudioUnit,
    instrument: bool,
    latency: AtomicU32,
    audio: Mutex<Audio>,
    /// What the plugin is told when it asks for the tempo. Boxed for the same reason as the input.
    music: Box<Mutex<(Moment, f64)>>,
    view: RefCell<Option<Retained<NSView>>>,
    /// What can be turned: its number, its name, and its lowest and highest value.
    ranges: Vec<(u32, String, f32, f32)>,
    /// Turned from outside, which its window has to be told.
    turned: AtomicBool,
}

struct Audio {
    /// Boxed so its address stays fixed for the render callback.
    input: Box<[[f32; MAX_BLOCK]; 2]>,
    position: f64,
    rate: f64,
    held: Held,
}

#[repr(C)]
struct StereoList {
    count: u32,
    buffers: [AudioBuffer; 2],
}

impl AudioUnitPlugin {
    /// Load a plugin by its code, as `list_audio_units` gives it.
    pub fn load(id: &str, rate: f64, instrument: bool, offline: bool) -> Result<Self> {
        ensure!(instrument == id.starts_with(INSTRUMENT), if instrument { "it isn't an instrument" } else { "it isn't an effect" });
        let mut found = None;
        each_plugin(|c, _| {
            let hit = code(c) == id;
            if hit {
                found = Some(c);
            }
            hit
        });
        let component = found.ok_or_else(|| anyhow::anyhow!("it isn't installed"))?;
        let mut unit: AudioUnit = null_mut();
        check("opening the plugin", unsafe { AudioComponentInstanceNew(component, NonNull::from(&mut unit)) })?;
        let audio = Audio { input: Box::new([[0.0; MAX_BLOCK]; 2]), position: 0.0, rate: 0.0, held: Held::NOTHING };
        let mut p = Self { unit, instrument, latency: AtomicU32::new(0), audio: Mutex::new(audio), music: Box::default(), view: RefCell::default(), ranges: Vec::new(), turned: AtomicBool::new(false) };
        p.set(kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitScope_Global, &(MAX_BLOCK as u32))?;
        let source = AURenderCallbackStruct {
            inputProc: Some(supply_input),
            inputProcRefCon: (&raw mut *p.audio.lock().unwrap().input).cast(),
        };
        if !instrument {
            p.set(kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, &source)?;
        }
        let callbacks = HostCallbackInfo {
            hostUserData: (&raw const *p.music).cast_mut().cast(),
            beatAndTempoProc: Some(tell_beat),
            musicalTimeLocationProc: Some(tell_bar),
            transportStateProc: Some(tell_playing),
            transportStateProc2: Some(tell_playing_or_recording),
        };
        // Many have no use for these and refuse.
        let _ = p.set(kAudioUnitProperty_OfflineRender, kAudioUnitScope_Global, &(offline as u32));
        let _ = p.set(kAudioUnitProperty_HostCallbacks, kAudioUnitScope_Global, &callbacks);
        p.prepare(rate)?;
        p.ranges = p.find_ranges();
        Ok(p)
    }

    fn set<T>(&self, property: u32, scope: u32, value: &T) -> Result<()> {
        let status = unsafe {
            AudioUnitSetProperty(self.unit, property, scope, 0, (value as *const T).cast(), size_of::<T>() as u32)
        };
        check(&format!("setting plugin property {property}"), status)
    }

    fn get<T>(&self, property: u32, value: &mut T) -> Result<()> {
        let mut size = size_of::<T>() as u32;
        let status = unsafe {
            let (to, size) = (NonNull::from(value).cast(), NonNull::from(&mut size));
            AudioUnitGetProperty(self.unit, property, kAudioUnitScope_Global, 0, to, size)
        };
        check(&format!("reading plugin property {property}"), status)
    }

    fn find_ranges(&self) -> Vec<(u32, String, f32, f32)> {
        let mut size = 0;
        // SAFETY: the plugin is asked how long its list is, then fills one of that length.
        let ids = unsafe {
            if AudioUnitGetPropertyInfo(self.unit, kAudioUnitProperty_ParameterList, kAudioUnitScope_Global, 0, &mut size, null_mut()) != 0 || size == 0 {
                return Vec::new();
            }
            let mut ids = vec![0u32; size as usize / 4];
            let to = NonNull::new(ids.as_mut_ptr()).map(NonNull::cast);
            let Some(to) = to.filter(|_| !ids.is_empty()) else { return Vec::new() };
            if AudioUnitGetProperty(self.unit, kAudioUnitProperty_ParameterList, kAudioUnitScope_Global, 0, to, NonNull::from(&mut size)) != 0 {
                return Vec::new();
            }
            ids.truncate(size as usize / 4);
            ids
        };
        ids.into_iter().filter_map(|id| {
            let mut info = std::mem::MaybeUninit::<AudioUnitParameterInfo>::zeroed();
            let mut size = size_of::<AudioUnitParameterInfo>() as u32;
            // SAFETY: all fields may be zero. The name is ours to release only if the plugin says so.
            unsafe {
                let to = NonNull::from(&mut info).cast();
                if AudioUnitGetProperty(self.unit, kAudioUnitProperty_ParameterInfo, kAudioUnitScope_Global, id, to, NonNull::from(&mut size)) != 0 {
                    return None;
                }
                let info = info.assume_init();
                let has = |f: AudioUnitParameterOptions| info.flags.0 & f.0 != 0;
                let long = NonNull::new(info.cfNameString.cast_mut()).filter(|_| has(AudioUnitParameterOptions::Flag_HasCFNameString));
                let name = match long {
                    Some(n) if has(AudioUnitParameterOptions::Flag_CFNameRelease) => CFRetained::from_raw(n).to_string(),
                    Some(n) => n.as_ref().to_string(),
                    None => info.name.iter().take_while(|c| **c != 0).map(|c| *c as u8 as char).collect(),
                };
                let fits = has(AudioUnitParameterOptions::Flag_IsWritable) && info.maxValue > info.minValue && info.minValue.is_finite() && info.maxValue.is_finite();
                fits.then_some((id, name, info.minValue, info.maxValue))
            }
        }).collect()
    }

    /// Tell an open editor that values have changed.
    fn look_again(&self) {
        let mut all = AudioUnitParameter {
            mAudioUnit: self.unit,
            mParameterID: kAUParameterListener_AnyParameter,
            mScope: kAudioUnitScope_Global,
            mElement: 0,
        };
        // SAFETY: the unit lives as long as we do.
        unsafe { AUParameterListenerNotify(null_mut(), null_mut(), NonNull::from(&mut all)) };
    }

    /// The editor the plugin's maker shipped with it.
    fn custom_view(&self) -> Option<Retained<NSView>> {
        unsafe {
            let mut info = std::mem::MaybeUninit::<AudioUnitCocoaViewInfo>::zeroed();
            self.get(kAudioUnitProperty_CocoaUI, &mut info).ok()?;
            let info = info.assume_init();
            let url: CFRetained<CFURL> = CFRetained::from_raw(info.mCocoaAUViewBundleLocation);
            let class: CFRetained<CFString> = CFRetained::from_raw(info.mCocoaAUViewClass[0]);
            let bundle = NSBundle::bundleWithURL(&*(&*url as *const CFURL).cast::<NSURL>())?;
            let class = bundle.classNamed(&NSString::from_str(&class.to_string()))?;
            let factory: Option<Retained<AnyObject>> = msg_send![class, new];
            let factory = factory?;
            // Sent by hand: makers write the type of a unit in several ways, which debug builds would refuse.
            type Ask = unsafe extern "C-unwind" fn(*const AnyObject, objc2::runtime::Sel, AudioUnit, NSSize) -> *mut NSView;
            let ask: Ask = std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());
            let select = objc2::sel!(uiViewForAudioUnit:withSize:);
            Retained::retain_autoreleased(ask(Retained::as_ptr(&factory), select, self.unit, NSSize::new(600.0, 400.0)))
        }
    }

    /// Apple's plain slider panel, for plugins that have no editor of their own.
    fn generic_view(&self) -> Option<Retained<NSView>> {
        unsafe {
            let view: Allocated<NSView> = msg_send![AnyClass::get(c"AUGenericView")?, alloc];
            msg_send![view, initWithAudioUnit: self.unit]
        }
    }
}

/// The moment, and the sample rate.
unsafe fn music(context: *mut c_void) -> (Moment, f64) {
    *unsafe { &*context.cast::<Mutex<(Moment, f64)>>() }.lock().unwrap()
}

/// Plugins leave out what they don't want to know.
unsafe fn tell<T>(to: *mut T, value: T) {
    if !to.is_null() {
        unsafe { to.write(value) };
    }
}

unsafe extern "C-unwind" fn tell_beat(context: *mut c_void, beat: *mut f64, tempo: *mut f64) -> i32 {
    unsafe {
        let (m, _) = music(context);
        tell(beat, m.quarters);
        tell(tempo, m.tempo);
    }
    0
}

unsafe extern "C-unwind" fn tell_bar(context: *mut c_void, next: *mut u32, beats: *mut f32, unit: *mut u32, bar: *mut f64) -> i32 {
    unsafe {
        let (m, rate) = music(context);
        tell(next, ((m.quarters.ceil() - m.quarters) * 60.0 / m.tempo * rate).round() as u32);
        tell(beats, m.meter.beats as f32);
        tell(unit, m.meter.unit);
        tell(bar, m.bar);
    }
    0
}

unsafe extern "C-unwind" fn tell_playing(context: *mut c_void, playing: *mut u8, changed: *mut u8, sample: *mut f64, looping: *mut u8, start: *mut f64, end: *mut f64) -> i32 {
    unsafe {
        let (m, rate) = music(context);
        tell(playing, m.playing as u8);
        tell(changed, 0);
        tell(sample, (m.time * rate).round());
        tell(looping, 0);
        tell(start, 0.0);
        tell(end, 0.0);
    }
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C-unwind" fn tell_playing_or_recording(context: *mut c_void, playing: *mut u8, recording: *mut u8, changed: *mut u8, sample: *mut f64, looping: *mut u8, start: *mut f64, end: *mut f64) -> i32 {
    unsafe {
        tell(recording, 0);
        tell_playing(context, playing, changed, sample, looping, start, end)
    }
}

unsafe extern "C-unwind" fn supply_input(
    context: NonNull<c_void>,
    _: NonNull<AudioUnitRenderActionFlags>,
    _: NonNull<AudioTimeStamp>,
    _: u32,
    frames: u32,
    out: *mut AudioBufferList,
) -> i32 {
    unsafe {
        let input = context.cast::<[[f32; MAX_BLOCK]; 2]>().as_ref();
        let list = &mut *out.cast::<StereoList>();
        let n = (frames as usize).min(MAX_BLOCK);
        for (b, src) in list.buffers.iter_mut().zip(input).take(list.count as usize) {
            // A plugin may pass no buffer, meaning "point me at yours".
            if b.mData.is_null() {
                b.mData = src.as_ptr().cast_mut().cast();
            } else {
                std::ptr::copy_nonoverlapping(src.as_ptr(), b.mData.cast(), n);
            }
        }
    }
    0
}

impl Effect for AudioUnitPlugin {
    fn latency(&self) -> u32 {
        self.latency.load(Relaxed)
    }

    fn prepare(&self, rate: f64) -> Result<()> {
        let mut audio = self.audio.lock().unwrap();
        if self.instrument {
            fade_out(&mut *audio, |a| &mut a.held, |a, l, r, notes| self.run(a, l, r, Moment::default(), notes))?;
        }
        audio.position = 0.0;
        if audio.rate != rate {
            unsafe { AudioUnitUninitialize(self.unit) };
            let format = AudioStreamBasicDescription {
                mSampleRate: rate,
                mFormatID: kAudioFormatLinearPCM,
                mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked | kAudioFormatFlagIsNonInterleaved,
                mBytesPerPacket: 4,
                mFramesPerPacket: 1,
                mBytesPerFrame: 4,
                mChannelsPerFrame: 2,
                mBitsPerChannel: 32,
                mReserved: 0,
            };
            if !self.instrument {
                self.set(kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, &format)?;
            }
            self.set(kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, &format)?;
            check("starting the plugin", unsafe { AudioUnitInitialize(self.unit) })?;
            audio.rate = rate;
        }
        check("clearing the plugin", unsafe { AudioUnitReset(self.unit, kAudioUnitScope_Global, 0) })?;
        let mut seconds = 0f64;
        if self.get(kAudioUnitProperty_Latency, &mut seconds).is_ok() {
            self.latency.store((seconds * rate).round() as u32, Relaxed);
        }
        Ok(())
    }

    fn state(&self) -> Result<Vec<u8>> {
        let mut list: *const CFPropertyList = null();
        self.get(kAudioUnitProperty_ClassInfo, &mut list)?;
        let list = NonNull::new(list.cast_mut()).ok_or_else(|| anyhow::anyhow!("the plugin gave no settings"))?;
        unsafe {
            let list: CFRetained<CFPropertyList> = CFRetained::from_raw(list);
            let format = CFPropertyListFormat::BinaryFormat_v1_0;
            let data = CFPropertyListCreateData(None, Some(&list), format, 0, null_mut());
            Ok(data.ok_or_else(|| anyhow::anyhow!("the plugin's settings can't be stored"))?.to_vec())
        }
    }

    fn restore(&self, state: &[u8]) -> Result<()> {
        unsafe {
            let data = CFData::from_bytes(state);
            let list = CFPropertyListCreateWithData(None, Some(&data), 0, null_mut(), null_mut());
            let list = list.ok_or_else(|| anyhow::anyhow!("the stored settings are damaged"))?;
            let list: *const CFPropertyList = &*list;
            self.set(kAudioUnitProperty_ClassInfo, kAudioUnitScope_Global, &list)?;
            self.look_again();
        }
        Ok(())
    }

    fn parameters(&self) -> Vec<Parameter> {
        self.ranges.iter().map(|(id, name, low, high)| {
            let mut now = *low;
            // SAFETY: only writes the number.
            unsafe { AudioUnitGetParameter(self.unit, *id, kAudioUnitScope_Global, 0, NonNull::from(&mut now)) };
            Parameter { id: *id, name: name.clone(), start: ((now - low) / (high - low)).clamp(0.0, 1.0) }
        }).collect()
    }

    fn turn(&self, id: u32, value: f32) {
        if let Some((_, _, low, high)) = self.ranges.iter().find(|r| r.0 == id) {
            // SAFETY: Audio Units take this on the thread of the sound.
            unsafe { AudioUnitSetParameter(self.unit, id, kAudioUnitScope_Global, 0, low + value * (high - low), 0) };
            self.turned.store(true, Relaxed);
        }
    }

    fn idle(&self) {
        if self.view.borrow().is_some() && self.turned.swap(false, Relaxed) {
            self.look_again();
        }
    }

    fn touched(&self) -> bool {
        true // Audio Units don't say; the settings have to be compared
    }

    fn open(&self, parent: *mut c_void) -> Result<()> {
        // SAFETY: the host passes its window's content.
        let parent = unsafe { &*parent.cast::<NSView>() };
        let view = self.custom_view().or_else(|| self.generic_view());
        let view = view.ok_or_else(|| anyhow::anyhow!("the plugin has no window"))?;
        // Some leave their size to whoever asks.
        let size = view.frame().size;
        if size.width < 50.0 || size.height < 50.0 {
            let fit = view.fittingSize();
            view.setFrameSize(NSSize::new(size.width.max(fit.width).max(400.0), size.height.max(fit.height).max(240.0)));
        }
        // It sets the size of the window, never the other way round.
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewNotSizable);
        parent.addSubview(&view);
        *self.view.borrow_mut() = Some(view);
        Ok(())
    }

    fn close(&self) {
        if let Some(v) = self.view.borrow_mut().take() {
            v.removeFromSuperview();
        }
    }

    fn size(&self) -> Option<(f64, f64)> {
        self.view.borrow().as_ref().map(|v| (v.frame().size.width, v.frame().size.height))
    }

    fn process(&self, left: &mut [f32], right: &mut [f32], at: Moment, notes: &[Strike]) -> Result<()> {
        self.run(&mut self.audio.lock().unwrap(), left, right, at, notes)
    }
}

impl AudioUnitPlugin {
    fn run(&self, audio: &mut Audio, left: &mut [f32], right: &mut [f32], mut at: Moment, notes: &[Strike]) -> Result<()> {
        audio.held.notes(notes);
        let mut done = 0;
        for (l, r) in left.chunks_mut(MAX_BLOCK).zip(right.chunks_mut(MAX_BLOCK)) {
            let n = l.len();
            *self.music.lock().unwrap() = (at, audio.rate);
            audio.input[0][..n].copy_from_slice(l);
            audio.input[1][..n].copy_from_slice(r);
            let buffer = |s: &mut [f32]| AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: (n * 4) as u32,
                mData: s.as_mut_ptr().cast(),
            };
            let mut list = StereoList { count: 2, buffers: [buffer(l), buffer(r)] };
            for s in notes_in(notes, done, n) {
                // Of a wheel, MIDI wants the lower half first.
                let (what, a, b) = match s.velocity {
                    v if s.key >= 128 => (0xE0, v, s.key & 127),
                    0 => (0x80, s.key, 0),
                    v => (0x90, s.key, v),
                };
                check("playing a note", unsafe { MusicDeviceMIDIEvent(self.unit, what, a as u32, b as u32, s.frame) })?;
            }
            done += n;
            let mut time: AudioTimeStamp = unsafe { std::mem::zeroed() };
            time.mSampleTime = audio.position;
            time.mFlags = AudioTimeStampFlags::SampleTimeValid;
            let mut flags = AudioUnitRenderActionFlags(0);
            check("processing", unsafe {
                AudioUnitRender(self.unit, &mut flags, NonNull::from(&mut time), 0, n as u32, NonNull::from(&mut list).cast())
            })?;
            // The plugin is allowed to answer in its own buffers instead of ours.
            for (b, dst) in list.buffers.iter().zip([&mut *l, &mut *r]) {
                if b.mData.cast::<f32>() != dst.as_mut_ptr() {
                    unsafe { std::ptr::copy(b.mData.cast::<f32>(), dst.as_mut_ptr(), n) };
                }
            }
            audio.held.sound(l, r);
            audio.position += n as f64;
            at = at.later(n as f64 / audio.rate);
        }
        Ok(())
    }
}

impl Drop for AudioUnitPlugin {
    fn drop(&mut self) {
        self.close();
        unsafe {
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_are_told_the_beat() {
        let mut m = Moment { playing: true, time: 2.0, tempo: 90.0, quarters: 10.25, bar: 9.0, ..Moment::default() };
        (m.meter.beats, m.meter.unit) = (3, 4);
        let music = Mutex::new((m, 48_000.0));
        let to = (&raw const music).cast_mut().cast();
        let (mut beat, mut tempo, mut next, mut beats, mut unit, mut bar) = (0.0, 0.0, 0, 0.0, 0, 0.0);
        let (mut playing, mut sample) = (0, 0.0);
        unsafe {
            tell_beat(to, &mut beat, &mut tempo);
            tell_bar(to, &mut next, &mut beats, &mut unit, &mut bar);
            tell_playing(to, &mut playing, null_mut(), &mut sample, null_mut(), null_mut(), null_mut());
        }
        assert_eq!((beat, tempo, next, beats, unit, bar), (10.25, 90.0, 24_000, 3.0, 4, 9.0));
        assert_eq!((playing, sample), (1, 96_000.0));
    }
}
