// SPDX-License-Identifier: GPL-3.0-or-later
//! The VST3 side.

use std::cell::UnsafeCell;
use std::ffi::{CStr, c_char, c_void};
use std::sync::Arc;

use mc1::{About, Kind, Unit};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComRef, ComWrapper, uid};

use crate::view::{self, Handler};
use crate::{BLOCK, Core, Engine, MAKER, class, read, tail};

pub const BYPASS: ParamID = 0x7FFF_0000;
/// Frames after which a moving value is looked up again.
const FINE: usize = 64;

struct Plugin {
    core: Arc<Core>,
    /// Hosts never change the setup while sound goes through.
    engine: UnsafeCell<Option<Engine>>,
    rate: UnsafeCell<f64>,
    handler: Handler,
}

impl Class for Plugin {
    type Interfaces = (IComponent, IAudioProcessor, IEditController);
}

impl Plugin {
    fn param(&self, id: ParamID) -> Option<&'static mc1::Param> {
        self.core.about.params.get(id as usize)
    }

    fn put(&self, id: ParamID, v: f64) {
        if id == BYPASS { self.core.set_bypass(v >= 0.5) } else if let Some(p) = self.param(id) { self.core.set(id as usize, p.value(v as f32)) }
    }

    fn keyed(&self) -> bool {
        self.core.about.keyed.is_some()
    }

    #[allow(clippy::mut_from_ref)]
    unsafe fn engine(&self) -> &mut Option<Engine> {
        unsafe { &mut *self.engine.get() }
    }

    unsafe fn load(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let (mut all, mut part) = (Vec::new(), [0u8; 1024]);
        loop {
            let mut n = 0;
            let r = unsafe { s.read(part.as_mut_ptr().cast(), part.len() as i32, &mut n) };
            if r != kResultOk || n <= 0 || all.len() > 1 << 20 { break }
            all.extend(&part[..(n as usize).min(part.len())]);
        }
        if self.core.load(&all) { kResultOk } else { kResultFalse }
    }
}

impl IPluginBaseTrait for Plugin {
    unsafe fn initialize(&self, _: *mut FUnknown) -> tresult {
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

const fn is(kind: MediaType, direction: BusDirection) -> (bool, bool) {
    (kind == MediaTypes_::kAudio as MediaType, direction == BusDirections_::kInput as BusDirection)
}

impl IComponentTrait for Plugin {
    unsafe fn getControllerClassId(&self, _: *mut TUID) -> tresult {
        kNotImplemented
    }
    unsafe fn setIoMode(&self, _: IoMode) -> tresult {
        kResultOk
    }
    unsafe fn getBusCount(&self, kind: MediaType, direction: BusDirection) -> int32 {
        match is(kind, direction) {
            (true, true) if self.keyed() => 2,
            (true, _) => 1,
            _ => 0,
        }
    }
    unsafe fn getBusInfo(&self, kind: MediaType, direction: BusDirection, n: int32, info: *mut BusInfo) -> tresult {
        if n < 0 || n >= unsafe { self.getBusCount(kind, direction) } || info.is_null() { return kInvalidArgument }
        let i = unsafe { &mut *info };
        (i.mediaType, i.direction, i.channelCount) = (kind, direction, 2);
        let (name, kind, flags) = match (is(kind, direction).1, n) {
            (true, 0) => ("Input", BusTypes_::kMain, BusInfo_::BusFlags_::kDefaultActive),
            (true, _) => ("Listens to", BusTypes_::kAux, 0),
            _ => ("Output", BusTypes_::kMain, BusInfo_::BusFlags_::kDefaultActive),
        };
        wide(name, &mut i.name);
        (i.busType, i.flags) = (kind as _, flags as _);
        kResultOk
    }
    unsafe fn getRoutingInfo(&self, _: *mut RoutingInfo, _: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }
    unsafe fn activateBus(&self, kind: MediaType, direction: BusDirection, n: int32, _: TBool) -> tresult {
        if n >= 0 && n < unsafe { self.getBusCount(kind, direction) } { kResultOk } else { kInvalidArgument }
    }
    unsafe fn setActive(&self, on: TBool) -> tresult {
        unsafe {
            if on != 0 && self.engine().is_none() { *self.engine() = Some(Engine::new(&self.core, *self.rate.get() as f32)) }
            if let Some(e) = self.engine() { e.reset() }
        }
        kResultOk
    }
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        unsafe { self.load(state) }
    }
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let all = self.core.save();
        unsafe { s.write(all.as_ptr().cast_mut().cast(), all.len() as i32, std::ptr::null_mut()) }
    }
}

impl IAudioProcessorTrait for Plugin {
    unsafe fn setBusArrangements(&self, ins: *mut SpeakerArrangement, i: int32, outs: *mut SpeakerArrangement, o: int32) -> tresult {
        unsafe {
            if i != self.getBusCount(MediaTypes_::kAudio as _, BusDirections_::kInput as _) || o != 1 || ins.is_null() || outs.is_null() { return kResultFalse }
            let stereo = (0..i as usize).all(|n| *ins.add(n) == SpeakerArr::kStereo) && *outs == SpeakerArr::kStereo;
            if stereo { kResultTrue } else { kResultFalse }
        }
    }
    unsafe fn getBusArrangement(&self, direction: BusDirection, n: int32, to: *mut SpeakerArrangement) -> tresult {
        if n < 0 || to.is_null() || n >= unsafe { self.getBusCount(MediaTypes_::kAudio as _, direction) } { return kInvalidArgument }
        unsafe { *to = SpeakerArr::kStereo };
        kResultOk
    }
    unsafe fn canProcessSampleSize(&self, size: int32) -> tresult {
        if size == SymbolicSampleSizes_::kSample32 as int32 { kResultOk } else { kResultFalse }
    }
    unsafe fn getLatencySamples(&self) -> uint32 {
        unsafe { self.engine().get_or_insert_with(|| Engine::new(&self.core, *self.rate.get() as f32)).latency() as u32 }
    }
    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        let Some(s) = (unsafe { setup.as_ref() }) else { return kInvalidArgument };
        if s.symbolicSampleSize != SymbolicSampleSizes_::kSample32 as int32 || s.sampleRate < 1_000.0 { return kResultFalse }
        unsafe {
            *self.rate.get() = s.sampleRate;
            *self.engine() = Some(Engine::new(&self.core, s.sampleRate as f32));
        }
        kResultOk
    }
    unsafe fn setProcessing(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        unsafe {
            let Some(d) = data.as_ref() else { return kInvalidArgument };
            let changes = ComRef::from_raw(d.inputParameterChanges);
            let count = changes.as_ref().map_or(0, |c| c.getParameterCount());
            let frames = d.numSamples.max(0) as usize;
            let Some(e) = self.engine() else { return kNotInitialized };
            let all = |to: usize| if let Some(c) = &changes {
                for q in (0..count).filter_map(|i| ComRef::from_raw(c.getParameterData(i))) {
                    if let Some(v) = value_at(&q, to) { self.put(q.getParameterId(), v) }
                }
            };
            if frames == 0 || d.numOutputs < 1 || d.outputs.is_null() {
                all(usize::MAX);
                return kResultOk;
            }
            // Left and right of a bus; one side stands for both.
            let sides = |bus: *mut AudioBusBuffers, n: i32, which: usize| -> Option<[*mut f32; 2]> {
                let b = (n > which as i32 && !bus.is_null()).then(|| &*bus.add(which)).filter(|b| b.numChannels > 0)?;
                let c = b.__field0.channelBuffers32;
                if c.is_null() { return None }
                let (l, r) = (*c, *c.add(1.min(b.numChannels as usize - 1)));
                (!l.is_null() && !r.is_null()).then_some([l, r])
            };
            let (input, key) = (sides(d.inputs, d.numInputs, 0), sides(d.inputs, d.numInputs, 1).filter(|_| self.keyed()));
            let Some(output) = sides(d.outputs, d.numOutputs, 0) else { return kResultOk };
            let place = d.processContext.as_ref().filter(|c| c.state & (ProcessContext_::StatesAndFlags_::kPlaying as u32) != 0).map(|c| c.projectTimeSamples);
            let most = if count > 0 { FINE } else { BLOCK };
            let mut at = 0;
            while at < frames {
                let n = (frames - at).min(most);
                all(at + n - 1);
                for (from, to) in [(input, &mut e.sound), (key, &mut e.key)] {
                    for (i, f) in to.as_chunks_mut::<2>().0.iter_mut().take(n).enumerate() {
                        *f = from.map_or([0.0; 2], |s| [*s[0].add(at + i), *s[1].add(at + i)]);
                    }
                }
                e.run(n, key.is_some(), place.map(|p| p + at as i64));
                for (i, f) in e.sound.as_chunks::<2>().0.iter().take(n).enumerate() {
                    *output[0].add(at + i) = f[0];
                    *output[1].add(at + i) = f[1];
                }
                at += n;
            }
            all(usize::MAX);
            (*d.outputs).silenceFlags = 0;
        }
        kResultOk
    }
    unsafe fn getTailSamples(&self) -> uint32 {
        (tail(self.core.about) * unsafe { *self.rate.get() }) as u32
    }
}

/// Between its points, a value moves evenly. `None` before the first one.
unsafe fn value_at(q: &ComRef<'_, IParamValueQueue>, frame: usize) -> Option<f64> {
    let (mut last, mut at, mut v) = (None, 0, 0.0);
    for n in 0..unsafe { q.getPointCount() } {
        if unsafe { q.getPoint(n, &mut at, &mut v) } != kResultOk { continue }
        let here = at.max(0) as usize;
        if here > frame {
            return last.map(|(was, old): (usize, f64)| old + (v - old) * (frame - was) as f64 / (here - was).max(1) as f64);
        }
        last = Some((here, v));
    }
    last.map(|l| l.1)
}

fn wide(text: &str, to: &mut [TChar]) {
    let room = to.len().saturating_sub(1);
    to.fill(0);
    text.encode_utf16().take(room).zip(to).for_each(|(c, t)| *t = c as _);
}

impl IEditControllerTrait for Plugin {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        unsafe { self.load(state) }
    }
    unsafe fn setState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getParameterCount(&self) -> int32 {
        self.core.about.params.len() as int32 + 1
    }
    unsafe fn getParameterInfo(&self, n: int32, info: *mut ParameterInfo) -> tresult {
        let Some(i) = (unsafe { info.as_mut() }) else { return kInvalidArgument };
        *i = unsafe { std::mem::zeroed() };
        let free = ParameterInfo_::ParameterFlags_::kCanAutomate as int32;
        if n == self.core.about.params.len() as int32 {
            (i.id, i.stepCount, i.flags) = (BYPASS, 1, free | ParameterInfo_::ParameterFlags_::kIsBypass as int32);
            wide("Bypass", &mut i.title);
            wide("Bypass", &mut i.shortTitle);
            return kResultOk;
        }
        let Some(p) = usize::try_from(n).ok().and_then(|n| self.core.about.params.get(n)) else { return kInvalidArgument };
        (i.id, i.flags, i.defaultNormalizedValue) = (n as ParamID, free, f64::from(p.place(p.normal)));
        if let Unit::Choice(of) = p.unit {
            i.stepCount = of.len() as int32 - 1;
            i.flags |= ParameterInfo_::ParameterFlags_::kIsList as int32;
        }
        wide(p.name, &mut i.title);
        wide(p.name, &mut i.shortTitle);
        kResultOk
    }
    unsafe fn getParamStringByValue(&self, id: ParamID, v: ParamValue, to: *mut String128) -> tresult {
        let Some(to) = (unsafe { to.as_mut() }) else { return kInvalidArgument };
        if id == BYPASS { wide(if v >= 0.5 { "On" } else { "Off" }, to) } else if let Some(p) = self.param(id) { wide(&p.unit.show(p.value(v as f32)), to) } else { return kInvalidArgument }
        kResultOk
    }
    unsafe fn getParamValueByString(&self, id: ParamID, text: *mut TChar, to: *mut ParamValue) -> tresult {
        let (Some(p), false, false) = (self.param(id), text.is_null(), to.is_null()) else { return kInvalidArgument };
        let text: Vec<u16> = (0..128).map(|i| unsafe { *text.add(i) }).take_while(|c| *c != 0).collect();
        let Some(v) = read(p.unit, &String::from_utf16_lossy(&text)) else { return kResultFalse };
        unsafe { *to = f64::from(p.place(v)) };
        kResultOk
    }
    unsafe fn normalizedParamToPlain(&self, id: ParamID, v: ParamValue) -> ParamValue {
        self.param(id).map_or(v, |p| f64::from(p.value(v as f32)))
    }
    unsafe fn plainParamToNormalized(&self, id: ParamID, v: ParamValue) -> ParamValue {
        self.param(id).map_or(v, |p| f64::from(p.place(v as f32)))
    }
    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        if id == BYPASS { return f64::from(u8::from(self.core.bypass())) }
        self.param(id).map_or(0.0, |p| f64::from(p.place(self.core.get(id as usize))))
    }
    unsafe fn setParamNormalized(&self, id: ParamID, v: ParamValue) -> tresult {
        if id != BYPASS && self.param(id).is_none() { return kInvalidArgument }
        self.put(id, v);
        kResultOk
    }
    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        self.handler.replace(unsafe { ComRef::from_raw(handler) }.map(|h| h.to_com_ptr()));
        kResultOk
    }
    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        let editor = !name.is_null() && unsafe { CStr::from_ptr(name) } == c"editor";
        if editor { view::create(&self.core, &self.handler) } else { std::ptr::null_mut() }
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

fn put(text: &str, to: &mut [c_char]) {
    let room = to.len().saturating_sub(1);
    to.fill(0);
    text.bytes().take(room).zip(to).for_each(|(b, t)| *t = b as c_char);
}

fn effect(n: int32) -> Option<&'static About> {
    mc1::all().nth(usize::try_from(n).ok()?)
}

fn cid(about: &About) -> TUID {
    let [a, b, c, d] = class(about);
    uid(a, b, c, d)
}

pub const fn kind(k: Kind) -> &'static str {
    match k {
        Kind::Analyzer => "Fx|Analyzer",
        Kind::Delay => "Fx|Delay",
        Kind::Dynamics => "Fx|Dynamics",
        Kind::Equalizer => "Fx|EQ",
        Kind::Guitar => "Fx|Distortion",
        Kind::Pitch => "Fx|Pitch Shift",
        Kind::Restoration => "Fx|Restoration",
        Kind::Reverb | Kind::Studio => "Fx|Reverb",
        Kind::Channel | Kind::Creative | Kind::Enhancer => "Fx",
    }
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        let Some(i) = (unsafe { info.as_mut() }) else { return kInvalidArgument };
        put(MAKER, &mut i.vendor);
        put("https://mcaster1.com", &mut i.url);
        put("", &mut i.email);
        i.flags = PFactoryInfo_::FactoryFlags_::kUnicode as _;
        kResultOk
    }
    unsafe fn countClasses(&self) -> int32 {
        mc1::all().count() as int32
    }
    unsafe fn getClassInfo(&self, n: int32, info: *mut PClassInfo) -> tresult {
        let (Some(a), Some(i)) = (effect(n), unsafe { info.as_mut() }) else { return kInvalidArgument };
        (i.cid, i.cardinality) = (cid(a), PClassInfo_::ClassCardinality_::kManyInstances as _);
        put("Audio Module Class", &mut i.category);
        put(a.name, &mut i.name);
        kResultOk
    }
    unsafe fn createInstance(&self, class: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        if class.is_null() || iid.is_null() || obj.is_null() { return kInvalidArgument }
        let wanted = unsafe { *class.cast::<TUID>() };
        let Some(about) = mc1::all().find(|a| cid(a) == wanted) else { return kInvalidArgument };
        let plugin = ComWrapper::new(Plugin { core: Core::new(about), engine: UnsafeCell::new(None), rate: UnsafeCell::new(48_000.0), handler: Handler::default() });
        let Some(p) = plugin.to_com_ptr::<FUnknown>() else { return kInternalError };
        let raw = p.as_ptr();
        unsafe { ((*(*raw).vtbl).queryInterface)(raw, iid.cast(), obj) }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, n: int32, info: *mut PClassInfo2) -> tresult {
        let (Some(a), Some(i)) = (effect(n), unsafe { info.as_mut() }) else { return kInvalidArgument };
        (i.cid, i.cardinality, i.classFlags) = (cid(a), PClassInfo_::ClassCardinality_::kManyInstances as _, 0);
        put("Audio Module Class", &mut i.category);
        put(a.name, &mut i.name);
        put(kind(a.kind), &mut i.subCategories);
        put(MAKER, &mut i.vendor);
        put(env!("CARGO_PKG_VERSION"), &mut i.version);
        put("VST 3.7.14", &mut i.sdkVersion);
        kResultOk
    }
}

#[unsafe(no_mangle)]
extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>().map_or(std::ptr::null_mut(), |f| f.into_raw())
}

#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
extern "C" fn bundleEntry(_: *mut c_void) -> bool {
    true
}
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
extern "C" fn bundleExit() -> bool {
    true
}
#[cfg(windows)]
#[unsafe(no_mangle)]
extern "system" fn InitDll() -> bool {
    true
}
#[cfg(windows)]
#[unsafe(no_mangle)]
extern "system" fn ExitDll() -> bool {
    crate::window::forget();
    true
}
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
extern "C" fn ModuleEntry(_: *mut c_void) -> bool {
    true
}
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
extern "C" fn ModuleExit() -> bool {
    true
}
