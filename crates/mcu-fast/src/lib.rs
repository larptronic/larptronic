//! Fast mode: a sketch compiled to wasm32 against the HAL in `toolchain/`, run in wasmi.
//!
//! Virtual CPU time = fuel consumed × `ps_per_fuel`. Every HAL call that touches the
//! outside world pauses the sketch (resumable host trap) and is returned to the caller as a
//! [`Step::Request`]; the caller services it at that virtual time and resumes with
//! [`FastBoard::respond`]. Long computations are preempted with resumable out-of-fuel.
//! shortcut: no interrupts (attachInterrupt) yet; ISRs need re-entrant dispatch (M1a).

use sim_core::{PS_PER_US, SimTime};
use std::fmt;
use wasmi::{
    Caller, Config, Engine, Error, Extern, Linker, Memory, Module, Store, TypedFunc,
    TypedResumableCall, TypedResumableCallHostTrap, TypedResumableCallOutOfFuel, Val,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    PinMode {
        pin: u8,
        mode: u8,
    },
    DigitalWrite {
        pin: u8,
        high: bool,
    },
    DigitalRead {
        pin: u8,
    },
    AnalogRead {
        pin: u8,
    },
    AnalogWrite {
        pin: u8,
        value: i32,
    },
    /// `Serial.begin` / `machine.UART(...)`: the UART's baud rate.
    UartBegin {
        port: u8,
        baud: u32,
    },
    UartWrite {
        port: u8,
        bytes: Vec<u8>,
    },
    UartAvailable {
        port: u8,
    },
    UartRead {
        port: u8,
    },
    /// Write the board's 6-byte MAC at `ptr` ([`FastBoard::write_memory`]).
    RadioMac {
        ptr: u32,
    },
    /// ESP-NOW on or off: frames reach the board only while on.
    RadioActive {
        on: bool,
    },
    /// Send one frame; answer 1 if broadcast or acknowledged, else 0.
    RadioSend {
        peer: [u8; 6],
        data: Vec<u8>,
    },
    /// Payload length of the next received frame, or -1.
    RadioAvailable,
    /// Write sender MAC + payload (at most `cap` bytes) at `ptr`; answer the payload length or -1.
    RadioRecv {
        ptr: u32,
        cap: u32,
    },
}

impl Request {
    /// Whether the sketch expects an `i32` answer via [`FastBoard::respond`].
    pub fn returns_value(&self) -> bool {
        matches!(
            self,
            Request::DigitalRead { .. }
                | Request::AnalogRead { .. }
                | Request::UartAvailable { .. }
                | Request::UartRead { .. }
                | Request::RadioSend { .. }
                | Request::RadioAvailable
                | Request::RadioRecv { .. }
        )
    }
}

#[derive(Debug)]
pub enum Step {
    /// The sketch needs the outside world at this virtual time.
    Request(SimTime, Request),
    /// Nothing to service: call [`FastBoard::run`] again once global time reaches this.
    Wait(SimTime),
    Halted(String),
}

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
}

enum Pending {
    Start,
    Host(TypedResumableCallHostTrap<()>),
    Fuel(TypedResumableCallOutOfFuel<()>),
    Halted(String),
}

pub struct FastBoard {
    store: Store<Host>,
    memory: Option<Memory>,
    setup: TypedFunc<(), ()>,
    loop_fn: TypedFunc<(), ()>,
    setup_done: bool,
    pending: Pending,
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
        Ok(Self {
            memory,
            store,
            setup,
            loop_fn,
            setup_done: false,
            pending: Pending::Start,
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

    /// Runs the sketch until it needs the outside world, waits, or exhausts its slice.
    pub fn run(&mut self) -> Step {
        if let Pending::Halted(msg) = &self.pending {
            return Step::Halted(msg.clone());
        }
        // A bulk op (memory.fill/copy) can cost more than one slice: grant what it needs.
        let slice = match &self.pending {
            Pending::Fuel(call) => SLICE.max(call.required_fuel()),
            _ => SLICE,
        };
        self.store
            .set_fuel(slice)
            .expect("fuel metering is enabled");
        self.store.data_mut().slice = slice;
        let result = match std::mem::replace(&mut self.pending, Pending::Start) {
            Pending::Start if self.setup_done => self.loop_fn.call_resumable(&mut self.store, ()),
            Pending::Start => self.setup.call_resumable(&mut self.store, ()),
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
        match result {
            Ok(TypedResumableCall::Finished(())) => {
                self.setup_done = true;
                Step::Wait(now)
            }
            Ok(TypedResumableCall::OutOfFuel(call)) => {
                self.pending = Pending::Fuel(call);
                Step::Wait(now)
            }
            Ok(TypedResumableCall::HostTrap(call)) => {
                match call.host_error().downcast_ref::<Trap>().cloned() {
                    Some(Trap::Delay(d)) => {
                        self.pending = Pending::Host(call);
                        self.store.data_mut().time += d;
                        Step::Wait(now + d)
                    }
                    Some(Trap::Io(req)) => {
                        self.pending = Pending::Host(call);
                        Step::Request(now, req)
                    }
                    None => self.halt(call.host_error().to_string()),
                }
            }
            Err(err) => self.halt(err.to_string()),
        }
    }

    fn halt(&mut self, msg: String) -> Step {
        self.pending = Pending::Halted(msg.clone());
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
                    if b.setup_done && matches!(b.pending, Pending::Start) {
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
    fn missing_answer_halts_instead_of_panicking() {
        let mut b = board();
        b.run();
        b.run();
        b.run(); // DigitalRead, no respond()
        assert!(matches!(b.run(), Step::Halted(_)));
        assert!(matches!(b.run(), Step::Halted(_)));
    }
}
