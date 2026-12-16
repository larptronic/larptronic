//! Fast mode: a sketch compiled to wasm32 against the HAL in `toolchain/`, run in wasmi.
//!
//! Virtual CPU time = fuel consumed × `ps_per_fuel`. Every HAL call that touches the
//! outside world pauses the sketch (resumable host trap) and is returned to the caller as a
//! [`Step::Request`]; the caller services it at that virtual time and resumes with
//! [`FastBoard::respond`]. Long computations are preempted with resumable out-of-fuel.
//! Interrupts: the caller reports pin edges with [`FastBoard::interrupt`]; the handler runs
//! as a second resumable call (through the firmware's `lt_isr` export) on top of the paused
//! main one, at the next slice or host-call boundary. Board timers (`timer_set`) are kept
//! here: they cut a `delay()` short at their deadline and queue their handler the same way.
//! shortcut: latency up to one slice (2.5 ms on the Uno) inside a busy loop; shorten the
//! slice while handlers are attached if a sketch needs tighter timing.

use sim_core::{DETACH, PS_PER_US, SimTime};
pub use sim_core::{Request, Step};
use std::collections::BTreeMap;
use std::fmt;
use wasmi::{
    Caller, Config, Engine, Error, Extern, Linker, Memory, Module, Store, TypedFunc,
    TypedResumableCall, TypedResumableCallHostTrap, TypedResumableCallOutOfFuel, Val,
};

#[derive(Debug, Clone, Copy)]
pub struct BoardProfile {
    /// Virtual time charged per unit of wasmi fuel (≈ per wasm instruction).
    pub ps_per_fuel: SimTime,
}

/// ATmega328P @ 16 MHz, assuming ≈ 2 AVR cycles per wasm instruction.
/// shortcut: uncalibrated constant; calibrate against the accurate AVR core (M1a).
pub const UNO: BoardProfile = BoardProfile {
    ps_per_fuel: 125_000,
};

/// ESP32 running the MicroPython firmware (Asyncify + spilled pointers inflate the
/// instruction count). Set so a bigint-heavy `for` loop takes about as long as on a 240 MHz
/// ESP32 (≈10× faster than 5 ns/instruction measured against published timings).
/// shortcut: rough calibration from one benchmark; measure on real boards (M1a).
pub const ESP32: BoardProfile = BoardProfile { ps_per_fuel: 500 };

const SLICE: u64 = 20_000;

#[derive(Debug, Clone)]
enum Trap {
    Io(Request),
    Delay(SimTime),
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "hal trap {self:?}")
    }
}
impl wasmi::errors::HostError for Trap {}

struct Host {
    /// Virtual time at the start of the current slice.
    time: SimTime,
    ps_per_fuel: SimTime,
    /// Fuel granted for the current slice.
    slice: u64,
    /// `interrupts()` / `noInterrupts()`.
    irq_on: bool,
    /// Attached handlers: firmware pin → function table index.
    handlers: BTreeMap<u8, u32>,
    /// Running timers by id.
    timers: BTreeMap<u32, Timer>,
    /// A handler asked (`irq_wake`) to end the main call's `delay()` when it returns.
    wake: bool,
}

/// A board timer: its handler, next deadline and period (`None`: one shot).
#[derive(Debug, Clone, Copy)]
struct Timer {
    f: u32,
    next: SimTime,
    period: Option<SimTime>,
}

/// What a queued interrupt is for: a pin, or a timer (id, handler).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Irq {
    Pin(u8),
    Timer(u32, u32),
}

enum Pending {
    Start,
    /// An interrupt handler (function table index) about to start.
    Isr(u32),
    Host(TypedResumableCallHostTrap<()>),
    Fuel(TypedResumableCallOutOfFuel<()>),
    Halted(String),
}

/// One call in progress: the main one (setup/loop) or an interrupt handler above it.
struct Frame {
    pending: Pending,
    /// Inside `delay()`: when it ends. An interrupt can run before that.
    delay_end: Option<SimTime>,
}

pub struct FastBoard {
    store: Store<Host>,
    memory: Option<Memory>,
    setup: TypedFunc<(), ()>,
    loop_fn: TypedFunc<(), ()>,
    isr: Option<TypedFunc<i32, ()>>,
    setup_done: bool,
    /// `frames[0]` is the main call; `frames[1]`, if any, the running interrupt handler.
    frames: Vec<Frame>,
    /// Pins whose interrupt is pending (the AVR's flags: one per pin, served in order).
    queued: Vec<Irq>,
    answer: Option<i32>,
}

fn e(err: impl fmt::Display) -> String {
    err.to_string()
}

fn trap<T>(t: Trap) -> Result<T, Error> {
    Err(Error::host(t))
}

impl FastBoard {
    pub fn new(wasm: &[u8], profile: BoardProfile) -> Result<Self, String> {
        Self::with_script(wasm, profile, None)
    }

    /// For interpreter firmware (MicroPython): `script` is copied into the buffer the firmware
    /// exports as `lt_script` (capacity `lt_script_cap`, NUL-terminated) before it starts.
    pub fn with_script(
        wasm: &[u8],
        profile: BoardProfile,
        script: Option<&[u8]>,
    ) -> Result<Self, String> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, wasm).map_err(|e| format!("invalid sketch module: {e}"))?;
        let mut store = Store::new(
            &engine,
            Host {
                time: 0,
                ps_per_fuel: profile.ps_per_fuel,
                slice: SLICE,
                irq_on: true,
                handlers: BTreeMap::new(),
                timers: BTreeMap::new(),
                wake: false,
            },
        );
        let mut linker = <Linker<Host>>::new(&engine);
        let io = |r: Request| trap::<()>(Trap::Io(r));
        let ioi = |r: Request| trap::<i32>(Trap::Io(r));
        linker
            .func_wrap(
                "hal",
                "pin_mode",
                move |_: Caller<Host>, pin: i32, mode: i32| {
                    io(Request::PinMode {
                        pin: pin as u8,
                        mode: mode as u8,
                    })
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "digital_write",
                move |_: Caller<Host>, pin: i32, v: i32| {
                    io(Request::DigitalWrite {
                        pin: pin as u8,
                        high: v != 0,
                    })
                },
            )
            .map_err(e)?
            .func_wrap("hal", "digital_read", move |_: Caller<Host>, pin: i32| {
                ioi(Request::DigitalRead { pin: pin as u8 })
            })
            .map_err(e)?
            .func_wrap("hal", "analog_read", move |_: Caller<Host>, pin: i32| {
                ioi(Request::AnalogRead { pin: pin as u8 })
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "analog_write",
                move |_: Caller<Host>, pin: i32, value: i32| {
                    io(Request::AnalogWrite {
                        pin: pin as u8,
                        value,
                    })
                },
            )
            .map_err(e)?
            // serial_*: port 0, kept for firmware built before the uart_* imports.
            .func_wrap("hal", "serial_available", move |_: Caller<Host>| {
                ioi(Request::UartAvailable { port: 0 })
            })
            .map_err(e)?
            .func_wrap("hal", "serial_read", move |_: Caller<Host>| {
                ioi(Request::UartRead { port: 0 })
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "uart_begin",
                move |_: Caller<Host>, port: i32, baud: i32| {
                    io(Request::UartBegin {
                        port: port as u8,
                        baud: baud.max(0) as u32,
                    })
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "uart_available",
                move |_: Caller<Host>, port: i32| ioi(Request::UartAvailable { port: port as u8 }),
            )
            .map_err(e)?
            .func_wrap("hal", "uart_read", move |_: Caller<Host>, port: i32| {
                ioi(Request::UartRead { port: port as u8 })
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "spi_transfer",
                move |_: Caller<Host>, sck: i32, mosi: i32, miso: i32, byte: i32| {
                    ioi(Request::SpiTransfer {
                        sck: sck as u8,
                        mosi: mosi as u8,
                        miso: miso as u8,
                        byte: byte as u8,
                    })
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "attach_interrupt",
                move |mut caller: Caller<Host>, pin: i32, mode: i32, f: i32| {
                    let (pin, mode) = (pin as u8, mode as u8);
                    let h = &mut caller.data_mut().handlers;
                    if mode == DETACH {
                        h.remove(&pin);
                    } else {
                        h.insert(pin, f as u32);
                    }
                    io(Request::AttachInterrupt { pin, mode })
                },
            )
            .map_err(e)?
            .func_wrap("hal", "irq_enable", |mut caller: Caller<Host>, on: i32| {
                caller.data_mut().irq_on = on != 0;
            })
            .map_err(e)?
            .func_wrap("hal", "irq_wake", |mut caller: Caller<Host>| {
                caller.data_mut().wake = true;
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "timer_set",
                |mut caller: Caller<Host>, id: i32, period_us: i64, periodic: i32, f: i32| {
                    let used = caller.data().slice - caller.get_fuel()?;
                    let h = caller.data_mut();
                    let (id, period) = (id as u32, period_us.max(0) as u64 * PS_PER_US);
                    if period == 0 {
                        h.timers.remove(&id);
                    } else {
                        let next = h.time + used * h.ps_per_fuel + period;
                        let period = (periodic != 0).then_some(period);
                        h.timers.insert(
                            id,
                            Timer {
                                f: f as u32,
                                next,
                                period,
                            },
                        );
                    }
                    Ok(())
                },
            )
            .map_err(e)?
            .func_wrap("hal", "delay_us", |_: Caller<Host>, us: i64| {
                trap::<()>(Trap::Delay(us.max(0) as u64 * PS_PER_US))
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "micros",
                |caller: Caller<Host>| -> Result<i64, Error> {
                    let h = caller.data();
                    let used = h.slice - caller.get_fuel()?;
                    Ok(((h.time + used * h.ps_per_fuel) / PS_PER_US) as i64)
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "i2c_start",
                move |_: Caller<Host>, sda: i32, scl: i32, addr: i32, read: i32| {
                    ioi(Request::I2cStart {
                        sda: sda as u8,
                        scl: scl as u8,
                        addr: (addr & 0x7f) as u8,
                        read: read != 0,
                    })
                },
            )
            .map_err(e)?
            .func_wrap("hal", "i2c_write", move |_: Caller<Host>, byte: i32| {
                ioi(Request::I2cWrite { byte: byte as u8 })
            })
            .map_err(e)?
            .func_wrap("hal", "i2c_read", move |_: Caller<Host>, ack: i32| {
                ioi(Request::I2cRead { ack: ack != 0 })
            })
            .map_err(e)?
            .func_wrap("hal", "i2c_stop", move |_: Caller<Host>| {
                io(Request::I2cStop)
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "pwm_write",
                move |_: Caller<Host>, pin: i32, period_ns: i32, high_ns: i32| {
                    io(Request::PwmWrite {
                        pin: pin as u8,
                        period_ns: period_ns.max(0) as u32,
                        high_ns: high_ns.max(0) as u32,
                    })
                },
            )
            .map_err(e)?
            .func_wrap("hal", "radio_mac", move |_: Caller<Host>, ptr: i32| {
                io(Request::RadioMac { ptr: ptr as u32 })
            })
            .map_err(e)?
            .func_wrap("hal", "radio_active", move |_: Caller<Host>, on: i32| {
                io(Request::RadioActive { on: on != 0 })
            })
            .map_err(e)?
            .func_wrap("hal", "radio_available", move |_: Caller<Host>| {
                ioi(Request::RadioAvailable)
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "radio_recv",
                move |_: Caller<Host>, ptr: i32, cap: i32| {
                    ioi(Request::RadioRecv {
                        ptr: ptr as u32,
                        cap: cap.max(0) as u32,
                    })
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "radio_send",
                |caller: Caller<Host>, peer: i32, ptr: i32, len: i32| -> Result<i32, Error> {
                    let mac = guest_bytes(&caller, peer, 6)?;
                    let data = guest_bytes(&caller, ptr, len)?;
                    trap(Trap::Io(Request::RadioSend {
                        peer: mac.try_into().expect("6 bytes"),
                        data,
                    }))
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "serial_write",
                |caller: Caller<Host>, ptr: i32, len: i32| -> Result<(), Error> {
                    let bytes = guest_bytes(&caller, ptr, len)?;
                    trap(Trap::Io(Request::UartWrite { port: 0, bytes }))
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "uart_write",
                |caller: Caller<Host>, port: i32, ptr: i32, len: i32| -> Result<(), Error> {
                    let bytes = guest_bytes(&caller, ptr, len)?;
                    trap(Trap::Io(Request::UartWrite {
                        port: port as u8,
                        bytes,
                    }))
                },
            )
            .map_err(e)?;
        store.set_fuel(u64::MAX / 2).map_err(e)?;
        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| format!("link failed: {e}"))?;
        if let Some(src) = script {
            let mem = instance
                .get_memory(&store, "memory")
                .ok_or("firmware exports no memory")?;
            let addr = |name: &str| {
                instance
                    .get_global(&store, name)
                    .and_then(|g| g.get(&store).i32())
                    .map(|a| a as u32 as usize)
                    .ok_or(format!("firmware takes no script (no `{name}` export)"))
            };
            let (buf, cap_at) = (addr("lt_script")?, addr("lt_script_cap")?);
            let mut cap = [0; 4];
            mem.read(&store, cap_at, &mut cap).map_err(e)?;
            let cap = u32::from_le_bytes(cap) as usize;
            if src.len() >= cap || src.contains(&0) {
                return Err(format!(
                    "script must be text of at most {} bytes (got {})",
                    cap.saturating_sub(1),
                    src.len()
                ));
            }
            mem.write(&mut store, buf, src).map_err(e)?;
            mem.write(&mut store, buf + src.len(), &[0]).map_err(e)?;
        }
        if let Ok(ctors) = instance.get_typed_func::<(), ()>(&store, "__wasm_call_ctors") {
            ctors
                .call(&mut store, ())
                .map_err(|e| format!("static constructors failed: {e}"))?;
        }
        let setup = instance
            .get_typed_func(&store, "setup")
            .map_err(|_| "sketch has no setup()".to_string())?;
        let loop_fn = instance
            .get_typed_func(&store, "loop")
            .map_err(|_| "sketch has no loop()".to_string())?;
        let memory = instance.get_memory(&store, "memory");
        let isr = instance.get_typed_func(&store, "lt_isr").ok();
        Ok(Self {
            memory,
            store,
            setup,
            loop_fn,
            isr,
            setup_done: false,
            frames: vec![Frame {
                pending: Pending::Start,
                delay_end: None,
            }],
            queued: vec![],
            answer: None,
        })
    }

    pub fn time(&self) -> SimTime {
        self.store.data().time
    }

    /// Writes into the firmware's memory while it waits on a [`Request`] (radio frames, MAC).
    pub fn write_memory(&mut self, ptr: u32, bytes: &[u8]) -> Result<(), String> {
        let mem = self.memory.ok_or("firmware exports no memory")?;
        mem.write(&mut self.store, ptr as usize, bytes).map_err(e)
    }

    /// Answer the last value-returning [`Request`].
    pub fn respond(&mut self, value: i32) {
        self.answer = Some(value);
    }

    /// An edge on `pin` at virtual time `at`: queues its handler, if one is attached.
    /// Returns whether one was queued; the caller then runs the board again at once. A board
    /// inside `delay()` takes the interrupt at `at`; one that has run ahead, when it stops.
    pub fn interrupt(&mut self, at: SimTime, pin: u8) -> bool {
        let irq = Irq::Pin(pin);
        if !self.store.data().handlers.contains_key(&pin) || self.queued.contains(&irq) {
            return false;
        }
        self.queued.push(irq);
        let h = self.store.data_mut();
        if self.frames.iter().any(|f| f.delay_end.is_some()) {
            h.time = h.time.max(at);
        }
        true
    }

    fn next_timer(&self) -> Option<SimTime> {
        self.store.data().timers.values().map(|t| t.next).min()
    }

    /// When a board waiting until `t` must run again: then, or at an earlier timer deadline.
    fn wait_until(&self, t: SimTime) -> SimTime {
        let now = self.store.data().time;
        self.next_timer().map_or(t, |n| n.min(t)).max(now)
    }

    /// Queues the handlers of timers due by now and moves their deadlines on.
    fn fire_timers(&mut self) {
        let h = self.store.data_mut();
        for (&id, t) in h.timers.iter() {
            let queued = self
                .queued
                .iter()
                .any(|q| matches!(q, Irq::Timer(i, _) if *i == id));
            if t.next <= h.time && !queued {
                self.queued.push(Irq::Timer(id, t.f));
            }
        }
        let now = h.time;
        h.timers.retain(|_, t| match t.period {
            _ if t.next > now => true,
            Some(p) => {
                // A late board skips the periods it missed, as a hardware timer's flag would.
                t.next += p * ((now - t.next) / p + 1);
                true
            }
            None => false,
        });
    }

    /// Runs the sketch until it needs the outside world, waits, or exhausts its slice.
    pub fn run(&mut self) -> Step {
        if let Pending::Halted(msg) = &self.frames[0].pending {
            return Step::Halted(msg.clone());
        }
        // Inside the main call's delay: on to a timer deadline before its end, unless an
        // interrupt already set the time.
        if let (1, Some(end), true) = (
            self.frames.len(),
            self.frames[0].delay_end,
            self.queued.is_empty(),
        ) {
            let t = self.next_timer().filter(|&t| t < end).unwrap_or(end);
            let h = self.store.data_mut();
            h.time = h.time.max(t);
        }
        self.fire_timers();
        // Interrupts nest no deeper than one handler, wait while disabled, and never come
        // between a request and the answer the main call is about to get.
        if self.frames.len() == 1
            && self.answer.is_none()
            && self.store.data().irq_on
            && self.isr.is_some()
        {
            while !self.queued.is_empty() {
                let f = match self.queued.remove(0) {
                    Irq::Pin(pin) => self.store.data().handlers.get(&pin).copied(),
                    Irq::Timer(_, f) => Some(f),
                };
                if let Some(f) = f {
                    self.frames.push(Frame {
                        pending: Pending::Isr(f),
                        delay_end: None,
                    });
                    break;
                }
            }
        }
        let depth = self.frames.len() - 1;
        let frame = &mut self.frames[depth];
        if let Some(end) = frame.delay_end.take() {
            let h = self.store.data_mut();
            h.time = h.time.max(end);
        }
        // A bulk op (memory.fill/copy) can cost more than one slice: grant what it needs.
        let slice = match &frame.pending {
            Pending::Fuel(call) => SLICE.max(call.required_fuel()),
            _ => SLICE,
        };
        self.store
            .set_fuel(slice)
            .expect("fuel metering is enabled");
        self.store.data_mut().slice = slice;
        let result = match std::mem::replace(&mut frame.pending, Pending::Start) {
            Pending::Start if self.setup_done => self.loop_fn.call_resumable(&mut self.store, ()),
            Pending::Start => self.setup.call_resumable(&mut self.store, ()),
            Pending::Isr(f) => {
                let isr = self.isr.as_ref().expect("checked when queued");
                isr.call_resumable(&mut self.store, f as i32)
            }
            Pending::Host(call) => {
                let answer: Vec<Val> = self.answer.take().map(Val::I32).into_iter().collect();
                call.resume(&mut self.store, &answer)
            }
            Pending::Fuel(call) => call.resume(&mut self.store),
            Pending::Halted(_) => unreachable!(),
        };
        let used = slice - self.store.get_fuel().unwrap_or(0);
        let host = self.store.data_mut();
        host.time += used * host.ps_per_fuel;
        let now = host.time;
        let frame = &mut self.frames[depth];
        match result {
            Ok(TypedResumableCall::Finished(())) if depth > 0 => {
                self.frames.pop();
                // Back to the main call: still inside its delay (unless the handler woke it),
                // or ready to go on.
                if std::mem::take(&mut self.store.data_mut().wake) {
                    self.frames[0].delay_end = None;
                }
                match self.frames[0].delay_end {
                    Some(end) => Step::Wait(self.wait_until(end)),
                    None => Step::Wait(now),
                }
            }
            Ok(TypedResumableCall::Finished(())) => {
                self.setup_done = true;
                Step::Wait(now)
            }
            Ok(TypedResumableCall::OutOfFuel(call)) => {
                frame.pending = Pending::Fuel(call);
                Step::Wait(now)
            }
            Ok(TypedResumableCall::HostTrap(call)) => {
                match call.host_error().downcast_ref::<Trap>().cloned() {
                    Some(Trap::Delay(d)) => {
                        frame.pending = Pending::Host(call);
                        frame.delay_end = Some(now + d);
                        Step::Wait(self.wait_until(now + d))
                    }
                    Some(Trap::Io(req)) => {
                        frame.pending = Pending::Host(call);
                        Step::Request(now, req)
                    }
                    None => self.halt(call.host_error().to_string()),
                }
            }
            Err(err) => self.halt(err.to_string()),
        }
    }

    fn halt(&mut self, msg: String) -> Step {
        self.frames.truncate(1);
        self.frames[0].pending = Pending::Halted(msg.clone());
        Step::Halted(msg)
    }
}

/// Copies `len` bytes at `ptr` out of the guest's linear memory.
fn guest_bytes(caller: &Caller<Host>, ptr: i32, len: i32) -> Result<Vec<u8>, Error> {
    let mem = caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| Error::new("firmware exports no memory"))?;
    let (start, len) = (ptr as u32 as usize, len as u32 as usize);
    mem.data(caller)
        .get(start..start.saturating_add(len))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| Error::new("hal buffer out of bounds"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::PS_PER_MS;

    const BLINK: &str = r#"(module
      (import "hal" "pin_mode" (func $pm (param i32 i32)))
      (import "hal" "digital_write" (func $dw (param i32 i32)))
      (import "hal" "digital_read" (func $dr (param i32) (result i32)))
      (import "hal" "delay_us" (func $d (param i64)))
      (import "hal" "micros" (func $us (result i64)))
      (memory (export "memory") 1)
      (global $last (mut i64) (i64.const 0))
      (func (export "setup") (call $pm (i32.const 13) (i32.const 1)))
      (func (export "loop")
        (call $dw (i32.const 13) (call $dr (i32.const 2)))
        (call $d (i64.const 500000))
        ;; busy-wait 10 ms on micros(): must terminate because fuel advances time
        (global.set $last (call $us))
        (block (loop
          (br_if 1 (i64.ge_u (i64.sub (call $us) (global.get $last)) (i64.const 10000)))
          (br 0)))))"#;

    fn board() -> FastBoard {
        FastBoard::new(&wat::parse_str(BLINK).unwrap(), UNO).unwrap()
    }

    #[test]
    fn requests_answers_and_virtual_time() {
        let mut b = board();
        assert!(matches!(
            b.run(),
            Step::Request(_, Request::PinMode { pin: 13, mode: 1 })
        ));
        assert!(matches!(b.run(), Step::Wait(_))); // setup finished
        assert!(matches!(
            b.run(),
            Step::Request(_, Request::DigitalRead { pin: 2 })
        ));
        b.respond(1);
        assert!(matches!(
            b.run(),
            Step::Request(
                _,
                Request::DigitalWrite {
                    pin: 13,
                    high: true
                }
            )
        ));
        let Step::Wait(t) = b.run() else { panic!() };
        assert!((500 * PS_PER_MS..501 * PS_PER_MS).contains(&t), "{t}");
        // Busy loop is preempted by fuel and ends after ~2 ms of virtual time.
        let mut steps = 0;
        let t_end = loop {
            steps += 1;
            match b.run() {
                Step::Wait(t) => {
                    if b.setup_done && matches!(b.frames[0].pending, Pending::Start) {
                        break t;
                    }
                }
                other => panic!("{other:?}"),
            }
        };
        assert!(steps > 1, "busy loop should need several slices");
        assert!(
            t_end >= t + 10 * PS_PER_MS && t_end < t + 11 * PS_PER_MS,
            "{}",
            t_end - t
        );
    }

    #[test]
    fn interrupt_runs_its_handler_inside_delay() {
        let wat = r#"(module
          (import "hal" "attach_interrupt" (func $ai (param i32 i32 i32)))
          (import "hal" "digital_write" (func $dw (param i32 i32)))
          (import "hal" "delay_us" (func $d (param i64)))
          (memory (export "memory") 1)
          (table 2 funcref)
          (elem (i32.const 1) $on_edge)
          (func $on_edge (call $dw (i32.const 13) (i32.const 1)))
          (func (export "lt_isr") (param i32) (call_indirect (local.get 0)))
          (func (export "setup") (call $ai (i32.const 2) (i32.const 2) (i32.const 1)))
          (func (export "loop") (call $d (i64.const 1000000))))"#;
        let mut b = FastBoard::new(&wat::parse_str(wat).unwrap(), UNO).unwrap();
        assert!(!b.interrupt(0, 2), "no handler yet");
        assert!(matches!(
            b.run(),
            Step::Request(_, Request::AttachInterrupt { pin: 2, mode: 2 })
        ));
        assert!(matches!(b.run(), Step::Wait(_))); // setup done
        let Step::Wait(end) = b.run() else { panic!() }; // loop: in delay(1 s)
        assert!(end >= 1000 * PS_PER_MS);
        assert!(b.interrupt(100 * PS_PER_MS, 2));
        assert!(!b.interrupt(100 * PS_PER_MS, 2), "already pending");
        let Step::Request(t, req) = b.run() else {
            panic!()
        };
        assert_eq!(
            req,
            Request::DigitalWrite {
                pin: 13,
                high: true
            }
        );
        assert!((100 * PS_PER_MS..101 * PS_PER_MS).contains(&t), "{t}");
        // Handler done: the delay goes on to its end.
        assert!(matches!(b.run(), Step::Wait(t) if t == end));
        let Step::Wait(t) = b.run() else { panic!() };
        assert!(t >= end && t < end + PS_PER_MS, "loop ends after the delay");
    }

    #[test]
    fn timers_cut_delays_short_and_handlers_can_wake_the_main_call() {
        let wat = r#"(module
          (import "hal" "timer_set" (func $ts (param i32 i64 i32 i32)))
          (import "hal" "digital_write" (func $dw (param i32 i32)))
          (import "hal" "irq_wake" (func $wake))
          (import "hal" "delay_us" (func $d (param i64)))
          (memory (export "memory") 1)
          (global $n (mut i32) (i32.const 0))
          (table 2 funcref)
          (elem (i32.const 1) $tick)
          (func $tick
            (global.set $n (i32.add (global.get $n) (i32.const 1)))
            (call $dw (i32.const 13) (global.get $n))
            (if (i32.eq (global.get $n) (i32.const 3)) (then (call $wake))))
          (func (export "lt_isr") (param i32) (call_indirect (local.get 0)))
          (func (export "setup") (call $ts (i32.const 0) (i64.const 100000) (i32.const 1) (i32.const 1)))
          (func (export "loop") (call $d (i64.const 1000000))))"#;
        let mut b = FastBoard::new(&wat::parse_str(wat).unwrap(), UNO).unwrap();
        assert!(matches!(b.run(), Step::Wait(_))); // setup
        let mut ticks = vec![];
        let loop_end = loop {
            match b.run() {
                Step::Request(t, Request::DigitalWrite { pin: 13, .. }) => {
                    ticks.push(t / PS_PER_MS)
                }
                Step::Wait(t)
                    if b.setup_done
                        && b.frames.len() == 1
                        && b.frames[0].delay_end.is_none()
                        && matches!(b.frames[0].pending, Pending::Start) =>
                {
                    break t / PS_PER_MS;
                }
                Step::Wait(_) => {}
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(ticks, [100, 200, 300]);
        assert_eq!(loop_end, 300, "the third tick woke the 1 s delay");
    }

    #[test]
    fn missing_answer_halts_instead_of_panicking() {
        let mut b = board();
        b.run();
        b.run();
        b.run(); // DigitalRead, no respond()
        assert!(matches!(b.run(), Step::Halted(_)));
        assert!(matches!(b.run(), Step::Halted(_)));
    }
}
