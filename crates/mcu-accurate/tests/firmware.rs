//! Real avr-gcc/avr-libc firmware (`tests/fw/`, rebuilt with `scripts/build-avr.sh`) on the core alone,
//! with a scripted outside world instead of a circuit.

use mcu_accurate::{Avr, PS_PER_CYCLE, Request, Step, parse_hex};
use sim_core::{PS_PER_MS, PS_PER_US, SimTime};

#[derive(Default)]
struct World {
    serial: String,
    pins: Vec<(SimTime, Request)>,
    adc_reads: usize,
}

/// Runs until `t_end`; `levels(t)` gives the input pins, `rx` bytes arriving on the UART.
fn run(hex: &str, t_end: SimTime, changes: &[(SimTime, u32)], rx: &[(SimTime, u8)]) -> World {
    let mut avr = Avr::new(&parse_hex(hex).unwrap()).unwrap();
    let mut w = World::default();
    for &(t, b) in rx {
        avr.rx(0, t, b);
    }
    let mut k = 0;
    avr.set_inputs(changes.first().map_or(0, |c| c.1));
    loop {
        let limit = changes.get(k + 1).map_or(t_end, |c| c.0.min(t_end));
        match avr.run(limit) {
            Step::Request(t, r) => match r {
                Request::UartWrite { bytes, .. } => {
                    w.serial.push_str(&String::from_utf8_lossy(&bytes))
                }
                Request::AnalogRead { pin } => {
                    assert_eq!(pin, 14);
                    w.adc_reads += 1;
                    avr.respond(512);
                }
                Request::UartBegin { .. } => {}
                r => w.pins.push((t, r)),
            },
            Step::Wait(t) if t >= t_end => return w,
            Step::Wait(_) => {
                k += 1;
                avr.set_inputs(changes[k].1);
            }
            Step::Halted(m) => panic!("halted: {m}"),
        }
    }
}

#[test]
fn delay_loops_are_cycle_exact() {
    let w = run(include_str!("fw/blink.hex"), 2100 * PS_PER_MS, &[], &[]);
    let toggles: Vec<_> = w
        .pins
        .iter()
        .filter(|(_, r)| matches!(r, Request::DigitalWrite { pin: 13, .. }))
        .collect();
    assert_eq!(toggles.len(), 5, "{:?}", w.pins); // ~1 ms after reset, then every 500 ms
    // _delay_ms(500) is 8 000 000 cycles of busy loop; the loop around it adds a few cycles.
    let period = toggles[1].0 - toggles[0].0;
    assert!(
        (500 * PS_PER_MS..500 * PS_PER_MS + 10 * PS_PER_CYCLE).contains(&period),
        "{period}"
    );
    assert_eq!(toggles[2].0 - toggles[1].0, period);
}

#[test]
fn interrupts_uart_adc_pwm_and_eeprom() {
    const D2: u32 = 1 << 2;
    const D4: u32 = 1 << 4;
    let ms = PS_PER_MS;
    // D2 idles high (pull-up), two presses; D4 changes four times.
    let changes = [
        (0, D2),
        (100 * ms, 0),
        (120 * ms, D2),
        (300 * ms, D2 | D4),
        (310 * ms, D2),
        (320 * ms, D2 | D4),
        (400 * ms, 0),
        (420 * ms, D2),
    ];
    let rx = [(600 * ms, b'h'), (600 * ms + 87 * PS_PER_US, b'i')];
    let w = run(include_str!("fw/periph.hex"), 1010 * ms, &changes, &rx);
    assert_eq!(
        w.serial,
        "boot 0\n\
         t=250 a0=512 int0=1 pc=0\n\
         t=500 a0=512 int0=2 pc=4\n\
         HI\
         t=750 a0=512 int0=2 pc=4\n\
         t=1000 a0=512 int0=2 pc=4\n"
    );
    assert_eq!(w.adc_reads, 4);
    // OCR1A = 512 / 4 = 128 in 8-bit fast PWM: high 129 of every 256 timer ticks.
    let last_pwm = w
        .pins
        .iter()
        .rev()
        .find_map(|p| match p.1 {
            Request::PwmWrite {
                pin: 9,
                period_ns,
                high_ns,
            } => Some((period_ns, high_ns)),
            _ => None,
        })
        .expect("PWM on pin 9");
    assert_eq!(last_pwm.0 % 16_000, 0, "256 ticks of 62.5 ns × prescaler");
    assert_eq!(last_pwm.1 as u64 * 256, last_pwm.0 as u64 * 129);
}
