use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_void};
use std::path::Path;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use vst3::Steinberg::Vst::{BusDirections_::*, MediaTypes_::*, ProcessModes_::*, SymbolicSampleSizes_::*, *};
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper, Interface};

use dawcast_core::{Moment, Parameter, Strike};

use crate::message::{Attributes, Message};
use crate::module::{self, Module};
#[cfg(target_os = "linux")]
use crate::window::turns;
use crate::find::{Card, Class as Kind};
use crate::{Effect, Held, MAX_BLOCK, fade_out, notes_in};

#[cfg(target_os = "macos")]
const WINDOW: FIDString = kPlatformTypeNSView;
#[cfg(target_os = "linux")]
const WINDOW: FIDString = kPlatformTypeX11EmbedWindowID;
#[cfg(windows)]
const WINDOW: FIDString = kPlatformTypeHWND;

/// What a plugin sees of us.
#[derive(Default)]
struct Host {
    /// Knobs moved in the plugin's window, on their way to the part that processes sound.
    moved: Mutex<Vec<(ParamID, ParamValue)>>,
    /// What the sound part wants its window to show, such as meters.
    shown: Mutex<Vec<(ParamID, ParamValue)>>,
    touched: AtomicBool,
    size: Cell<Option<(f64, f64)>>,
}

impl Class for Host {
    #[cfg(not(target_os = "linux"))]
    type Interfaces = (IHostApplication, IComponentHandler, IPlugFrame);
    #[cfg(target_os = "linux")]
    type Interfaces = (IHostApplication, IComponentHandler, IPlugFrame, Linux::IRunLoop);
}

#[cfg(target_os = "linux")]
impl Linux::IRunLoopTrait for Host {
    unsafe fn registerEventHandler(&self, handler: *mut Linux::IEventHandler, fd: Linux::FileDescriptor) -> tresult {
        if unsafe { turns::add_file(handler, fd) } { kResultOk } else { kInvalidArgument }
    }
    unsafe fn unregisterEventHandler(&self, handler: *mut Linux::IEventHandler) -> tresult {
        if turns::remove_file(handler) { kResultOk } else { kInvalidArgument }
    }
    unsafe fn registerTimer(&self, handler: *mut Linux::ITimerHandler, milliseconds: Linux::TimerInterval) -> tresult {
        if unsafe { turns::add_timer(handler, milliseconds) } { kResultOk } else { kInvalidArgument }
    }
    unsafe fn unregisterTimer(&self, handler: *mut Linux::ITimerHandler) -> tresult {
        if turns::remove_timer(handler) { kResultOk } else { kInvalidArgument }
    }
}

impl IHostApplicationTrait for Host {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        let out = unsafe { &mut *name };
        out.fill(0);
        for (d, c) in out[..127].iter_mut().zip("Mcaster1DAWCast".encode_utf16()) {
            *d = c as _;
        }
        kResultOk
    }
    unsafe fn createInstance(&self, kind: *mut TUID, _: *mut TUID, obj: *mut *mut c_void) -> tresult {
        unsafe {
            *obj = match *kind {
                k if k == IMessage_iid => ComWrapper::new(Message::default()).to_com_ptr::<IMessage>().unwrap().into_raw().cast(),
                k if k == IAttributeList_iid => {
                    ComWrapper::new(Attributes::default()).to_com_ptr::<IAttributeList>().unwrap().into_raw().cast()
                }
                _ => null_mut(),
            };
            if (*obj).is_null() { kNotImplemented } else { kResultOk }
        }
    }
}

impl IComponentHandlerTrait for Host {
    unsafe fn beginEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        let mut moved = self.moved.lock().unwrap();
        moved.retain(|m| m.0 != id); // only the newest place counts
        moved.push((id, value));
        self.touched.store(true, Relaxed);
        kResultOk
    }
    unsafe fn endEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn restartComponent(&self, _: int32) -> tresult {
        self.touched.store(true, Relaxed); // such as another preset
        kResultOk
    }
}

impl IPlugFrameTrait for Host {
    unsafe fn resizeView(&self, view: *mut IPlugView, size: *mut ViewRect) -> tresult {
        unsafe {
            let r = &*size;
            self.size.set(Some(((r.right - r.left) as f64, (r.bottom - r.top) as f64)));
            vst3::ComRef::from_raw(view).map_or(kInvalidArgument, |v| v.onSize(size))
        }
    }
}

/// One knob's new places in a block, each with the sample it is valid from.
struct Queue(ParamID, Vec<(int32, ParamValue)>);

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.0
    }
    unsafe fn getPointCount(&self) -> int32 {
        self.1.len() as _
    }
    unsafe fn getPoint(&self, index: int32, offset: *mut int32, value: *mut ParamValue) -> tresult {
        let Some(p) = self.1.get(index as usize) else { return kInvalidArgument };
        unsafe { (*offset, *value) = *p };
        kResultOk
    }
    unsafe fn addPoint(&self, _: int32, _: ParamValue, _: *mut int32) -> tresult {
        kResultFalse
    }
}

struct Changes(Vec<ComWrapper<Queue>>);

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.0.len() as _
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        // Borrowed: the queue lives as long as this list.
        let q = self.0.get(index as usize).and_then(|q| q.as_com_ref::<IParamValueQueue>());
        q.map_or(null_mut(), |q| q.as_ptr())
    }
    unsafe fn addParameterData(&self, _: *const ParamID, _: *mut int32) -> *mut IParamValueQueue {
        null_mut()
    }
}

/// A value coming out of a block. Only the last one counts.
struct Shown(ParamID, Cell<Option<ParamValue>>);

impl Class for Shown {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Shown {
    unsafe fn getParameterId(&self) -> ParamID {
        self.0
    }
    unsafe fn getPointCount(&self) -> int32 {
        self.1.get().is_some() as _
    }
    unsafe fn getPoint(&self, index: int32, offset: *mut int32, value: *mut ParamValue) -> tresult {
        let Some(v) = self.1.get().filter(|_| index == 0) else { return kInvalidArgument };
        unsafe { (*offset, *value) = (0, v) };
        kResultOk
    }
    unsafe fn addPoint(&self, _: int32, value: ParamValue, index: *mut int32) -> tresult {
        self.1.set(Some(value));
        if !index.is_null() {
            unsafe { *index = 0 };
        }
        kResultOk
    }
}

/// Where a plugin puts such values.
#[derive(Default)]
struct Outcome(RefCell<Vec<ComWrapper<Shown>>>);

impl Class for Outcome {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for Outcome {
    unsafe fn getParameterCount(&self) -> int32 {
        self.0.borrow().len() as _
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        let all = self.0.borrow();
        all.get(index as usize).and_then(|q| q.as_com_ref::<IParamValueQueue>()).map_or(null_mut(), |q| q.as_ptr())
    }
    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut int32) -> *mut IParamValueQueue {
        let id = unsafe { *id };
        let mut all = self.0.borrow_mut();
        let at = all.iter().position(|q| q.0 == id).unwrap_or_else(|| {
            all.push(ComWrapper::new(Shown(id, Cell::new(None))));
            all.len() - 1
        });
        if !index.is_null() {
            unsafe { *index = at as _ };
        }
        all[at].as_com_ref::<IParamValueQueue>().unwrap().as_ptr()
    }
}

/// The notes of a block.
struct Events(Vec<Event>);

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        self.0.len() as _
    }
    unsafe fn getEvent(&self, index: int32, to: *mut Event) -> tresult {
        let Some(e) = self.0.get(index as usize) else { return kInvalidArgument };
        unsafe { *to = *e };
        kResultOk
    }
    unsafe fn addEvent(&self, _: *mut Event) -> tresult {
        kResultFalse
    }
}

fn event(s: &Strike) -> Event {
    use Event_::EventTypes_::*;
    let (pitch, velocity) = (s.key as i16, s.velocity as f32 / 127.0);
    let (kind, what) = if s.velocity > 0 {
        (kNoteOnEvent, Event__type0 { noteOn: NoteOnEvent { channel: 0, pitch, tuning: 0.0, velocity, length: 0, noteId: -1 } })
    } else {
        (kNoteOffEvent, Event__type0 { noteOff: NoteOffEvent { channel: 0, pitch, velocity: 0.0, noteId: -1, tuning: 0.0 } })
    };
    Event { busIndex: 0, sampleOffset: s.frame as _, ppqPosition: 0.0, flags: 0, r#type: kind as _, __field0: what }
}

/// In-memory stream, for a plugin's settings.
#[derive(Default)]
struct Memory(RefCell<(Vec<u8>, usize)>);

impl Memory {
    fn of(bytes: &[u8]) -> ComWrapper<Self> {
        ComWrapper::new(Self(RefCell::new((bytes.to_vec(), 0))))
    }
}

fn stream(m: &ComWrapper<Memory>) -> ComPtr<IBStream> {
    m.to_com_ptr::<IBStream>().unwrap()
}

impl Class for Memory {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Memory {
    unsafe fn read(&self, buffer: *mut c_void, bytes: int32, done: *mut int32) -> tresult {
        let mut s = self.0.borrow_mut();
        let n = (bytes.max(0) as usize).min(s.0.len().saturating_sub(s.1));
        unsafe {
            std::ptr::copy_nonoverlapping(s.0.as_ptr().add(s.1), buffer.cast(), n);
            if !done.is_null() {
                *done = n as int32;
            }
        }
        s.1 += n;
        kResultOk
    }
    unsafe fn write(&self, buffer: *mut c_void, bytes: int32, done: *mut int32) -> tresult {
        let mut s = self.0.borrow_mut();
        let n = bytes.max(0) as usize;
        let end = s.1 + n;
        if s.0.len() < end {
            s.0.resize(end, 0);
        }
        unsafe {
            let at = s.1;
            std::ptr::copy_nonoverlapping(buffer.cast::<u8>(), s.0.as_mut_ptr().add(at), n);
            if !done.is_null() {
                *done = n as int32;
            }
        }
        s.1 = end;
        kResultOk
    }
    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let mut s = self.0.borrow_mut();
        let base = match mode {
            0 => 0,
            1 => s.1 as i64,
            2 => s.0.len() as i64,
            _ => return kInvalidArgument,
        };
        s.1 = (base + pos).clamp(0, s.0.len() as i64) as usize;
        if !result.is_null() {
            unsafe { *result = s.1 as i64 };
        }
        kResultOk
    }
    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        unsafe { *pos = self.0.borrow().1 as i64 };
        kResultOk
    }
}

struct Audio {
    /// 0 until it is started.
    rate: f64,
    position: i64,
    held: Held,
    /// The knob that the plugin wants the pitch wheel to turn.
    wheel: Option<ParamID>,
    /// Channels of every input and output it is given. Effects get one of each.
    inputs: Vec<usize>,
    outputs: Vec<usize>,
}

pub struct Vst3Plugin {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: Option<ComPtr<IEditController>>,
    /// Set when the controller is an object of its own, which then needs its own shutdown.
    separate: bool,
    view: RefCell<Option<ComPtr<IPlugView>>>,
    instrument: bool,
    /// How it is to work: as fast as sound is heard, or not.
    mode: int32,
    audio: Mutex<Audio>,
    /// When sound last went through.
    busy: Mutex<Option<Instant>>,
    host: ComWrapper<Host>,
    choices: Vec<(String, String)>,
    _factory: ComPtr<IPluginFactory>,
    // Declared last: the code must stay loaded until every object above is gone.
    _module: Module,
}

fn ok(what: &str, r: tresult) -> Result<()> {
    ensure!(r == kResultOk, "VST3 {what} failed ({r:#x})");
    Ok(())
}

impl Vst3Plugin {
    /// Load the first effect, or instrument, in a `.vst3` bundle. Must be called on the main thread.
    pub fn load(id: &str, rate: f64, instrument: bool, offline: bool) -> Result<Self> {
        let (file, class) = crate::split_id(id);
        unsafe {
            let (module, factory) = module::load(Path::new(file))?;
            let factory = ComPtr::from_raw(factory).context("empty VST3 factory")?;

            let mut all = classes(&factory);
            all.retain(|c| c.2.iter().any(|k| k == "Instrument") == instrument);
            let what = if instrument { "instrument" } else { "effect" };
            let (cid, ..) = match class {
                Some(c) => all.iter().find(|e| class_text(&e.0).eq_ignore_ascii_case(c)).with_context(|| format!("the file no longer has this {what}"))?,
                None => all.first().with_context(|| format!("the file has no {what}"))?,
            };
            let cid = *cid;
            let named = |(cid, name, _): &(TUID, String, Vec<String>)| (format!("{file}|{}", class_text(cid)), name.clone());
            let choices = if all.len() > 1 { all.iter().map(named).collect() } else { Vec::new() };

            let host = ComWrapper::new(Host::default());
            let context = host.to_com_ptr::<IHostApplication>().unwrap();
            let context = context.as_ptr().cast::<FUnknown>();
            let component: ComPtr<IComponent> = create(&factory, &cid).context("could not create the effect")?;
            ok("initialize", component.initialize(context))?;
            let processor = component.cast::<IAudioProcessor>().context("not an audio effect")?;

            let mut separate = false;
            let controller = component.cast::<IEditController>().or_else(|| {
                let mut id: TUID = [0; 16];
                (component.getControllerClassId(&mut id) == kResultOk).then_some(())?;
                let c: ComPtr<IEditController> = create(&factory, &id)?;
                (c.initialize(context) == kResultOk).then_some(())?;
                separate = true;
                Some(c)
            });
            if let Some(c) = &controller {
                c.setComponentHandler(host.to_com_ptr::<IComponentHandler>().unwrap().as_ptr());
                if separate {
                    if let (Some(a), Some(b)) = (component.cast::<IConnectionPoint>(), c.cast::<IConnectionPoint>()) {
                        a.connect(b.as_ptr());
                        b.connect(a.as_ptr());
                    }
                    let state = ComWrapper::new(Memory::default());
                    let stream = state.to_com_ptr::<IBStream>().unwrap();
                    if component.getState(stream.as_ptr()) == kResultOk {
                        stream.seek(0, 0, null_mut());
                        c.setComponentState(stream.as_ptr());
                    }
                }
            }

            let p = Self {
                component,
                processor,
                controller,
                separate,
                view: RefCell::default(),
                instrument,
                mode: if offline { kOffline } else { kRealtime } as _,
                audio: Mutex::new(Audio { rate: 0.0, position: 0, held: Held::NOTHING, wheel: None, inputs: vec![2], outputs: vec![2] }),
                busy: Mutex::default(),
                host,
                choices,
                _factory: factory,
                _module: module,
            };
            p.prepare(rate)?;
            Ok(p)
        }
    }

    fn buses(&self, direction: BusDirection) -> Result<()> {
        unsafe {
            let count = self.component.getBusCount(kAudio as _, direction);
            ensure!(count > 0, "it isn't an effect with an input and an output");
            let mut info: BusInfo = std::mem::zeroed();
            ok("getBusInfo", self.component.getBusInfo(kAudio as _, direction, 0, &mut info))?;
            ensure!(info.channelCount == 2, "it doesn't work in stereo");
        }
        Ok(())
    }

    /// How many channels every input or output has.
    fn channels(&self, direction: BusDirection) -> Vec<usize> {
        let one = |i| unsafe {
            let mut info: BusInfo = std::mem::zeroed();
            self.component.getBusInfo(kAudio as _, direction, i, &mut info);
            info.channelCount.clamp(0, 64) as usize
        };
        unsafe { (0..self.component.getBusCount(kAudio as _, direction)).map(one).collect() }
    }
}

/// What a file offers, by loading it.
pub fn describe(file: &str) -> Result<Card> {
    unsafe {
        let (module, factory) = module::load(Path::new(file))?;
        let factory = ComPtr::from_raw(factory).context("empty VST3 factory")?;
        let mut info: PFactoryInfo = std::mem::zeroed();
        factory.getFactoryInfo(&mut info);
        let maker = CStr::from_ptr(info.vendor.as_ptr()).to_string_lossy().trim().to_owned();
        let classes = classes(&factory).into_iter().map(|(id, name, kinds)| Kind { id: class_text(&id), name, kinds }).collect();
        std::mem::forget((factory, module)); // the process ends here anyway
        Ok(Card { maker, classes })
    }
}

/// All effects and instruments of a file, in its own order, with what kinds they say they are.
unsafe fn classes(factory: &ComPtr<IPluginFactory>) -> Vec<(TUID, String, Vec<String>)> {
    let more = factory.cast::<IPluginFactory2>();
    let one = |i| unsafe {
        let mut info: PClassInfo = std::mem::zeroed();
        if factory.getClassInfo(i, &mut info) != kResultOk || CStr::from_ptr(info.category.as_ptr()) != c"Audio Module Class" {
            return None;
        }
        let mut said = Vec::new();
        let mut kinds: PClassInfo2 = std::mem::zeroed();
        if more.as_ref().is_some_and(|f| f.getClassInfo2(i, &mut kinds) == kResultOk) {
            said = CStr::from_ptr(kinds.subCategories.as_ptr()).to_string_lossy().split('|').map(str::to_owned).collect();
        }
        Some((info.cid, CStr::from_ptr(info.name.as_ptr()).to_string_lossy().into_owned(), said))
    };
    unsafe { (0..factory.countClasses()).filter_map(one).collect() }
}

/// As plugin makers write it, which is the same on every system. Windows keeps the first half in another order.
fn class_text(cid: &TUID) -> String {
    let order = if cfg!(windows) { [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15] } else { std::array::from_fn(|i| i) };
    order.iter().map(|i| format!("{:02X}", cid[*i] as u8)).collect()
}

unsafe fn create<I: Interface>(factory: &ComPtr<IPluginFactory>, cid: &TUID) -> Option<ComPtr<I>> {
    let mut obj = null_mut();
    unsafe {
        factory.createInstance(cid.as_ptr(), I::IID.as_ptr().cast(), &mut obj);
        ComPtr::from_raw(obj.cast())
    }
}

impl Effect for Vst3Plugin {
    fn choices(&self) -> Vec<(String, String)> {
        self.choices.clone()
    }

    fn latency(&self) -> u32 {
        unsafe { self.processor.getLatencySamples() }
    }

    fn prepare(&self, rate: f64) -> Result<()> {
        let mut audio = self.audio.lock().unwrap();
        if self.instrument {
            fade_out(&mut *audio, |a| &mut a.held, |a, l, r, notes| self.run(a, l, r, Moment::default(), notes))?;
            audio.wheel = self.controller.as_ref().and_then(|c| c.cast::<IMidiMapping>()).and_then(|m| {
                let mut id = 0;
                let found = unsafe { m.getMidiControllerAssignment(0, 0, ControllerNumbers_::kPitchBend as _, &mut id) };
                (found == kResultOk).then_some(id)
            });
        }
        unsafe {
            if audio.rate == 0.0 && self.instrument {
                let mut o = SpeakerArr::kStereo;
                self.processor.setBusArrangements(null_mut(), 0, &mut o, 1);
                (audio.inputs, audio.outputs) = (self.channels(kInput as _), self.channels(kOutput as _));
                ensure!(audio.outputs.first().is_some_and(|c| *c > 0), "it makes no sound");
            } else if audio.rate == 0.0 {
                let (mut i, mut o) = (SpeakerArr::kStereo, SpeakerArr::kStereo);
                self.processor.setBusArrangements(&mut i, 1, &mut o, 1);
                self.buses(kInput as _)?;
                self.buses(kOutput as _)?;
            } else {
                self.processor.setProcessing(0);
                self.component.setActive(0);
            }
            if audio.rate != rate {
                let mut setup = ProcessSetup {
                    processMode: self.mode,
                    symbolicSampleSize: kSample32 as _,
                    maxSamplesPerBlock: MAX_BLOCK as _,
                    sampleRate: rate,
                };
                ok("setupProcessing", self.processor.setupProcessing(&mut setup))?;
                if self.instrument {
                    self.component.activateBus(kEvent as _, kInput as _, 0, 1);
                } else {
                    self.component.activateBus(kAudio as _, kInput as _, 0, 1);
                }
                self.component.activateBus(kAudio as _, kOutput as _, 0, 1);
            }
            ok("setActive", self.component.setActive(1))?;
            self.processor.setProcessing(1);
        }
        (audio.rate, audio.position) = (rate, 0);
        Ok(())
    }

    /// Settings of the processor and of the editor, the first with its length in front.
    fn state(&self) -> Result<Vec<u8>> {
        // Moved knobs reach the processor with sound only. While none is playing, a silent block takes them there;
        // whatever it leaves behind is forgotten when playing starts.
        let idle = self.busy.lock().unwrap().is_none_or(|b| b.elapsed() > Duration::from_millis(200));
        if idle && !self.host.moved.lock().unwrap().is_empty() {
            let mut silence = [[0.0; MAX_BLOCK]; 2];
            let [l, r] = &mut silence;
            self.process(l, r, Moment::default(), &[])?;
            *self.busy.lock().unwrap() = None;
        }
        let (first, second) = (Memory::of(&[]), Memory::of(&[]));
        unsafe {
            ok("getState", self.component.getState(stream(&first).as_ptr()))?;
            if let Some(c) = self.controller.as_ref().filter(|_| self.separate) {
                c.getState(stream(&second).as_ptr());
            }
        }
        let first = std::mem::take(&mut first.0.borrow_mut().0);
        let mut all = (first.len() as u32).to_le_bytes().to_vec();
        all.extend(first);
        all.extend(&second.0.borrow().0);
        Ok(all)
    }

    fn restore(&self, state: &[u8]) -> Result<()> {
        let damaged = "the stored settings are damaged";
        let (length, rest) = state.split_first_chunk::<4>().context(damaged)?;
        let (first, second) = rest.split_at_checked(u32::from_le_bytes(*length) as usize).context(damaged)?;
        unsafe {
            ok("setState", self.component.setState(stream(&Memory::of(first)).as_ptr()))?;
            if let Some(c) = &self.controller {
                c.setComponentState(stream(&Memory::of(first)).as_ptr());
                if self.separate && !second.is_empty() {
                    c.setState(stream(&Memory::of(second)).as_ptr());
                }
            }
        }
        Ok(())
    }

    fn idle(&self) {
        let shown = std::mem::take(&mut *self.host.shown.lock().unwrap());
        for (id, value) in shown {
            if let Some(c) = &self.controller {
                unsafe { c.setParamNormalized(id, value) };
            }
        }
    }

    fn parameters(&self) -> Vec<Parameter> {
        let Some(c) = &self.controller else { return Vec::new() };
        let one = |i| unsafe {
            let mut info: ParameterInfo = std::mem::zeroed();
            let fits = c.getParameterInfo(i, &mut info) == kResultOk && info.flags & ParameterInfo_::ParameterFlags_::kCanAutomate as int32 != 0;
            let end = info.title.iter().position(|c| *c == 0).unwrap_or(info.title.len());
            fits.then(|| Parameter { id: info.id, name: String::from_utf16_lossy(&info.title[..end]), start: c.getParamNormalized(info.id) as f32 })
        };
        unsafe { (0..c.getParameterCount()).filter_map(one).collect() }
    }

    fn turn(&self, id: u32, value: f32) {
        // One list goes to the sound with the next block, the other to the window.
        for list in [&self.host.moved, &self.host.shown] {
            let mut list = list.lock().unwrap();
            list.retain(|m| m.0 != id);
            list.push((id, f64::from(value)));
        }
    }

    fn touched(&self) -> bool {
        self.host.touched.swap(false, Relaxed)
    }

    fn open(&self, parent: *mut c_void) -> Result<()> {
        unsafe {
            let c = self.controller.as_ref().context("the plugin has no window")?;
            let view = ComPtr::from_raw(c.createView(ViewType::kEditor)).context("the plugin has no window")?;
            ok("window support", view.isPlatformTypeSupported(WINDOW))?;
            view.setFrame(self.host.to_com_ptr::<IPlugFrame>().unwrap().as_ptr());
            // Windows has its programs draw larger on dense screens.
            #[cfg(windows)]
            if let Some(v) = view.cast::<IPlugViewContentScaleSupport>() {
                v.setContentScaleFactor(crate::window::density());
            }
            self.host.size.set(None);
            ok("attach", view.attached(parent, WINDOW))?;
            if self.host.size.get().is_none() {
                let mut r = ViewRect { left: 0, top: 0, right: 0, bottom: 0 };
                view.getSize(&mut r);
                self.host.size.set(Some(((r.right - r.left) as f64, (r.bottom - r.top) as f64)));
            }
            *self.view.borrow_mut() = Some(view);
        }
        Ok(())
    }

    fn close(&self) {
        if let Some(v) = self.view.borrow_mut().take() {
            unsafe {
                v.setFrame(null_mut());
                v.removed();
            }
        }
    }

    fn size(&self) -> Option<(f64, f64)> {
        self.host.size.get()
    }

    fn process(&self, left: &mut [f32], right: &mut [f32], at: Moment, notes: &[Strike]) -> Result<()> {
        self.run(&mut self.audio.lock().unwrap(), left, right, at, notes)
    }
}

/// Silent channels of an input or output, and where they are.
fn channels_of(count: usize, frames: usize) -> (Vec<Vec<f32>>, Vec<*mut f32>) {
    let mut sound = vec![vec![0.0; frames]; count];
    let places = sound.iter_mut().map(|c| c.as_mut_ptr()).collect();
    (sound, places)
}

impl Vst3Plugin {
    fn run(&self, audio: &mut Audio, left: &mut [f32], right: &mut [f32], mut at: Moment, notes: &[Strike]) -> Result<()> {
        audio.held.notes(notes);
        let mut done = 0;
        *self.busy.lock().unwrap() = Some(Instant::now());
        for (l, r) in left.chunks_mut(MAX_BLOCK).zip(right.chunks_mut(MAX_BLOCK)) {
            let n = l.len();
            // Every input and output gets room, also those that aren't used: some plugins write to all.
            let mut ins: Vec<_> = audio.inputs.iter().map(|c| channels_of(*c, n)).collect();
            let mut outs: Vec<_> = audio.outputs.iter().map(|c| channels_of(*c, n)).collect();
            if !self.instrument {
                for (to, from) in ins[0].0.iter_mut().zip([&*l, &*r]) {
                    to.copy_from_slice(from);
                }
            }
            let (wheel, keys): (Vec<Strike>, Vec<Strike>) = notes_in(notes, done, n).into_iter().partition(|s| s.bend().is_some());
            let events = ComWrapper::new(Events(keys.iter().map(event).collect()));
            done += n;
            let bus = |(_, p): &mut (Vec<Vec<f32>>, Vec<*mut f32>)| AudioBusBuffers {
                numChannels: p.len() as _,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 { channelBuffers32: p.as_mut_ptr() },
            };
            let moved = std::mem::take(&mut *self.host.moved.lock().unwrap());
            let mut queues: Vec<Queue> = moved.into_iter().map(|(id, v)| Queue(id, vec![(0, v)])).collect();
            if let Some(id) = audio.wheel.filter(|_| !wheel.is_empty()) {
                let place = |s: &Strike| (s.frame as int32, ((s.key as u32 & 127) << 7 | s.velocity as u32) as f64 / 16383.0);
                queues.retain(|q| q.0 != id);
                queues.push(Queue(id, wheel.iter().map(place).collect()));
            }
            let changes = ComWrapper::new(Changes(queues.into_iter().map(ComWrapper::new).collect()));
            let outcome = ComWrapper::new(Outcome::default());
            let (mut i, mut o): (Vec<_>, Vec<_>) = (ins.iter_mut().map(bus).collect(), outs.iter_mut().map(bus).collect());
            unsafe {
                let mut context: ProcessContext = std::mem::zeroed();
                context.sampleRate = audio.rate;
                context.projectTimeSamples = (at.time * audio.rate).round() as i64;
                context.continousTimeSamples = audio.position;
                context.tempo = at.tempo;
                (context.projectTimeMusic, context.barPositionMusic) = (at.quarters, at.bar);
                (context.timeSigNumerator, context.timeSigDenominator) = (at.meter.beats as i32, at.meter.unit as i32);
                {
                    use ProcessContext_::StatesAndFlags_::*;
                    let known = kTempoValid | kProjectTimeMusicValid | kBarPositionValid | kTimeSigValid | kContTimeValid;
                    context.state = (known | if at.playing { kPlaying } else { 0 }) as _;
                }
                let mut data: ProcessData = std::mem::zeroed();
                data.processMode = self.mode;
                data.symbolicSampleSize = kSample32 as _;
                data.numSamples = n as _;
                (data.numInputs, data.numOutputs) = (i.len() as _, o.len() as _);
                (data.inputs, data.outputs) = (i.as_mut_ptr(), o.as_mut_ptr());
                data.inputEvents = events.as_com_ref::<IEventList>().unwrap().as_ptr();
                data.inputParameterChanges = changes.as_com_ref::<IParameterChanges>().unwrap().as_ptr();
                data.outputParameterChanges = outcome.as_com_ref::<IParameterChanges>().unwrap().as_ptr();
                data.processContext = &mut context;
                ok("process", self.processor.process(&mut data))?;
            }
            let sound = &outs[0].0;
            l.copy_from_slice(&sound[0]);
            r.copy_from_slice(sound.get(1).unwrap_or(&sound[0]));
            let outcome = outcome.0.borrow();
            if !outcome.is_empty() {
                let mut shown = self.host.shown.lock().unwrap();
                for (id, value) in outcome.iter().filter_map(|q| Some((q.0, q.1.get()?))) {
                    shown.retain(|s| s.0 != id);
                    shown.push((id, value));
                }
            }
            audio.held.sound(l, r);
            audio.position += n as i64;
            at = at.later(n as f64 / audio.rate);
        }
        Ok(())
    }
}

impl Drop for Vst3Plugin {
    fn drop(&mut self) {
        self.close();
        unsafe {
            self.processor.setProcessing(0);
            self.component.setActive(0);
            if let Some(c) = self.controller.as_ref().filter(|_| self.separate) {
                if let (Some(a), Some(b)) = (self.component.cast::<IConnectionPoint>(), c.cast::<IConnectionPoint>()) {
                    a.disconnect(b.as_ptr());
                    b.disconnect(a.as_ptr());
                }
                c.terminate();
            }
            self.component.terminate();
        }
    }
}
