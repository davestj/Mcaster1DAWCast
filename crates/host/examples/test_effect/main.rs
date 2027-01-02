//! A VST3 effect for the tests: makes sound quieter. The file also holds a second one, and an instrument. On Linux and Windows it has a window, which
//! leans on all the host has to provide there. Soon after opening, it turns its knob by itself and grows.
#![allow(non_snake_case)]

use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, uid};

const CID: TUID = uid(0x4D4D5445, 0x53544546, 0x46454354, 0x00000001);
const SECOND: TUID = uid(0x4D4D5445, 0x53544546, 0x46454354, 0x00000002);
const SYNTH: TUID = uid(0x4D4D5445, 0x53544546, 0x46454354, 0x00000003);
const LATENCY: u32 = 32;
/// The knob that the pitch wheel turns.
const WHEEL: ParamID = 77;

struct Quieter {
    gain: AtomicU64,
    /// It is the instrument: each key that is down adds a quarter, and the pitch wheel adds its place, if there are any. Its second output is only there to be ignored.
    synth: bool,
    keys: AtomicU64,
    wheel: AtomicU64,
    #[cfg(not(target_os = "macos"))]
    handler: std::cell::RefCell<Option<ComPtr<IComponentHandler>>>,
}

impl Class for Quieter {
    type Interfaces = (IComponent, IAudioProcessor, IEditController, IMidiMapping);
}

impl Quieter {
    fn save(&self, state: *mut IBStream) -> tresult {
        let gain = self.gain.load(Relaxed).to_le_bytes();
        unsafe { ComRef::from_raw(state).unwrap().write(gain.as_ptr().cast_mut().cast(), 8, std::ptr::null_mut()) }
    }
    fn load(&self, state: *mut IBStream) -> tresult {
        let (mut gain, mut n) = ([0u8; 8], 0);
        unsafe { ComRef::from_raw(state).unwrap().read(gain.as_mut_ptr().cast(), 8, &mut n) };
        if n == 8 {
            self.gain.store(u64::from_le_bytes(gain), Relaxed);
        }
        kResultOk
    }
}

unsafe fn try_message(host: &ComPtr<IHostApplication>) -> Option<bool> {
    unsafe {
        let (mut kind, mut kind2, mut obj) = (IMessage_iid, IMessage_iid, std::ptr::null_mut());
        host.createInstance(&mut kind, &mut kind2, &mut obj);
        let message = ComPtr::from_raw(obj.cast::<IMessage>())?;
        message.setMessageID(c"hello".as_ptr());
        let list = ComRef::from_raw(message.getAttributes())?;
        let (a, b, c, d) = (c"a".as_ptr(), c"b".as_ptr(), c"c".as_ptr(), c"d".as_ptr());
        let text = [72 as TChar, 105, 0];
        list.setInt(a, -5);
        list.setFloat(b, 0.25);
        list.setString(c, text.as_ptr());
        list.setBinary(d, [1u8, 2, 3].as_ptr().cast(), 3);
        let (mut int, mut float, mut string, mut data, mut size) = (0, 0.0, [9 as TChar; 8], std::ptr::null(), 0);
        let all = [list.getInt(a, &mut int), list.getFloat(b, &mut float), list.getString(c, string.as_mut_ptr(), 16), list.getBinary(d, &mut data, &mut size)];
        let same = (int, float, &string[..3]) == (-5, 0.25, &text[..]) && size == 3;
        let missing = list.getInt(b, &mut int) != kResultOk && list.getFloat(c"none".as_ptr(), &mut float) != kResultOk;
        let named = CStr::from_ptr(message.getMessageID()) == c"hello";
        Some(all == [kResultOk; 4] && same && missing && named && std::slice::from_raw_parts(data.cast::<u8>(), 3) == [1, 2, 3])
    }
}

impl IPluginBaseTrait for Quieter {
    /// Refuses to work for a host whose messages don't carry what is put into them.
    unsafe fn initialize(&self, host: *mut FUnknown) -> tresult {
        let good = unsafe { ComRef::from_raw(host) }.and_then(|h| h.cast::<IHostApplication>()).and_then(|h| unsafe { try_message(&h) });
        if good == Some(true) { kResultOk } else { kInternalError }
    }
    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Quieter {
    unsafe fn getControllerClassId(&self, _: *mut TUID) -> tresult {
        kNotImplemented
    }
    unsafe fn setIoMode(&self, _: IoMode) -> tresult {
        kResultOk
    }
    unsafe fn getBusCount(&self, kind: MediaType, direction: BusDirection) -> int32 {
        if self.synth {
            let input = direction == BusDirections_::kInput as BusDirection;
            return if kind == MediaTypes_::kAudio as MediaType { 2 * !input as int32 } else { input as int32 };
        }
        (kind == MediaTypes_::kAudio as MediaType) as int32
    }
    unsafe fn getBusInfo(&self, _: MediaType, _: BusDirection, _: int32, info: *mut BusInfo) -> tresult {
        unsafe { (*info).channelCount = 2 };
        kResultOk
    }
    unsafe fn getRoutingInfo(&self, _: *mut RoutingInfo, _: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }
    unsafe fn activateBus(&self, _: MediaType, _: BusDirection, _: int32, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setActive(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        self.load(state)
    }
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        self.save(state)
    }
}

impl IAudioProcessorTrait for Quieter {
    unsafe fn setBusArrangements(&self, _: *mut SpeakerArrangement, _: int32, _: *mut SpeakerArrangement, _: int32) -> tresult {
        kResultOk
    }
    unsafe fn getBusArrangement(&self, _: BusDirection, _: int32, arrangement: *mut SpeakerArrangement) -> tresult {
        unsafe { *arrangement = SpeakerArr::kStereo };
        kResultOk
    }
    unsafe fn canProcessSampleSize(&self, _: int32) -> tresult {
        kResultOk
    }
    unsafe fn getLatencySamples(&self) -> uint32 {
        LATENCY
    }
    unsafe fn setupProcessing(&self, _: *mut ProcessSetup) -> tresult {
        kResultOk
    }
    unsafe fn setProcessing(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        unsafe {
            let d = &*data;
            let mut wheel = Vec::new();
            if let Some(changes) = ComRef::from_raw(d.inputParameterChanges) {
                for i in 0..changes.getParameterCount() {
                    let queue = ComRef::from_raw(changes.getParameterData(i)).unwrap();
                    let (mut at, mut value) = (0, 0.0);
                    if queue.getParameterId() == WHEEL {
                        for n in 0..queue.getPointCount() {
                            queue.getPoint(n, &mut at, &mut value);
                            wheel.push((at as usize, value));
                        }
                        continue;
                    }
                    if queue.getPoint(queue.getPointCount() - 1, &mut at, &mut value) == kResultOk {
                        self.gain.store(value.to_bits(), Relaxed);
                    }
                }
            }
            // A host has to take values as well.
            let Some(out) = ComRef::from_raw(d.outputParameterChanges) else { return kInternalError };
            let (id, mut at, mut value) = (7, 0, 0.0);
            let Some(queue) = ComRef::from_raw(out.addParameterData(&id, &mut at)) else { return kInternalError };
            queue.addPoint(0, 0.75, &mut at);
            if queue.getPoint(0, &mut at, &mut value) != kResultOk || value != 0.75 || out.getParameterCount() != 1 {
                return kInternalError;
            }
            if self.synth {
                if (d.numInputs, d.numOutputs) != (0, 2) {
                    return kInvalidArgument;
                }
                let events = ComRef::from_raw(d.inputEvents).unwrap();
                let mut next = 0;
                for i in 0..d.numSamples as usize {
                    let mut e: Event = std::mem::zeroed();
                    while events.getEvent(next, &mut e) == kResultOk && e.sampleOffset as usize == i {
                        if e.r#type == Event_::EventTypes_::kNoteOnEvent as u16 {
                            self.keys.fetch_or(1 << (e.__field0.noteOn.pitch - 40), Relaxed);
                        } else {
                            self.keys.fetch_and(!(1 << (e.__field0.noteOff.pitch - 40)), Relaxed);
                        }
                        next += 1;
                    }
                    if let Some((_, v)) = wheel.iter().find(|w| w.0 == i) {
                        self.wheel.store(v.to_bits(), Relaxed);
                    }
                    let keys = self.keys.load(Relaxed).count_ones() as f32;
                    let bent = if keys > 0.0 { f64::from_bits(self.wheel.load(Relaxed)) as f32 - 8192.0 / 16383.0 } else { 0.0 };
                    let bent = if bent.abs() < 1e-3 { 0.0 } else { bent };
                    for (bus, level) in [(0, keys / 4.0 + bent), (1, 9.0)] {
                        let sides = (*d.outputs.add(bus)).__field0.channelBuffers32;
                        (0..2).for_each(|c| *(*sides.add(c)).add(i) = level);
                    }
                }
                return kResultOk;
            }
            let gain = f64::from_bits(self.gain.load(Relaxed)) as f32;
            for c in 0..2 {
                let from = *(*d.inputs).__field0.channelBuffers32.add(c);
                let to = *(*d.outputs).__field0.channelBuffers32.add(c);
                (0..d.numSamples as usize).for_each(|i| *to.add(i) = *from.add(i) * gain);
                // Turned all the way past the end, it plays back what it was told about the music.
                if gain == 9.0 {
                    let m = &*d.processContext;
                    let told = [m.state as f64, m.tempo, m.projectTimeMusic, m.barPositionMusic, m.timeSigNumerator as f64, m.timeSigDenominator as f64, m.projectTimeSamples as f64];
                    told.iter().enumerate().for_each(|(i, v)| *to.add(i) = *v as f32);
                }
            }
        }
        kResultOk
    }
    unsafe fn getTailSamples(&self) -> uint32 {
        0
    }
}

impl IMidiMappingTrait for Quieter {
    unsafe fn getMidiControllerAssignment(&self, bus: int32, channel: int16, controller: CtrlNumber, id: *mut ParamID) -> tresult {
        if !self.synth || (bus, channel, controller as u32) != (0, 0, ControllerNumbers_::kPitchBend as u32) {
            return kResultFalse;
        }
        unsafe { *id = WHEEL };
        kResultOk
    }
}

impl IEditControllerTrait for Quieter {
    unsafe fn setComponentState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn setState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getParameterCount(&self) -> int32 {
        1
    }
    unsafe fn getParameterInfo(&self, _: int32, info: *mut ParameterInfo) -> tresult {
        unsafe {
            (*info).id = 5;
            (*info).flags = ParameterInfo_::ParameterFlags_::kCanAutomate as _;
            "Gain".encode_utf16().enumerate().for_each(|(i, c)| (*info).title[i] = c as _);
        }
        kResultOk
    }
    unsafe fn getParamStringByValue(&self, _: ParamID, _: ParamValue, _: *mut String128) -> tresult {
        kNotImplemented
    }
    unsafe fn getParamValueByString(&self, _: ParamID, _: *mut TChar, _: *mut ParamValue) -> tresult {
        kNotImplemented
    }
    unsafe fn normalizedParamToPlain(&self, _: ParamID, value: ParamValue) -> ParamValue {
        value
    }
    unsafe fn plainParamToNormalized(&self, _: ParamID, value: ParamValue) -> ParamValue {
        value
    }
    unsafe fn getParamNormalized(&self, _: ParamID) -> ParamValue {
        f64::from_bits(self.gain.load(Relaxed))
    }
    unsafe fn setParamNormalized(&self, _: ParamID, _: ParamValue) -> tresult {
        kResultOk
    }
    unsafe fn setComponentHandler(&self, _handler: *mut IComponentHandler) -> tresult {
        #[cfg(not(target_os = "macos"))]
        self.handler.replace(unsafe { ComRef::from_raw(_handler) }.map(|h| h.to_com_ptr()));
        kResultOk
    }
    unsafe fn createView(&self, _: FIDString) -> *mut IPlugView {
        #[cfg(not(target_os = "macos"))]
        return window::create(self.handler.borrow().clone());
        #[cfg(target_os = "macos")]
        std::ptr::null_mut()
    }
}

#[cfg(not(target_os = "macos"))]
mod window;

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

fn put(text: &CStr, to: &mut [c_char]) {
    to.iter_mut().zip(text.to_bytes_with_nul()).for_each(|(t, b)| *t = *b as c_char);
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        put(c"Tests", unsafe { &mut (*info).vendor });
        kResultOk
    }
    unsafe fn countClasses(&self) -> int32 {
        3
    }
    unsafe fn getClassInfo(&self, n: int32, info: *mut PClassInfo) -> tresult {
        let info = unsafe { &mut *info };
        info.cid = [CID, SECOND, SYNTH][n as usize];
        put(c"Audio Module Class", &mut info.category);
        put(NAMES[n as usize], &mut info.name);
        kResultOk
    }
    unsafe fn createInstance(&self, class: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        let effect = ComWrapper::new(Quieter {
            synth: unsafe { *class.cast::<TUID>() } == SYNTH,
            keys: AtomicU64::new(0),
            wheel: AtomicU64::new(0.5f64.to_bits()),
            gain: AtomicU64::new(if unsafe { *class.cast::<TUID>() } == SECOND { 0.25f64 } else { 0.5 }.to_bits()),
            #[cfg(not(target_os = "macos"))]
            handler: Default::default(),
        });
        let effect = effect.to_com_ptr::<FUnknown>().unwrap();
        let raw = effect.as_ptr();
        unsafe { ((*(*raw).vtbl).queryInterface)(raw, iid.cast(), obj) }
    }
}

const NAMES: [&CStr; 3] = [c"Test effect", c"Second effect", c"Test synth"];

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, n: int32, info: *mut PClassInfo2) -> tresult {
        put([c"Fx", c"Fx|Tools", c"Instrument|Synth"][n as usize], unsafe { &mut (*info).subCategories });
        kResultOk
    }
}

#[unsafe(no_mangle)]
extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>().unwrap().into_raw()
}

#[cfg(windows)]
#[unsafe(no_mangle)]
extern "system" fn InitDll() -> bool {
    true
}

#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
extern "C" fn ModuleEntry(library: *mut c_void) -> bool {
    !library.is_null()
}
