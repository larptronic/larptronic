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
//! FreeRTOS (ESP32 sketches): each task is its own resumable call on its own shadow stack
//! (`__stack_pointer` is swapped on a switch). Task 0 runs setup() then loop(). The highest
//! ready priority runs; equal priorities take turns at each 1 ms tick; switches happen at
//! slice and host-call boundaries. Blocking (`delay`, `rtos_wait`) is kept here; queues and
//! semaphores live in the firmware (toolchain/libraries/FreeRTOS.h) on top of wait/signal.
//! Two cores: each has its own clock and picks among the tasks pinned to it or unpinned; the
//! core that is behind runs next, one slice at a time, so the two run side by side. Task 0
//! (setup/loop), interrupt handlers and timers are on core 1, as in Arduino-ESP32.
//! shortcut: requests from the two cores may reach the caller up to one slice out of order
//! (10 µs on the ESP32); a critical section stops both cores. No priority inheritance.

use sim_core::{DETACH, PS_PER_MS, PS_PER_US, SimTime};
pub use sim_core::{Request, Step};
use std::collections::BTreeMap;
use std::fmt;
use wasmi::{
    Caller, CompilationMode, Config, Engine, Error, Extern, Global, Linker, Memory, Module, Store,
    TypedFunc, TypedResumableCall, TypedResumableCallHostTrap, TypedResumableCallOutOfFuel, Val,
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
    Rtos(Rtos),
}

/// FreeRTOS kernel calls the board serves itself.
#[derive(Debug, Clone)]
enum Rtos {
    /// Start `f(arg)` as a task on the shadow stack whose top is `sp`; returns its handle.
    Create {
        f: u32,
        arg: u32,
        sp: u32,
        prio: u32,
        /// `None`: either core.
        core: Option<usize>,
    },
    /// 0: the calling task.
    Delete(u32),
    Yield,
    /// Block until `signal(addr)` (returns 1) or `timeout` (returns 0; `None`: never).
    Wait {
        addr: u32,
        timeout: Option<SimTime>,
    },
    /// Wake every task waiting on `addr`.
    Signal(u32),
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
    /// When the firmware booted: `micros()` counts from here, as the chip's timer does.
    boot: SimTime,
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
    /// The main call waits for any interrupt (`wait_irq`): the next handler ends the wait.
    irq_sleep: bool,
    /// The core running the current slice (`xPortGetCoreID`).
    core: usize,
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
    /// Task 0: setup(), then loop() each time it finishes.
    Start,
    /// A created task about to start: its function (table index) and argument.
    Task(u32, u32),
    /// An interrupt handler (function table index) about to start.
    Isr(u32),
    Host(TypedResumableCallHostTrap<()>),
    Fuel(TypedResumableCallOutOfFuel<()>),
}

/// One call in progress: a task's, or an interrupt handler's above the running task.
struct Frame {
    pending: Pending,
    /// Blocked (`delay()`, or a wait with a timeout) until then. An interrupt can run before.
    delay_end: Option<SimTime>,
    /// What the paused kernel call returns when the frame resumes.
    ret: Option<i32>,
}

impl Frame {
    fn new(pending: Pending) -> Self {
        Self {
            pending,
            delay_end: None,
            ret: None,
        }
    }
}

struct Task {
    frame: Frame,
    prio: u32,
    /// Its `__stack_pointer` while switched out.
    sp: i32,
    /// Blocked in `rtos_wait` on this address (until `frame.delay_end`, if set).
    waiting: Option<u32>,
    /// Pinned to this core (`None`: either).
    core: Option<usize>,
}

impl Task {
    fn ready(&self, now: SimTime) -> bool {
        match self.frame.delay_end {
            Some(end) => end <= now,
            None => self.waiting.is_none(),
        }
    }
}

pub struct FastBoard {
    /// Kept to boot again ([`FastBoard::reboot`]).
    linker: Linker<Host>,
    module: Module,
    script: Option<Vec<u8>>,
    store: Store<Host>,
    memory: Option<Memory>,
    setup: TypedFunc<(), ()>,
    loop_fn: TypedFunc<(), ()>,
    isr: Option<TypedFunc<i32, ()>>,
    task_entry: Option<TypedFunc<(i32, i32), ()>>,
    stack_pointer: Option<Global>,
    setup_done: bool,
    /// FreeRTOS tasks by handle − 1 (`None`: deleted); task 0 runs setup/loop.
    tasks: Vec<Option<Task>>,
    /// The task whose shadow stack is in place.
    cur: usize,
    /// Per core: the task it runs (or last ran), the time it has reached, and the tick (ms)
    /// of its last scheduling decision (a new one rotates equal priorities).
    on_core: [Option<usize>; 2],
    clock: [SimTime; 2],
    tick: [u64; 2],
    /// The running interrupt handler, above the current task.
    handler: Option<Frame>,
    halted: Option<String>,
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
        // Lazy translation would charge compile work as fuel, i.e. virtual time, at a
        // function's first call (and a big function's cost can exceed a whole slice).
        config.compilation_mode(CompilationMode::Eager);
        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, wasm).map_err(|e| format!("invalid sketch module: {e}"))?;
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
            .func_wrap("hal", "sleep", move |_: Caller<Host>, on: i32| {
                io(Request::Sleep { on: on != 0 })
            })
            .map_err(e)?
            .func_wrap("hal", "deep_sleep", move |_: Caller<Host>, us: i64| {
                io(Request::DeepSleep {
                    us: us.max(0) as u64,
                })
            })
            .map_err(e)?
            // Sleep until the next interrupt or `us` (< 0: no timeout), as AVR power-down and
            // ESP32 light sleep do: a delay that the next handler ends.
            .func_wrap("hal", "wait_irq", |mut caller: Caller<Host>, us: i64| {
                caller.data_mut().irq_sleep = true;
                let d = if us < 0 {
                    SimTime::MAX / 4
                } else {
                    us as u64 * PS_PER_US
                };
                trap::<()>(Trap::Delay(d))
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "task_create",
                |_: Caller<Host>, f: i32, arg: i32, sp: i32, prio: i32, core: i32| {
                    let (f, arg, sp, prio) = (f as u32, arg as u32, sp as u32, prio.max(0) as u32);
                    let core = matches!(core, 0 | 1).then_some(core as usize);
                    trap::<i32>(Trap::Rtos(Rtos::Create {
                        f,
                        arg,
                        sp,
                        prio,
                        core,
                    }))
                },
            )
            .map_err(e)?
            .func_wrap("hal", "core_id", |caller: Caller<Host>| {
                caller.data().core as i32
            })
            .map_err(e)?
            .func_wrap("hal", "task_delete", |_: Caller<Host>, h: i32| {
                trap::<()>(Trap::Rtos(Rtos::Delete(h as u32)))
            })
            .map_err(e)?
            .func_wrap("hal", "task_yield", |_: Caller<Host>| {
                trap::<()>(Trap::Rtos(Rtos::Yield))
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "rtos_wait",
                |_: Caller<Host>, addr: i32, timeout_us: i64| {
                    let timeout = (timeout_us >= 0).then(|| timeout_us as u64 * PS_PER_US);
                    let addr = addr as u32;
                    trap::<i32>(Trap::Rtos(Rtos::Wait { addr, timeout }))
                },
            )
            .map_err(e)?
            .func_wrap("hal", "rtos_signal", |_: Caller<Host>, addr: i32| {
                trap::<()>(Trap::Rtos(Rtos::Signal(addr as u32)))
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
                    Ok(((h.time + used * h.ps_per_fuel - h.boot) / PS_PER_US) as i64)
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
            .func_wrap("hal", "wifi_connect", move |_: Caller<Host>, on: i32| {
                io(Request::WifiConnect { on: on != 0 })
            })
            .map_err(e)?
            .func_wrap("hal", "wifi_status", move |_: Caller<Host>| {
                ioi(Request::WifiStatus)
            })
            .map_err(e)?
            .func_wrap("hal", "wifi_ip", move |_: Caller<Host>| {
                ioi(Request::WifiIp)
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "udp_bind",
                move |_: Caller<Host>, port: i32, on: i32| {
                    io(Request::UdpBind {
                        port: port as u16,
                        on: on != 0,
                    })
                },
            )
            .map_err(e)?
            .func_wrap(
                "hal",
                "udp_send",
                |caller: Caller<Host>,
                 ip: i32,
                 port: i32,
                 from: i32,
                 ptr: i32,
                 len: i32|
                 -> Result<i32, Error> {
                    let data = guest_bytes(&caller, ptr, len)?;
                    trap(Trap::Io(Request::UdpSend {
                        ip: (ip as u32).to_le_bytes(),
                        port: port as u16,
                        from: from as u16,
                        data,
                    }))
                },
            )
            .map_err(e)?
            .func_wrap("hal", "udp_available", move |_: Caller<Host>, port: i32| {
                ioi(Request::UdpAvailable { port: port as u16 })
            })
            .map_err(e)?
            .func_wrap(
                "hal",
                "udp_recv",
                move |_: Caller<Host>, port: i32, ptr: i32, cap: i32| {
                    ioi(Request::UdpRecv {
                        port: port as u16,
                        ptr: ptr as u32,
                        cap: cap.max(0) as u32,
                    })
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
        let script = script.map(<[u8]>::to_vec);
        Self::boot(linker, module, script, profile.ps_per_fuel, 0)
    }

    /// Starts the firmware afresh at virtual time `at`, as a reset does (ESP32 deep-sleep
    /// wake): new memory, setup() again, from the module already compiled.
    pub fn reboot(&mut self, at: SimTime) -> Result<(), String> {
        let ps = self.store.data().ps_per_fuel;
        *self = Self::boot(
            self.linker.clone(),
            self.module.clone(),
            self.script.take(),
            ps,
            at,
        )?;
        Ok(())
    }

    fn boot(
        linker: Linker<Host>,
        module: Module,
        script: Option<Vec<u8>>,
        ps_per_fuel: SimTime,
        time: SimTime,
    ) -> Result<Self, String> {
        let mut store = Store::new(
            module.engine(),
            Host {
                time,
                boot: time,
                ps_per_fuel,
                slice: SLICE,
                irq_on: true,
                handlers: BTreeMap::new(),
                timers: BTreeMap::new(),
                wake: false,
                irq_sleep: false,
                core: 1,
            },
        );
        store.set_fuel(u64::MAX / 2).map_err(e)?;
        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| format!("link failed: {e}"))?;
        if let Some(src) = script.as_deref() {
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
        let task_entry = instance.get_typed_func(&store, "lt_task").ok();
        let stack_pointer = instance.get_global(&store, "__stack_pointer");
        Ok(Self {
            linker,
            module,
            script,
            memory,
            store,
            setup,
            loop_fn,
            isr,
            task_entry,
            stack_pointer,
            setup_done: false,
            tasks: vec![Some(Task {
                frame: Frame::new(Pending::Start),
                prio: 1, // Arduino-ESP32's loopTask
                sp: 0,
                waiting: None,
                core: Some(1),
            })],
            cur: 0,
            on_core: [None, Some(0)],
            clock: [time; 2],
            tick: [0; 2],
            handler: None,
            halted: None,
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
        let idle = match &self.handler {
            Some(f) => f.delay_end.is_some(),
            None => !self.ready_on(1, self.clock[1]),
        };
        if idle {
            let h = self.store.data_mut();
            h.time = h.time.max(at);
            self.clock[1] = self.clock[1].max(at);
        }
        true
    }

    fn task(&mut self) -> &mut Task {
        self.tasks[self.cur].as_mut().expect("current task is live")
    }

    /// When the board must run again: now if something can run, else the earliest delay or
    /// timeout end, or timer deadline (`SimTime::MAX`: only an interrupt can wake it).
    fn resume_at(&self) -> SimTime {
        let now = self.store.data().time;
        if let Some(f) = &self.handler {
            return f.delay_end.unwrap_or(now).max(now);
        }
        if !self.queued.is_empty() {
            return now;
        }
        (0..2)
            .filter_map(|c| self.core_next(c))
            .chain(self.next_timer().map(|t| t.max(now)))
            .min()
            .unwrap_or(SimTime::MAX)
    }

    /// Whether core `c` may run task `i`: live, pinned to `c` or unpinned, not on the other core.
    fn eligible(&self, c: usize, i: usize) -> bool {
        self.tasks[i]
            .as_ref()
            .is_some_and(|t| t.core.is_none_or(|k| k == c))
            && self.on_core[1 - c] != Some(i)
    }

    fn ready_on(&self, c: usize, now: SimTime) -> bool {
        (0..self.tasks.len())
            .any(|i| self.eligible(c, i) && self.tasks[i].as_ref().is_some_and(|t| t.ready(now)))
    }

    /// When core `c` can next run: its clock if a task is ready then, else its earliest delay
    /// or timeout end (`None`: only a signal or an interrupt can give it work).
    fn core_next(&self, c: usize) -> Option<SimTime> {
        let now = self.clock[c];
        if self.ready_on(c, now) {
            return Some(now);
        }
        (0..self.tasks.len())
            .filter(|&i| self.eligible(c, i))
            .filter_map(|i| self.tasks[i].as_ref()?.frame.delay_end)
            .min()
            .map(|t| t.max(now))
    }

    /// The task to run: the highest ready priority; among equals the current one keeps the
    /// CPU until the tick changes (or it yields), then the next in handle order.
    fn pick(&mut self, c: usize, now: SimTime) -> Option<usize> {
        let ready = |b: &Self, i: usize| {
            b.eligible(c, i) && b.tasks[i].as_ref().is_some_and(|t| t.ready(now))
        };
        let cur = self.on_core[c];
        let cur_ready = cur.is_some_and(|i| ready(self, i));
        let n = self.tasks.len();
        let best = (0..n)
            .filter(|&i| ready(self, i))
            .filter_map(|i| Some(self.tasks[i].as_ref()?.prio))
            .max()?;
        let tick = now / PS_PER_MS;
        let turn = std::mem::replace(&mut self.tick[c], tick) != tick;
        let base = cur.unwrap_or(n - 1);
        let start = if turn || !cur_ready { base + 1 } else { base };
        (start..start + n)
            .map(|i| i % n)
            .find(|&i| ready(self, i) && self.tasks[i].as_ref().is_some_and(|t| t.prio == best))
    }

    /// Makes task `next` current, swapping shadow stacks.
    fn switch(&mut self, next: usize) {
        if next == self.cur {
            return;
        }
        if let Some(sp) = self.stack_pointer {
            if let Some(t) = self.tasks[self.cur].as_mut() {
                t.sp = sp.get(&self.store).i32().expect("i32 global");
            }
            let to = self.tasks[next].as_ref().expect("live").sp;
            sp.set(&mut self.store, Val::I32(to))
                .expect("mutable global");
        }
        self.cur = next;
    }

    /// Serves a kernel call of the running frame; returns the step to report.
    fn rtos(&mut self, op: Rtos) -> Result<(), String> {
        let now = self.store.data().time;
        let in_handler = self.handler.is_some();
        let mut ret = None;
        match op {
            Rtos::Create {
                f,
                arg,
                sp,
                prio,
                core,
            } if !in_handler => {
                if self.stack_pointer.is_none() || self.task_entry.is_none() {
                    return Err(
                        "firmware cannot run tasks (no __stack_pointer or lt_task export)".into(),
                    );
                }
                self.tasks.push(Some(Task {
                    frame: Frame::new(Pending::Task(f, arg)),
                    prio,
                    sp: sp as i32,
                    waiting: None,
                    core,
                }));
                ret = Some(self.tasks.len() as i32);
            }
            Rtos::Delete(h) if !in_handler => {
                let i = if h == 0 { self.cur } else { h as usize - 1 };
                if let Some(slot) = self.tasks.get_mut(i) {
                    *slot = None;
                }
            }
            Rtos::Yield if !in_handler => self.tick[self.store.data().core] = u64::MAX,
            Rtos::Wait { addr, timeout } if !in_handler => {
                let t = self.task();
                match timeout {
                    Some(0) => ret = Some(0),
                    _ => {
                        t.waiting = Some(addr);
                        t.frame.delay_end = timeout.map(|d| now + d);
                    }
                }
            }
            Rtos::Signal(addr) => {
                for t in self.tasks.iter_mut().flatten() {
                    if t.waiting == Some(addr) {
                        t.waiting = None;
                        t.frame.delay_end = None;
                        t.frame.ret = Some(1);
                    }
                }
            }
            op => return Err(format!("{op:?} is not allowed in an interrupt handler")),
        }
        if let Some(f) = self.frame_mut() {
            f.ret = f.ret.or(ret);
        }
        Ok(())
    }

    /// The running frame: the handler, else the current task's (`None` once deleted).
    fn frame_mut(&mut self) -> Option<&mut Frame> {
        match &mut self.handler {
            Some(f) => Some(f),
            None => self.tasks[self.cur].as_mut().map(|t| &mut t.frame),
        }
    }

    fn next_timer(&self) -> Option<SimTime> {
        self.store.data().timers.values().map(|t| t.next).min()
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
        if let Some(msg) = &self.halted {
            return Step::Halted(msg.clone());
        }
        // Nothing can run: on to the earliest delay end or timer deadline (the caller only
        // runs a waiting board once global time got there, or an interrupt pulled it).
        if self.handler.is_none() && self.answer.is_none() && self.queued.is_empty() {
            let t = self.resume_at();
            if t != SimTime::MAX {
                let h = self.store.data_mut();
                h.time = h.time.max(t);
            }
        }
        self.fire_timers();
        // Interrupts nest no deeper than one handler, wait while disabled, and never come
        // between a request and the answer the running task is about to get.
        if self.handler.is_none()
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
                    // Handlers run on core 1, above the task it was running.
                    if let Some(i) = self.on_core[1].filter(|&i| self.tasks[i].is_some()) {
                        self.switch(i);
                    }
                    let h = self.store.data_mut();
                    h.core = 1;
                    h.time = h.time.max(self.clock[1]);
                    self.clock[1] = h.time;
                    self.handler = Some(Frame::new(Pending::Isr(f)));
                    break;
                }
            }
        }
        if self.handler.is_none() && self.answer.is_none() {
            let c = self.store.data().core;
            let critical = !self.store.data().irq_on
                && (self.tasks[self.cur].as_ref()).is_some_and(|t| t.ready(self.clock[c]));
            if !critical {
                // The core that is behind runs next (core 1 on a tie).
                let next = [1, 0]
                    .into_iter()
                    .filter_map(|c| Some((self.core_next(c)?, c)))
                    .min_by_key(|&(t, c)| (t, c == 0));
                let frontier = self.clock.into_iter().fold(self.time(), SimTime::max);
                let (t, c) = match next {
                    Some((t, _)) if t > frontier => return Step::Wait(t),
                    Some(next) => next,
                    None => return Step::Wait(self.resume_at()),
                };
                let task = self.pick(c, t).expect("core_next found a ready task");
                let h = self.store.data_mut();
                (h.core, h.time) = (c, t);
                self.clock[c] = t;
                self.on_core[c] = Some(task);
                self.switch(task);
            }
        }
        let in_handler = self.handler.is_some();
        // An idle other core keeps pace: it waits up to its next deadline, at most to the end
        // of this slice.
        let core = self.store.data().core;
        let other = 1 - core;
        let other_idle = (!self.ready_on(other, self.clock[other])).then(|| self.core_next(other));
        let Some(frame) = self.frame_mut() else {
            return Step::Wait(self.resume_at());
        };
        let end = frame.delay_end.take();
        let ret = frame.ret.take();
        let pending = std::mem::replace(&mut frame.pending, Pending::Start);
        if !in_handler {
            // A timed sleep that ran out: no later handler should end some other delay.
            self.store.data_mut().irq_sleep = false;
        }
        // Still waiting when picked: its timeout ended the wait.
        let timed_out = !in_handler && self.task().waiting.take().is_some();
        let ret = ret.or(timed_out.then_some(0));
        if let Some(end) = end {
            let h = self.store.data_mut();
            h.time = h.time.max(end);
        }
        // A bulk op (memory.fill/copy) can cost more than one slice: grant what it needs.
        let slice = match &pending {
            Pending::Fuel(call) => SLICE.max(call.required_fuel()),
            _ => SLICE,
        };
        self.store
            .set_fuel(slice)
            .expect("fuel metering is enabled");
        self.store.data_mut().slice = slice;
        let result = match pending {
            Pending::Start if self.setup_done => self.loop_fn.call_resumable(&mut self.store, ()),
            Pending::Start => self.setup.call_resumable(&mut self.store, ()),
            Pending::Task(f, arg) => {
                let entry = self.task_entry.as_ref().expect("checked at create");
                entry.call_resumable(&mut self.store, (f as i32, arg as i32))
            }
            Pending::Isr(f) => {
                let isr = self.isr.as_ref().expect("checked when queued");
                isr.call_resumable(&mut self.store, f as i32)
            }
            Pending::Host(call) => {
                let answer = self.answer.take().or(ret);
                let answer: Vec<Val> = answer.map(Val::I32).into_iter().collect();
                call.resume(&mut self.store, &answer)
            }
            Pending::Fuel(call) => call.resume(&mut self.store),
        };
        let used = slice - self.store.get_fuel().unwrap_or(0);
        let host = self.store.data_mut();
        host.time += used * host.ps_per_fuel;
        let now = host.time;
        self.clock[core] = now;
        if let Some(next) = other_idle {
            self.clock[other] = self.clock[other].max(now.min(next.unwrap_or(SimTime::MAX)));
        }
        match result {
            Ok(TypedResumableCall::Finished(())) if in_handler => {
                self.handler = None;
                // Back to the task: still blocked (unless the handler woke it), or ready.
                let h = self.store.data_mut();
                if std::mem::take(&mut h.wake) | std::mem::take(&mut h.irq_sleep) {
                    let t = self.task();
                    if t.waiting.is_none() {
                        t.frame.delay_end = None;
                    }
                }
                Step::Wait(self.resume_at())
            }
            Ok(TypedResumableCall::Finished(())) if self.cur == 0 => {
                self.setup_done = true;
                Step::Wait(now)
            }
            Ok(TypedResumableCall::Finished(())) => {
                // A task function that returns ends the task.
                self.tasks[self.cur] = None;
                Step::Wait(self.resume_at())
            }
            Ok(TypedResumableCall::OutOfFuel(call)) => {
                self.frame_mut().expect("running").pending = Pending::Fuel(call);
                Step::Wait(now)
            }
            Ok(TypedResumableCall::HostTrap(call)) => {
                let trap = call.host_error().downcast_ref::<Trap>().cloned();
                let msg = call.host_error().to_string();
                self.frame_mut().expect("running").pending = Pending::Host(call);
                match trap {
                    Some(Trap::Delay(d)) => {
                        self.frame_mut().expect("running").delay_end = Some(now + d);
                        Step::Wait(self.resume_at())
                    }
                    Some(Trap::Io(req)) => Step::Request(now, req),
                    Some(Trap::Rtos(op)) => match self.rtos(op) {
                        Ok(()) => Step::Wait(self.resume_at()),
                        Err(msg) => self.halt(msg),
                    },
                    None => self.halt(msg),
                }
            }
            Err(err) => self.halt(err.to_string()),
        }
    }

    fn halt(&mut self, msg: String) -> Step {
        self.handler = None;
        self.halted = Some(msg.clone());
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
                    if b.setup_done
                        && matches!(b.tasks[0].as_ref().unwrap().frame.pending, Pending::Start)
                    {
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
                        && b.handler.is_none()
                        && b.tasks[0].as_ref().unwrap().frame.delay_end.is_none()
                        && matches!(b.tasks[0].as_ref().unwrap().frame.pending, Pending::Start) =>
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
