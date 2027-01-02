// SPDX-License-Identifier: GPL-3.0-or-later
//! Drivers for tests, behind the same table of functions as a real one. Their "device" is a thread that keeps
//! time, sends a counted sound in, and keeps what is played.

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Result, bail};

use super::abi::*;
use super::{Driver, PREFIX};

pub const BLOCK: i32 = 64;
/// Drivers that exist, and calls of `start` so far.
pub static ALIVE: AtomicI32 = AtomicI32::new(0);
pub static STARTS: AtomicU32 = AtomicU32::new(0);
pub static PANELS: AtomicU32 = AtomicU32::new(0);
/// Left and right of what the device was given to play.
pub static PLAYED: Mutex<Vec<[f32; 2]>> = Mutex::new(Vec::new());
/// Something for the device to tell the app, as `asioMessage`, or a new sample rate.
pub static SAY: AtomicI32 = AtomicI32::new(0);
pub static RATE: AtomicU32 = AtomicU32::new(48_000);

/// There is one device, so tests that use it take turns.
pub fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    PLAYED.lock().unwrap().clear();
    RATE.store(48_000, SeqCst);
    SAY.store(0, SeqCst);
    turn
}

/// The sound that comes in on a channel: whole steps that every format can hold.
pub fn sound(frame: u64, channel: usize) -> f32 {
    ((frame % 997) as f32 - 498.0) / 1024.0 + channel as f32 / 32_768.0
}

struct Kind {
    class: &'static str,
    name: &'static str,
    ins: i32,
    outs: i32,
    format: i32,
}

const KINDS: [Kind; 5] = [
    Kind {
        class: "{1}",
        name: "One",
        ins: 2,
        outs: 4,
        format: 18,
    },
    Kind {
        class: "{2}",
        name: "Two",
        ins: 3,
        outs: 1,
        format: 17,
    },
    Kind {
        class: "{3}",
        name: "No rate",
        ins: 2,
        outs: 2,
        format: 18,
    },
    Kind {
        class: "{4}",
        name: "Unplugged",
        ins: 2,
        outs: 2,
        format: 18,
    },
    Kind {
        class: "{5}",
        name: "Only out",
        ins: 0,
        outs: 2,
        format: 19,
    },
];

pub fn drivers() -> Vec<Driver> {
    KINDS
        .iter()
        .map(|k| Driver {
            id: format!("{PREFIX}{}", k.class),
            name: k.name.into(),
        })
        .collect()
}

#[repr(C)]
struct Fake {
    object: Object,
    kind: &'static Kind,
    memory: Vec<Vec<u64>>,
    buffers: Vec<BufferInfo>,
    callbacks: *const Callbacks,
    device: Option<JoinHandle<()>>,
}

static RUN: AtomicBool = AtomicBool::new(false);

/// What the device's thread needs.
struct Parts {
    kind: &'static Kind,
    buffers: Vec<BufferInfo>,
    callbacks: *const Callbacks,
}
unsafe impl Send for Parts {}

fn me<'a>(this: This) -> &'a mut Fake {
    unsafe { &mut *this.cast::<Fake>() }
}

pub fn load(class: &str) -> Result<This> {
    let Some(kind) = KINDS.iter().find(|k| k.class == class) else {
        bail!("no such driver");
    };
    ALIVE.fetch_add(1, SeqCst);
    let fake = Fake {
        object: Object { table: &TABLE },
        kind,
        memory: Vec::new(),
        buffers: Vec::new(),
        callbacks: std::ptr::null(),
        device: None,
    };
    Ok(Box::into_raw(Box::new(fake)).cast())
}

fn device(p: Parts) {
    let format = Format::from_code(p.kind.format).unwrap();
    let c = unsafe { &*p.callbacks };
    let mut frame = 0u64;
    let mut half = 0;
    let begun = std::time::Instant::now();
    while RUN.load(SeqCst) {
        match SAY.swap(0, SeqCst) {
            0 => {}
            -1 => (c.rate_changed)(RATE.load(SeqCst) as f64),
            what => {
                assert_eq!(
                    (c.message)(
                        about::SUPPORTED,
                        what,
                        std::ptr::null_mut(),
                        std::ptr::null_mut()
                    ),
                    YES
                );
                (c.message)(what, 0, std::ptr::null_mut(), std::ptr::null_mut());
            }
        }
        for b in p.buffers.iter().filter(|b| b.is_input != 0) {
            let value = |i| sound(frame + i as u64, b.channel as usize);
            unsafe { format.write(b.halves[half], BLOCK as usize, value) };
        }
        (c.switch)(half as i32, 1);
        let mut out = [[0f32; 2]; BLOCK as usize];
        for b in p.buffers.iter().filter(|b| b.is_input == 0) {
            let keep = |i: usize, v| out[i][b.channel as usize] = v;
            unsafe { format.read(b.halves[half], BLOCK as usize, keep) };
        }
        PLAYED.lock().unwrap().extend(out);
        frame += BLOCK as u64;
        half ^= 1;
        // As a real one: on time on average.
        let due = Duration::from_secs_f64(frame as f64 / 48_000.0);
        std::thread::sleep(due.saturating_sub(begun.elapsed()));
    }
}

unsafe extern "system" fn query(_: This, _: *const c_void, _: *mut *mut c_void) -> i32 {
    -1
}
unsafe extern "system" fn add_ref(_: This) -> u32 {
    2
}
unsafe extern "system" fn release(this: This) -> u32 {
    assert!(me(this).device.is_none(), "released while running");
    drop(unsafe { Box::from_raw(this.cast::<Fake>()) });
    ALIVE.fetch_sub(1, SeqCst);
    0
}
unsafe extern "system" fn init(this: This, _: *mut c_void) -> i32 {
    (me(this).kind.name != "Unplugged") as i32
}
unsafe extern "system" fn driver_name(_: This, _: *mut c_char) {}
unsafe extern "system" fn driver_version(_: This) -> i32 {
    1
}
unsafe extern "system" fn error_message(this: This, to: *mut c_char) {
    if me(this).kind.name == "Unplugged" {
        for (n, c) in b"plug it in\0".iter().enumerate() {
            unsafe { *to.add(n) = *c as c_char };
        }
    }
}
unsafe extern "system" fn start(this: This) -> i32 {
    let me = me(this);
    STARTS.fetch_add(1, SeqCst);
    RUN.store(true, SeqCst);
    let parts = Parts {
        kind: me.kind,
        buffers: me.buffers.clone(),
        callbacks: me.callbacks,
    };
    me.device = Some(std::thread::spawn(move || device(parts)));
    OK
}
unsafe extern "system" fn stop(this: This) -> i32 {
    RUN.store(false, SeqCst);
    if let Some(d) = me(this).device.take() {
        d.join().unwrap();
    }
    OK
}
unsafe extern "system" fn channels(this: This, ins: *mut i32, outs: *mut i32) -> i32 {
    unsafe { (*ins, *outs) = (me(this).kind.ins, me(this).kind.outs) };
    OK
}
unsafe extern "system" fn latencies(_: This, ins: *mut i32, outs: *mut i32) -> i32 {
    unsafe { (*ins, *outs) = (BLOCK + 20, 2 * BLOCK) };
    OK
}
unsafe extern "system" fn buffer_size(
    _: This,
    least: *mut i32,
    most: *mut i32,
    block: *mut i32,
    step: *mut i32,
) -> i32 {
    unsafe { (*least, *most, *block, *step) = (32, 2048, BLOCK, -1) };
    OK
}
unsafe extern "system" fn can_rate(_: This, _: f64) -> i32 {
    OK
}
unsafe extern "system" fn rate(this: This, to: *mut f64) -> i32 {
    if me(this).kind.name == "No rate" {
        return -995;
    }
    unsafe { *to = RATE.load(SeqCst) as f64 };
    OK
}
unsafe extern "system" fn set_rate(_: This, _: f64) -> i32 {
    panic!("the sample rate must never be set");
}
unsafe extern "system" fn clocks(_: This, _: *mut c_void, _: *mut i32) -> i32 {
    -1000
}
unsafe extern "system" fn set_clock(_: This, _: i32) -> i32 {
    panic!("the clock must never be set");
}
unsafe extern "system" fn position(_: This, _: *mut c_void, _: *mut c_void) -> i32 {
    -1000
}
unsafe extern "system" fn channel(this: This, info: *mut ChannelInfo) -> i32 {
    unsafe { (*info).sample = me(this).kind.format };
    OK
}
unsafe extern "system" fn create(
    this: This,
    buffers: *mut BufferInfo,
    count: i32,
    block: i32,
    callbacks: *const Callbacks,
) -> i32 {
    let me = me(this);
    assert_eq!(block, BLOCK);
    let buffers = unsafe { std::slice::from_raw_parts_mut(buffers, count as usize) };
    for b in buffers.iter_mut() {
        for half in &mut b.halves {
            // Full of what an app must not let through.
            let mut m = vec![0x3F3F_3F3F_3F3F_3F3F_u64; BLOCK as usize];
            *half = m.as_mut_ptr().cast();
            me.memory.push(m);
        }
    }
    me.buffers = buffers.to_vec();
    me.callbacks = callbacks;
    OK
}
unsafe extern "system" fn dispose(this: This) -> i32 {
    assert!(me(this).device.is_none(), "memory taken away while running");
    me(this).memory.clear();
    OK
}
unsafe extern "system" fn panel(_: This) -> i32 {
    PANELS.fetch_add(1, SeqCst);
    OK
}
unsafe extern "system" fn future(_: This, _: i32, _: *mut c_void) -> i32 {
    -1000
}
unsafe extern "system" fn output_ready(_: This) -> i32 {
    OK
}

static TABLE: Table = Table {
    query,
    add_ref,
    release,
    init,
    driver_name,
    driver_version,
    error_message,
    start,
    stop,
    channels,
    latencies,
    buffer_size,
    can_rate,
    rate,
    set_rate,
    clocks,
    set_clock,
    position,
    channel,
    create,
    dispose,
    panel,
    future,
    output_ready,
};
