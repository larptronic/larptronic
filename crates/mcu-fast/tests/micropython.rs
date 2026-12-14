//! MicroPython in fast mode (Asyncify setjmp/longjmp + spilled GC roots). Needs the firmware
//! built by `scripts/build-micropython.sh`.
use mcu_fast::{BoardProfile, FastBoard, Request, Step};
use sim_core::PS_PER_MS;

fn firmware() -> Vec<u8> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/micropython/micropython.wasm"
    );
    std::fs::read(path)
        .unwrap_or_else(|_| panic!("{path} missing: run scripts/build-micropython.sh"))
}

// shortcut: placeholder ESP32 timing (5 ns per fuel unit); calibrate against real boards later.
const ESP32: BoardProfile = BoardProfile { ps_per_fuel: 5_000 };

struct Run {
    serial: String,
    writes: Vec<(u64, u8, bool)>,
    halted: Option<String>,
}

/// Runs until `until_ms` of virtual time, answering reads with `read`.
fn run(script: &str, until_ms: u64, read: i32) -> Run {
    let mut b = FastBoard::with_script(&firmware(), ESP32, Some(script.as_bytes())).unwrap();
    let (mut serial, mut writes, mut halted) = (Vec::new(), Vec::new(), None);
    loop {
        match b.run() {
            Step::Request(t, req) => {
                if req.returns_value() {
                    b.respond(read);
                }
                match req {
                    Request::SerialWrite(bytes) => serial.extend(bytes),
                    Request::DigitalWrite { pin, high } => writes.push((t / PS_PER_MS, pin, high)),
                    _ => {}
                }
            }
            Step::Wait(t) if t >= until_ms * PS_PER_MS => break,
            Step::Wait(_) => {}
            Step::Halted(msg) => {
                halted = Some(msg);
                break;
            }
        }
    }
    Run {
        serial: String::from_utf8_lossy(&serial).into(),
        writes,
        halted,
    }
}

#[test]
fn blink_with_sleep_in_virtual_time() {
    let r = run(
        "from machine import Pin\nimport time\nled = Pin(2, Pin.OUT)\nfor i in range(3):\n    led.value(i % 2 == 0)\n    print('tick', i, time.ticks_ms())\n    time.sleep_ms(500)\n",
        2000,
        0,
    );
    assert_eq!(r.halted, None, "{}", r.serial);
    assert_eq!(r.serial.lines().count(), 3, "{}", r.serial);
    let levels: Vec<bool> = r.writes.iter().map(|w| w.2).collect();
    assert_eq!(levels, [true, false, true]);
    for pair in r.writes.windows(2) {
        assert!(
            (500..520).contains(&(pair[1].0 - pair[0].0)),
            "{:?}",
            r.writes
        );
    }
}

#[test]
fn exceptions_recursion_and_gc_survive() {
    let script = r#"
import gc
class Boom(Exception):
    pass
def deep(n):
    if n == 0:
        raise Boom('bottom')
    try:
        return deep(n - 1)
    finally:
        pass
caught = 0
total = 0
for round in range(200):
    keep = [str(i) * 3 for i in range(20)]
    try:
        deep(round % 25)
    except Boom as e:
        caught += 1
    try:
        {}['missing']
    except KeyError:
        total += len(keep)
    junk = [bytearray(64) for _ in range(30)]
    total += sum(int(k[:1]) for k in keep)
gc.collect()
print('caught', caught, 'total', total, 'float', 1.5 * 3, 'big', 2 ** 70)
"#;
    let r = run(script, 60_000, 0);
    assert_eq!(r.halted, None, "{}", r.serial);
    // Per round: len(keep) = 20, plus first digits of 0..19 = 45 + 10.
    assert_eq!(
        r.serial.trim(),
        "caught 200 total 15000 float 4.5 big 1180591620717411303424"
    );
}

#[test]
fn uncaught_errors_print_a_traceback_and_idle() {
    let r = run("x = 1\nprint('before')\nundefined_name\n", 100, 0);
    assert_eq!(r.halted, None);
    assert!(r.serial.starts_with("before\n"), "{}", r.serial);
    assert!(
        r.serial
            .contains("NameError: name 'undefined_name' isn't defined"),
        "{}",
        r.serial
    );
    assert!(
        r.serial.contains("File \"main.py\", line 3"),
        "{}",
        r.serial
    );
}

#[test]
fn pin_reads_reach_the_script() {
    let r = run(
        "from machine import Pin, ADC\nb = Pin(4, Pin.IN, Pin.PULL_UP)\nprint(b.value(), ADC(Pin(34)).read_u16())\n",
        100,
        1023,
    );
    assert_eq!(r.serial.trim(), "1 65535");
}

#[test]
fn oversized_scripts_are_refused() {
    let big = "#".repeat(40_000);
    let err = FastBoard::with_script(&firmware(), ESP32, Some(big.as_bytes()))
        .err()
        .unwrap();
    assert!(err.contains("at most"), "{err}");
}

#[test]
fn runaway_recursion_is_a_python_error() {
    let r = run(
        "def r(n):\n    return r(n + 1)\ntry:\n    r(0)\nexcept RuntimeError as e:\n    print('caught', e)\n",
        5_000,
        0,
    );
    assert_eq!(r.halted, None, "{}", r.serial);
    assert_eq!(r.serial.trim(), "caught maximum recursion depth exceeded");
}
