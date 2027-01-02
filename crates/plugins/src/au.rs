// SPDX-License-Identifier: GPL-3.0-or-later
//! The Audio Unit side: one factory for all effects, which the subtype tells apart.

use std::ffi::c_void;
use std::mem::{size_of, transmute, zeroed};
use std::ptr::{NonNull, null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mc1::{About, Unit};
use objc2_audio_toolbox::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::*;

use crate::face::{Hands, Touch};
use crate::window::view;
use crate::{BLOCK, Core, Engine, MAKER_LETTERS, letters, read, tail};

const EFFECT: u32 = u32::from_be_bytes(*b"aufx");
type OSStatus = i32;
const BAD: OSStatus = -50;
/// Ours alone: what the window shares with the sound.
const CORE: u32 = 64_301;
type Done = Result<(), OSStatus>;
type Listener = unsafe extern "C-unwind" fn(NonNull<c_void>, AudioUnit, u32, u32, u32);
type Render = unsafe extern "C-unwind" fn(NonNull<c_void>, NonNull<AudioUnitRenderActionFlags>, NonNull<AudioTimeStamp>, u32, u32, *mut AudioBufferList) -> OSStatus;

/// Where an input gets its sound from.
#[derive(Clone, Copy)]
enum Source {
    Nothing,
    Callback(Render, *mut c_void),
    Other(AudioUnit, u32),
}

/// Two channels at most, so there is always room for both buffers.
#[repr(C)]
struct Two {
    count: u32,
    of: [AudioBuffer; 2],
}

#[repr(C)]
struct Au {
    /// Hosts know this by its address, so it has to be first.
    interface: AudioComponentPlugInInterface,
    unit: AudioUnit,
    core: Arc<Core>,
    /// Hosts change the setup only while no sound goes through.
    engine: Engine,
    ready: bool,
    rates: [f64; 3],
    /// Of the input, of the sound it listens to, and of the output.
    channels: [u32; 3],
    sources: [Source; 2],
    most: u32,
    buffers: [Vec<f32>; 2],
    spare: Vec<f32>,
    presets: Vec<AUPreset>,
    preset: (i32, CFRetained<CFString>),
    host: HostCallbackInfo,
    error: AtomicI32,
    listeners: Mutex<Vec<(u32, Listener, usize)>>,
    watchers: Mutex<Vec<(Render, usize)>>,
    /// Somebody watches the sound go through, so the list has to be looked at.
    watched: AtomicBool,
}

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// For whoever asked, who has to let go of it.
fn given(text: &str) -> *const CFString {
    CFRetained::into_raw(CFString::from_str(text)).as_ptr()
}

/// The class in our file that makes the view.
static VIEWS: std::sync::OnceLock<&str> = std::sync::OnceLock::new();

/// Makes one. `views` is the class of the file that makes its view.
///
/// # Safety
/// `what` has to be the description the system gives to a factory.
pub unsafe fn audio_unit(what: *const c_void, views: &'static str) -> *mut c_void {
    let _ = VIEWS.set(views);
    NonNull::new(what.cast_mut()).map_or(null_mut(), |w| unsafe { new(w.cast()) }.cast())
}

unsafe fn new(what: NonNull<AudioComponentDescription>) -> *mut AudioComponentPlugInInterface {
    let sub = unsafe { what.as_ref() }.componentSubType.to_be_bytes();
    let Some(about) = mc1::all().find(|a| letters(a) == sub) else { return null_mut() };
    let core = Core::new(about);
    let presets = about.presets.iter().enumerate().map(|(n, p)| AUPreset { presetNumber: n as i32, presetName: given(p.0) }).collect();
    let au = Au {
        interface: AudioComponentPlugInInterface { Open: open, Close: close, Lookup: lookup, reserved: null_mut() },
        unit: null_mut(),
        engine: Engine::new(&core, 44_100.0),
        core,
        ready: false,
        rates: [44_100.0; 3],
        channels: [2; 3],
        sources: [Source::Nothing; 2],
        most: 1_156,
        buffers: [Vec::new(), Vec::new()],
        spare: Vec::new(),
        presets,
        preset: (-1, CFString::from_str("Untitled")),
        host: unsafe { zeroed() },
        error: AtomicI32::new(0),
        listeners: Mutex::default(),
        watchers: Mutex::default(),
        watched: AtomicBool::new(false),
    };
    Box::into_raw(Box::new(au)).cast()
}

unsafe fn put<T>(to: *mut c_void, v: T) {
    unsafe { to.cast::<T>().write_unaligned(v) }
}

/// A change within a block, which our bindings don't have. The last four are an offset and a value, or a ramp.
#[repr(C)]
struct Event {
    scope: u32,
    element: u32,
    parameter: u32,
    kind: u32,
    more: [u32; 4],
}

unsafe fn me<'a>(this: NonNull<c_void>) -> &'a mut Au {
    unsafe { this.cast().as_mut() }
}

const fn status(r: Done) -> OSStatus {
    match r {
        Ok(()) => 0,
        Err(e) => e,
    }
}

unsafe extern "C-unwind" fn open(this: NonNull<c_void>, unit: AudioComponentInstance) -> OSStatus {
    unsafe { me(this) }.unit = unit;
    0
}

unsafe extern "C-unwind" fn close(this: NonNull<c_void>) -> OSStatus {
    let au = unsafe { Box::from_raw(this.cast::<Au>().as_ptr()) };
    for p in &au.presets {
        if let Some(name) = NonNull::new(p.presetName.cast_mut()) { drop(unsafe { CFRetained::from_raw(name) }) }
    }
    0
}

/// Hosts call these with the arguments that belong to the number, not with a variable list.
unsafe extern "C-unwind" fn lookup(which: i16) -> AudioComponentMethod {
    let f: *const () = match which as u32 {
        kAudioUnitInitializeSelect => initialize as _,
        kAudioUnitUninitializeSelect => uninitialize as _,
        kAudioUnitGetPropertyInfoSelect => property_info as _,
        kAudioUnitGetPropertySelect => get_property as _,
        kAudioUnitSetPropertySelect => set_property as _,
        kAudioUnitAddPropertyListenerSelect => add_listener as _,
        kAudioUnitRemovePropertyListenerSelect => remove_listener as _,
        kAudioUnitRemovePropertyListenerWithUserDataSelect => remove_listener_with as _,
        kAudioUnitAddRenderNotifySelect => add_watcher as _,
        kAudioUnitRemoveRenderNotifySelect => remove_watcher as _,
        kAudioUnitGetParameterSelect => get_parameter as _,
        kAudioUnitSetParameterSelect => set_parameter as _,
        kAudioUnitScheduleParametersSelect => schedule as _,
        kAudioUnitRenderSelect => render as _,
        kAudioUnitResetSelect => reset as _,
        _ => return None,
    };
    unsafe { transmute::<*const (), AudioComponentMethod>(f) }
}

impl Au {
    fn about(&self) -> &'static About {
        self.core.about
    }

    fn inputs(&self) -> u32 {
        if self.about().keyed.is_some() { 2 } else { 1 }
    }

    /// Which of the formats an address means.
    fn place(&self, scope: u32, element: u32) -> Result<usize, OSStatus> {
        match scope {
            kAudioUnitScope_Input if element < self.inputs() => Ok(element as usize),
            kAudioUnitScope_Output if element == 0 => Ok(2),
            kAudioUnitScope_Global if element == 0 => Ok(2),
            kAudioUnitScope_Input | kAudioUnitScope_Output | kAudioUnitScope_Global => Err(kAudioUnitErr_InvalidElement),
            _ => Err(kAudioUnitErr_InvalidScope),
        }
    }

    fn format(&self, n: usize) -> AudioStreamBasicDescription {
        AudioStreamBasicDescription {
            mSampleRate: self.rates[n],
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagsNativeFloatPacked | kAudioFormatFlagIsNonInterleaved,
            mBytesPerPacket: 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4,
            mChannelsPerFrame: self.channels[n],
            mBitsPerChannel: 32,
            mReserved: 0,
        }
    }

    fn set_rate(&mut self, n: usize, rate: f64) -> Done {
        if !(1_000.0..=768_000.0).contains(&rate) { return Err(kAudioUnitErr_FormatNotSupported) }
        let new = self.rates[n] != rate;
        self.rates[n] = rate;
        if n == 2 && new {
            self.engine = Engine::new(&self.core, rate as f32);
            self.tell(kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0);
        }
        Ok(())
    }

    fn tell(&self, id: u32, scope: u32, element: u32) {
        let of: Vec<_> = hold(&self.listeners).iter().filter(|l| l.0 == id).copied().collect();
        for (_, f, with) in of {
            // SAFETY: as it was given to us; who listens may be told nothing but null.
            unsafe { transmute::<Listener, unsafe extern "C-unwind" fn(*mut c_void, AudioUnit, u32, u32, u32)>(f)(with as *mut c_void, self.unit, id, scope, element) };
        }
    }

    /// How large a property is, and if it can be changed.
    fn size(&self, id: u32, scope: u32, element: u32) -> Result<(usize, bool), OSStatus> {
        let global = || if scope == kAudioUnitScope_Global { Ok(()) } else { Err(kAudioUnitErr_InvalidScope) };
        let choice = || self.about().params.get(element as usize).is_some_and(|p| matches!(p.unit, Unit::Choice(_)));
        Ok(match id {
            kAudioUnitProperty_ParameterList => (if scope == kAudioUnitScope_Global { self.about().params.len() * 4 } else { 0 }, false),
            kAudioUnitProperty_StreamFormat => (size_of::<AudioStreamBasicDescription>(), self.place(scope, element).map(|_| true)?),
            kAudioUnitProperty_SampleRate => (8, self.place(scope, element).map(|_| true)?),
            kAudioUnitProperty_ElementCount => (4, false),
            kAudioUnitProperty_MakeConnection | kAudioUnitProperty_SetRenderCallback => {
                if scope != kAudioUnitScope_Input { return Err(kAudioUnitErr_InvalidScope) }
                self.place(scope, element)?;
                (if id == kAudioUnitProperty_MakeConnection { size_of::<AudioUnitConnection>() } else { size_of::<AURenderCallbackStruct>() }, true)
            }
            kAudioUnitProperty_ElementName if scope == kAudioUnitScope_Input || scope == kAudioUnitScope_Output => (8, self.place(scope, element).map(|_| false)?),
            _ => {
                global()?;
                match id {
                    kAudioUnitProperty_ClassInfo => (8, true),
                    kAudioUnitProperty_ParameterInfo => {
                        if element as usize >= self.about().params.len() { return Err(kAudioUnitErr_InvalidElement) }
                        (size_of::<AudioUnitParameterInfo>(), false)
                    }
                    kAudioUnitProperty_ParameterValueStrings if choice() => (8, false),
                    kAudioUnitProperty_ParameterStringFromValue => (size_of::<AudioUnitParameterStringFromValue>(), false),
                    kAudioUnitProperty_ParameterValueFromString => (size_of::<AudioUnitParameterValueFromString>(), false),
                    kAudioUnitProperty_Latency | kAudioUnitProperty_TailTime => (8, false),
                    kAudioUnitProperty_SupportedNumChannels => (3 * size_of::<AUChannelInfo>(), false),
                    kAudioUnitProperty_MaximumFramesPerSlice | kAudioUnitProperty_BypassEffect => (4, true),
                    kAudioUnitProperty_LastRenderError => (4, false),
                    kAudioUnitProperty_FactoryPresets if !self.presets.is_empty() => (8, false),
                    kAudioUnitProperty_PresentPreset => (size_of::<AUPreset>(), true),
                    kAudioUnitProperty_HostCallbacks => (size_of::<HostCallbackInfo>(), true),
                    kAudioUnitProperty_CocoaUI => (size_of::<AudioUnitCocoaViewInfo>(), false),
                    CORE => (8, false),
                    _ => return Err(kAudioUnitErr_InvalidProperty),
                }
            }
        })
    }

    /// `to` has room for what `size` said.
    unsafe fn get(&self, id: u32, scope: u32, element: u32, to: *mut c_void) -> Done {
        macro_rules! give { ($v:expr) => { unsafe { put(to, $v) } } }
        match id {
            kAudioUnitProperty_ParameterList => if scope == kAudioUnitScope_Global {
                for n in 0..self.about().params.len() { unsafe { to.cast::<u32>().add(n).write_unaligned(n as u32) } }
            },
            kAudioUnitProperty_ParameterInfo => give!(self.parameter(element as usize)),
            kAudioUnitProperty_StreamFormat => give!(self.format(self.place(scope, element)?)),
            kAudioUnitProperty_SampleRate => give!(self.rates[self.place(scope, element)?]),
            kAudioUnitProperty_ElementCount => give!(match scope {
                kAudioUnitScope_Input => self.inputs(),
                kAudioUnitScope_Global | kAudioUnitScope_Output => 1,
                kAudioUnitScope_Group | kAudioUnitScope_Part => 0,
                _ => return Err(kAudioUnitErr_InvalidScope),
            }),
            kAudioUnitProperty_ElementName => give!(given(match (scope, element) { (kAudioUnitScope_Input, 0) => "Input", (kAudioUnitScope_Input, _) => "Listens to", _ => "Output" })),
            kAudioUnitProperty_Latency => give!(self.engine.latency() as f64 / self.rates[2]),
            kAudioUnitProperty_TailTime => give!(tail(self.about())),
            kAudioUnitProperty_SupportedNumChannels => give!([(1i16, 1i16), (1, 2), (2, 2)].map(|(i, o)| AUChannelInfo { inChannels: i, outChannels: o })),
            kAudioUnitProperty_MaximumFramesPerSlice => give!(self.most),
            kAudioUnitProperty_BypassEffect => give!(u32::from(self.core.bypass())),
            kAudioUnitProperty_LastRenderError => give!(self.error.swap(0, Relaxed)),
            kAudioUnitProperty_HostCallbacks => give!(self.host),
            kAudioUnitProperty_PresentPreset => give!(AUPreset { presetNumber: self.preset.0, presetName: CFRetained::into_raw(self.preset.1.clone()).as_ptr() }),
            kAudioUnitProperty_FactoryPresets => {
                let mut all: Vec<*const c_void> = self.presets.iter().map(|p| std::ptr::from_ref(p).cast()).collect();
                let all = unsafe { CFArray::new(None, all.as_mut_ptr(), all.len() as isize, null()) }.ok_or(BAD)?;
                give!(CFRetained::into_raw(all).as_ptr());
            }
            kAudioUnitProperty_ParameterValueStrings => {
                let Some(mc1::Param { unit: Unit::Choice(of), .. }) = self.about().params.get(element as usize) else { return Err(kAudioUnitErr_InvalidProperty) };
                let all: Vec<_> = of.iter().map(|t| CFString::from_str(t)).collect();
                give!(CFRetained::into_raw(CFArray::from_retained_objects(&all)).as_ptr());
            }
            kAudioUnitProperty_ParameterStringFromValue => unsafe {
                let ask = to.cast::<AudioUnitParameterStringFromValue>();
                let n = (*ask).inParamID;
                let p = self.about().params.get(n as usize).ok_or(kAudioUnitErr_InvalidParameter)?;
                let v = (*ask).inValue.as_ptr();
                (*ask).outString = given(&p.unit.show(if v.is_null() { self.core.get(n as usize) } else { *v }));
            },
            kAudioUnitProperty_ParameterValueFromString => unsafe {
                let ask = to.cast::<AudioUnitParameterValueFromString>();
                let p = self.about().params.get((*ask).inParamID as usize).ok_or(kAudioUnitErr_InvalidParameter)?;
                let text = (*ask).inString.as_ref().to_string();
                (*ask).outValue = read(p.unit, &text).ok_or(kAudioUnitErr_InvalidPropertyValue)?.clamp(p.low, p.high);
            },
            CORE => give!(Arc::into_raw(self.core.clone())),
            kAudioUnitProperty_CocoaUI => give!(ui().ok_or(kAudioUnitErr_InvalidProperty)?),
            kAudioUnitProperty_ClassInfo => give!(CFRetained::into_raw(self.save()?).as_ptr()),
            _ => return Err(kAudioUnitErr_InvalidProperty),
        }
        Ok(())
    }

    fn parameter(&self, n: usize) -> AudioUnitParameterInfo {
        let mut i: AudioUnitParameterInfo = unsafe { zeroed() };
        let Some(p) = self.about().params.get(n) else { return i };
        for (to, b) in i.name.iter_mut().take(51).zip(p.name.bytes()) { *to = b as _ }
        (i.cfNameString, i.minValue, i.maxValue, i.defaultValue) = (given(p.name), p.low, p.high, p.normal);
        use AudioUnitParameterOptions as O;
        i.flags = O::Flag_IsReadable | O::Flag_IsWritable | O::Flag_HasCFNameString | O::Flag_CFNameRelease;
        if !p.even() { i.flags |= O::Flag_DisplayLogarithmic }
        if matches!(p.unit, Unit::Choice(_)) { i.flags |= O::Flag_ValuesHaveStrings }
        i.unit = match p.unit {
            Unit::Choice(_) => AudioUnitParameterUnit::Indexed,
            Unit::Db => AudioUnitParameterUnit::Decibels,
            Unit::Hz => AudioUnitParameterUnit::Hertz,
            Unit::Ms => AudioUnitParameterUnit::Milliseconds,
            Unit::Percent => AudioUnitParameterUnit::Percent,
            Unit::Seconds => AudioUnitParameterUnit::Seconds,
            Unit::Semitones => AudioUnitParameterUnit::RelativeSemiTones,
            Unit::File => AudioUnitParameterUnit::Indexed,
            Unit::Ratio => AudioUnitParameterUnit::Ratio,
            Unit::Plain | Unit::Lufs | Unit::PerMinute => AudioUnitParameterUnit::Generic,
        };
        i
    }

    /// The dictionary in which hosts keep a unit's settings.
    fn save(&self) -> Result<CFRetained<CFDictionary<CFString, CFType>>, OSStatus> {
        let number = |n: u32| CFNumber::new_i32(n as i32);
        let data = CFData::from_bytes(&self.core.save());
        let (version, kind, sub, maker) = (number(0), number(EFFECT), number(u32::from_be_bytes(letters(self.about()))), number(u32::from_be_bytes(MAKER_LETTERS)));
        let keys = ["version", "type", "subtype", "manufacturer", "data", "name"].map(CFString::from_static_str);
        let values: [&CFType; 6] = [&version, &kind, &sub, &maker, &data, &self.preset.1];
        let keys: Vec<&CFString> = keys.iter().map(|k| &**k).collect();
        Ok(CFDictionary::from_slices(&keys, &values))
    }

    fn load(&mut self, from: &CFDictionary) -> Done {
        // SAFETY: keys of these dictionaries are texts, and every value of them is an object.
        let from = unsafe { from.cast_unchecked::<CFString, CFType>() };
        let get = |k: &'static str| from.get(&CFString::from_static_str(k));
        let sub = get("subtype").and_then(|v| v.downcast::<CFNumber>().ok()).and_then(|n| n.as_i32());
        if sub.is_some_and(|s| (s as u32).to_be_bytes() != letters(self.about())) { return Err(kAudioUnitErr_InvalidPropertyValue) }
        let data = get("data").and_then(|v| v.downcast::<CFData>().ok()).ok_or(kAudioUnitErr_InvalidPropertyValue)?;
        if !self.core.load(&data.to_vec()) { return Err(kAudioUnitErr_InvalidPropertyValue) }
        if let Some(name) = get("name").and_then(|v| v.downcast::<CFString>().ok()) { self.preset = (-1, name) }
        self.tell(kAudioUnitProperty_PresentPreset, kAudioUnitScope_Global, 0);
        Ok(())
    }

    unsafe fn set(&mut self, id: u32, scope: u32, element: u32, from: *const c_void, size: u32) -> Done {
        macro_rules! take { ($t:ty) => { { if (size as usize) < size_of::<$t>() || from.is_null() { return Err(kAudioUnitErr_InvalidPropertyValue) } unsafe { from.cast::<$t>().read_unaligned() } } } }
        if !self.size(id, scope, element)?.1 { return Err(kAudioUnitErr_PropertyNotWritable) }
        match id {
            kAudioUnitProperty_StreamFormat => {
                let (n, f) = (self.place(scope, element)?, take!(AudioStreamBasicDescription));
                if self.ready { return Err(kAudioUnitErr_Initialized) }
                let split = f.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0 || f.mChannelsPerFrame == 1;
                let float = f.mFormatID == kAudioFormatLinearPCM && f.mBitsPerChannel == 32 && f.mFormatFlags & kAudioFormatFlagIsFloat != 0 && f.mFormatFlags & kAudioFormatFlagIsBigEndian == 0;
                if !split || !float || !(1..=2).contains(&f.mChannelsPerFrame) { return Err(kAudioUnitErr_FormatNotSupported) }
                self.set_rate(n, f.mSampleRate)?;
                self.channels[n] = f.mChannelsPerFrame;
            }
            kAudioUnitProperty_SampleRate => {
                let (n, rate) = (self.place(scope, element)?, take!(f64));
                if self.ready { return Err(kAudioUnitErr_Initialized) }
                self.set_rate(n, rate)?;
            }
            kAudioUnitProperty_MakeConnection => {
                let c = take!(AudioUnitConnection);
                let n = self.place(scope, c.destInputNumber)?;
                self.sources[n] = if c.sourceAudioUnit.is_null() { Source::Nothing } else { Source::Other(c.sourceAudioUnit, c.sourceOutputNumber) };
            }
            kAudioUnitProperty_SetRenderCallback => {
                let (n, c) = (self.place(scope, element)?, take!(AURenderCallbackStruct));
                // SAFETY: what comes with a callback may be null, which our type for it can't say.
                self.sources[n] = c.inputProc.map_or(Source::Nothing, |f| Source::Callback(f, c.inputProcRefCon));
            }
            kAudioUnitProperty_MaximumFramesPerSlice => {
                let most = take!(u32);
                if self.ready && most != self.most { return Err(kAudioUnitErr_Initialized) }
                self.most = most;
            }
            kAudioUnitProperty_BypassEffect => self.core.set_bypass(take!(u32) != 0),
            kAudioUnitProperty_HostCallbacks => unsafe {
                // Older hosts know only the first ones.
                let mut all: HostCallbackInfo = zeroed();
                let n = (size as usize).min(size_of::<HostCallbackInfo>());
                if !from.is_null() { std::ptr::copy_nonoverlapping(from.cast::<u8>(), (&raw mut all).cast(), n) }
                self.host = all;
            },
            kAudioUnitProperty_PresentPreset => {
                let p = take!(AUPreset);
                if let Ok(n) = usize::try_from(p.presetNumber) {
                    let name = self.about().presets.get(n).ok_or(kAudioUnitErr_InvalidPropertyValue)?.0;
                    self.about().preset(n).into_iter().enumerate().for_each(|(i, v)| self.core.set(i, v));
                    self.preset = (p.presetNumber, CFString::from_str(name));
                } else {
                    let name = NonNull::new(p.presetName.cast_mut()).ok_or(kAudioUnitErr_InvalidPropertyValue)?;
                    self.preset = (p.presetNumber, unsafe { CFRetained::retain(name) });
                }
            }
            kAudioUnitProperty_ClassInfo => {
                let d = take!(*const CFDictionary);
                let d = unsafe { d.as_ref() }.ok_or(kAudioUnitErr_InvalidPropertyValue)?;
                self.load(d)?;
            }
            _ => return Err(kAudioUnitErr_InvalidProperty),
        }
        self.tell(id, scope, element);
        Ok(())
    }

    fn start(&mut self) -> Done {
        let fits = matches!((self.channels[0], self.channels[2]), (1, 1 | 2) | (2, 2));
        let keyed = self.inputs() == 2 && !matches!(self.sources[1], Source::Nothing);
        if !fits || self.rates[0] != self.rates[2] || keyed && self.rates[1] != self.rates[2] { return Err(kAudioUnitErr_FormatNotSupported) }
        self.engine = Engine::new(&self.core, self.rates[2] as f32);
        self.buffers.iter_mut().for_each(|b| *b = vec![0.0; self.most as usize * 2]);
        self.spare = vec![0.0; self.most as usize * 2];
        self.ready = true;
        Ok(())
    }

    /// Sound of an input, as the addresses of left and right.
    unsafe fn pull(&mut self, n: usize, time: NonNull<AudioTimeStamp>, frames: u32) -> Result<Option<[*const f32; 2]>, OSStatus> {
        let (count, bytes) = (self.channels[n], frames * 4);
        let all = self.buffers[n].as_mut_ptr();
        let one = |c: u32| AudioBuffer { mNumberChannels: 1, mDataByteSize: bytes, mData: unsafe { all.add((c * frames) as usize) }.cast() };
        let mut list = Two { count, of: [one(0), one(1)] };
        let to = NonNull::from(&mut list).cast::<AudioBufferList>();
        let mut flags = AudioUnitRenderActionFlags(0);
        let r = match self.sources[n] {
            Source::Nothing => return Ok(None),
            // SAFETY: as it was given to us; its own value may be null.
            Source::Callback(f, with) => unsafe {
                let f: unsafe extern "C-unwind" fn(*mut c_void, NonNull<AudioUnitRenderActionFlags>, NonNull<AudioTimeStamp>, u32, u32, *mut AudioBufferList) -> OSStatus = transmute(f);
                f(with, NonNull::from(&mut flags), time, n as u32, frames, to.as_ptr())
            },
            Source::Other(unit, output) => unsafe { AudioUnitRender(unit, &raw mut flags, time, output, frames, to) },
        };
        if r != 0 { return Err(r) }
        let (l, r) = (list.of[0].mData.cast::<f32>().cast_const(), list.of[count as usize - 1].mData.cast::<f32>().cast_const());
        Ok((!l.is_null() && !r.is_null()).then_some([l, r]))
    }

    /// Where the song is, if it plays.
    fn song(&self) -> Option<i64> {
        let (mut playing, mut changed, mut cycling, mut at, mut from, mut to) = (0u8, 0u8, 0u8, 0.0f64, 0.0f64, 0.0f64);
        let f = self.host.transportStateProc?;
        let r = unsafe { f(self.host.hostUserData, &raw mut playing, &raw mut changed, &raw mut at, &raw mut cycling, &raw mut from, &raw mut to) };
        (r == 0 && playing != 0).then_some(at as i64)
    }

    unsafe fn render(&mut self, time: NonNull<AudioTimeStamp>, frames: u32, list: *mut AudioBufferList) -> Done {
        let count = unsafe { (*list).mNumberBuffers } as usize;
        if count != self.channels[2] as usize { return Err(BAD) }
        let bufs = unsafe { std::slice::from_raw_parts_mut((&raw mut (*list).mBuffers).cast::<AudioBuffer>(), count) };
        for (c, b) in bufs.iter_mut().enumerate() {
            if b.mData.is_null() { b.mData = unsafe { self.spare.as_mut_ptr().add(c * self.most as usize) }.cast() } else if b.mDataByteSize < frames * 4 { return Err(BAD) }
            b.mDataByteSize = frames * 4;
        }
        let input = unsafe { self.pull(0, time, frames)? }.ok_or(kAudioUnitErr_NoConnection)?;
        let key = if self.inputs() == 2 { unsafe { self.pull(1, time, frames) }.unwrap_or(None) } else { None };
        let song = self.song();
        let mut at = 0;
        while at < frames as usize {
            let n = (frames as usize - at).min(BLOCK);
            for (from, to) in [(Some(input), &mut self.engine.sound), (key, &mut self.engine.key)] {
                let Some(from) = from else { continue };
                for (i, f) in to.as_chunks_mut::<2>().0.iter_mut().take(n).enumerate() { *f = unsafe { [*from[0].add(at + i), *from[1].add(at + i)] } }
            }
            self.engine.run(n, key.is_some(), song.map(|s| s + at as i64));
            for (i, f) in self.engine.sound.as_chunks::<2>().0.iter().take(n).enumerate() {
                let to = |c: usize| unsafe { bufs[c].mData.cast::<f32>().add(at + i) };
                if count == 1 { unsafe { *to(0) = (f[0] + f[1]) * 0.5 } } else { unsafe { (*to(0), *to(1)) = (f[0], f[1]) } }
            }
            at += n;
        }
        Ok(())
    }

    /// Calls everyone who watches. They may come or go meanwhile.
    unsafe fn watch(&self, flags: AudioUnitRenderActionFlags, time: NonNull<AudioTimeStamp>, frames: u32, list: *mut AudioBufferList) {
        if !self.watched.load(Relaxed) { return }
        let mut of = [None; 16];
        if let Ok(all) = self.watchers.try_lock() { all.iter().zip(&mut of).for_each(|(w, to)| *to = Some(*w)) }
        for (f, with) in of.into_iter().flatten() {
            let mut flags = flags;
            // SAFETY: as it was given to us; its own value may be null.
            unsafe {
                let f: unsafe extern "C-unwind" fn(*mut c_void, NonNull<AudioUnitRenderActionFlags>, NonNull<AudioTimeStamp>, u32, u32, *mut AudioBufferList) -> OSStatus = transmute(f);
                f(with as *mut c_void, NonNull::from(&mut flags), time, 0, frames, list);
            }
        }
    }
}

unsafe extern "C-unwind" fn initialize(this: NonNull<c_void>) -> OSStatus {
    let au = unsafe { me(this) };
    if au.ready { 0 } else { status(au.start()) }
}

unsafe extern "C-unwind" fn uninitialize(this: NonNull<c_void>) -> OSStatus {
    unsafe { me(this) }.ready = false;
    0
}

unsafe extern "C-unwind" fn property_info(this: NonNull<c_void>, id: u32, scope: u32, element: u32, size: *mut u32, writable: *mut u8) -> OSStatus {
    status(unsafe { me(this) }.size(id, scope, element).map(|(s, w)| unsafe {
        if !size.is_null() { *size = s as u32 }
        if !writable.is_null() { *writable = w.into() }
    }))
}

unsafe extern "C-unwind" fn get_property(this: NonNull<c_void>, id: u32, scope: u32, element: u32, to: *mut c_void, size: *mut u32) -> OSStatus {
    let au = unsafe { me(this) };
    if size.is_null() { return BAD }
    status(au.size(id, scope, element).and_then(|(s, _)| unsafe {
        if matches!(id, kAudioUnitProperty_MakeConnection | kAudioUnitProperty_SetRenderCallback) { return Err(kAudioUnitErr_InvalidProperty) }
        let room = size.replace(s as u32) as usize;
        if to.is_null() { return Ok(()) }
        if room < s { return Err(kAudioUnitErr_InvalidPropertyValue) }
        au.get(id, scope, element, to)
    }))
}

unsafe extern "C-unwind" fn set_property(this: NonNull<c_void>, id: u32, scope: u32, element: u32, from: *const c_void, size: u32) -> OSStatus {
    status(unsafe { me(this).set(id, scope, element, from, size) })
}

unsafe extern "C-unwind" fn add_listener(this: NonNull<c_void>, id: u32, f: Listener, with: *mut c_void) -> OSStatus {
    hold(&unsafe { me(this) }.listeners).push((id, f, with as usize));
    0
}

unsafe extern "C-unwind" fn remove_listener(this: NonNull<c_void>, id: u32, f: Listener) -> OSStatus {
    hold(&unsafe { me(this) }.listeners).retain(|l| l.0 != id || l.1 as usize != f as usize);
    0
}

unsafe extern "C-unwind" fn remove_listener_with(this: NonNull<c_void>, id: u32, f: Listener, with: *mut c_void) -> OSStatus {
    hold(&unsafe { me(this) }.listeners).retain(|l| l.0 != id || l.1 as usize != f as usize || l.2 != with as usize);
    0
}

unsafe extern "C-unwind" fn add_watcher(this: NonNull<c_void>, f: Render, with: *mut c_void) -> OSStatus {
    let au = unsafe { me(this) };
    hold(&au.watchers).push((f, with as usize));
    au.watched.store(true, Relaxed);
    0
}

unsafe extern "C-unwind" fn remove_watcher(this: NonNull<c_void>, f: Render, with: *mut c_void) -> OSStatus {
    let au = unsafe { me(this) };
    let mut all = hold(&au.watchers);
    all.retain(|w| w.0 as usize != f as usize || w.1 != with as usize);
    au.watched.store(!all.is_empty(), Relaxed);
    0
}

fn parameter(au: &Au, id: u32, scope: u32, element: u32) -> Result<usize, OSStatus> {
    if scope != kAudioUnitScope_Global { return Err(kAudioUnitErr_InvalidScope) }
    if element != 0 { return Err(kAudioUnitErr_InvalidElement) }
    if id as usize >= au.about().params.len() { return Err(kAudioUnitErr_InvalidParameter) }
    Ok(id as usize)
}

unsafe extern "C-unwind" fn get_parameter(this: NonNull<c_void>, id: u32, scope: u32, element: u32, to: *mut f32) -> OSStatus {
    let au = unsafe { me(this) };
    status(parameter(au, id, scope, element).and_then(|n| if to.is_null() { Err(BAD) } else { unsafe { *to = au.core.get(n) }; Ok(()) }))
}

unsafe extern "C-unwind" fn set_parameter(this: NonNull<c_void>, id: u32, scope: u32, element: u32, v: f32, _: u32) -> OSStatus {
    let au = unsafe { me(this) };
    status(parameter(au, id, scope, element).map(|n| au.core.set(n, v)))
}

/// Changes inside a block. They count from its start, which is exact enough for blocks of the usual length.
unsafe extern "C-unwind" fn schedule(this: NonNull<c_void>, events: *const Event, count: u32) -> OSStatus {
    let au = unsafe { me(this) };
    if events.is_null() { return BAD }
    for e in unsafe { std::slice::from_raw_parts(events, count as usize) } {
        let v = f32::from_bits(e.more[if e.kind == 1 { 1 } else { 3 }]);
        match parameter(au, e.parameter, e.scope, e.element) {
            Ok(n) => au.core.set(n, v),
            Err(e) => return e,
        }
    }
    0
}

unsafe extern "C-unwind" fn reset(this: NonNull<c_void>, _: u32, _: u32) -> OSStatus {
    unsafe { me(this) }.engine.reset();
    0
}

unsafe extern "C-unwind" fn render(this: NonNull<c_void>, flags: *mut AudioUnitRenderActionFlags, time: *const AudioTimeStamp, bus: u32, frames: u32, list: *mut AudioBufferList) -> OSStatus {
    let au = unsafe { me(this) };
    let (Some(time), false) = (NonNull::new(time.cast_mut()), list.is_null()) else { return BAD };
    let r = if !au.ready { Err(kAudioUnitErr_Uninitialized) } else if bus != 0 { Err(kAudioUnitErr_InvalidElement) } else if frames > au.most { Err(kAudioUnitErr_TooManyFramesToProcess) } else {
        let f = if flags.is_null() { AudioUnitRenderActionFlags(0) } else { unsafe { *flags } };
        unsafe {
            au.watch(f | AudioUnitRenderActionFlags::UnitRenderAction_PreRender, time, frames, list);
            let r = au.render(time, frames, list);
            if !flags.is_null() { *flags &= !AudioUnitRenderActionFlags::UnitRenderAction_OutputIsSilence }
            let f = if r.is_err() { f | AudioUnitRenderActionFlags::UnitRenderAction_PostRenderError } else { f };
            au.watch(f | AudioUnitRenderActionFlags::UnitRenderAction_PostRender, time, frames, list);
            r
        }
    };
    if let Err(e) = r { au.error.store(e, Relaxed) }
    status(r)
}

/// What listeners are told: a value has changed, or a hand begins or ends.
#[repr(C)]
struct Told {
    kind: u32,
    unit: AudioUnit,
    parameter: u32,
    scope: u32,
    element: u32,
}

unsafe extern "C-unwind" {
    fn AUEventListenerNotify(by: *mut c_void, object: *mut c_void, event: *const Told) -> OSStatus;
}

fn hands(unit: AudioUnit) -> Hands {
    Box::new(move |n, touch| {
        let (kind, parameter) = match (n, touch) {
            (Some(n), Touch::Begin) => (1, n as u32),
            (Some(n), Touch::End) => (2, n as u32),
            (Some(n), Touch::Turn(_)) => (0, n as u32),
            (None, Touch::Turn(_)) => (3, kAudioUnitProperty_BypassEffect),
            (None, _) => return,
        };
        let told = Told { kind, unit, parameter, scope: kAudioUnitScope_Global, element: 0 };
        // SAFETY: the unit serves only to find who listens.
        unsafe { AUEventListenerNotify(null_mut(), null_mut(), &raw const told) };
    })
}

/// The view of a unit, for the class that hosts ask.
#[unsafe(no_mangle)]
extern "C-unwind" fn mc1_view(unit: *mut c_void) -> *mut c_void {
    let (mut core, mut size): (*const Core, u32) = (null(), 8);
    let unit: AudioUnit = unit.cast();
    let Some(room) = NonNull::new((&raw mut core).cast::<c_void>()) else { return null_mut() };
    let r = unsafe { AudioUnitGetProperty(unit, CORE, kAudioUnitScope_Global, 0, room, NonNull::from(&mut size)) };
    if r != 0 || core.is_null() { return null_mut() }
    let core = unsafe { Arc::from_raw(core) };
    view(&core, hands(unit)).map_or(null_mut(), |v| objc2::rc::Retained::autorelease_ptr(v).cast())
}

fn ui() -> Option<AudioUnitCocoaViewInfo> {
    // The bundle this file lies in: the third folder above it.
    let mut info: Here = unsafe { zeroed() };
    if unsafe { dladdr((mc1_view as *const ()).cast(), &raw mut info) } == 0 || info.file.is_null() { return None }
    let file = unsafe { std::ffi::CStr::from_ptr(info.file) }.to_str().ok()?;
    let bundle = std::path::Path::new(file).ancestors().nth(3)?.to_str()?;
    let url = CFURL::with_file_system_path(None, Some(&CFString::from_str(bundle)), CFURLPathStyle::CFURLPOSIXPathStyle, true)?;
    let name = CFString::from_str(VIEWS.get()?);
    Some(AudioUnitCocoaViewInfo { mCocoaAUViewBundleLocation: CFRetained::into_raw(url), mCocoaAUViewClass: [CFRetained::into_raw(name)] })
}

#[repr(C)]
struct Here {
    file: *const std::ffi::c_char,
    base: *mut c_void,
    name: *const std::ffi::c_char,
    at: *mut c_void,
}

unsafe extern "C" {
    fn dladdr(at: *const c_void, to: *mut Here) -> i32;
}
