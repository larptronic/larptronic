//! Accurate mode (§4.4): an ATmega328P at 16 MHz, instruction by instruction, with the
//! on-chip peripherals firmware can observe (GPIO, timers 0/1/2, USART0, ADC, external and
//! pin-change interrupts, EEPROM).
//!
//! The board speaks the same [`Step`]/[`Request`] protocol as fast mode, with Arduino Uno pin
//! numbers (D0–D13, A0–A5 = 14–19). [`Avr::run`] executes until the first register write with
//! an external effect (pin drive, UART byte, ADC sample) or until `limit`; pin levels and
//! received bytes are pushed in before each batch ([`Avr::set_inputs`], [`Avr::rx`]).
//! Timers are not ticked per instruction: their counters follow from the cycle count and are
//! brought up to date on register access and at their next flag event.
//! shortcut: no analog comparator, watchdog or clock prescaler (registers store
//! values only); OCR double buffering and the compare-match one-tick delay are not modelled;
//! ADC reference is always AVcc; the Uno pinout is built in (Nano shares it; Mega needs a table).

mod decode;

use decode::{Mode, Op, Ptr, decode};
use sim_core::SimTime;
pub use sim_core::{Request, Step};
use std::collections::VecDeque;
use std::sync::Arc;

/// 16 MHz.
pub const PS_PER_CYCLE: SimTime = 62_500;
const FLASH_BYTES: usize = 32 * 1024;
const FLASH_WORDS: usize = FLASH_BYTES / 2;
const DATA: usize = 0x900;
const RAMEND: u16 = 0x8ff;

const C: u8 = 1;
const Z: u8 = 2;
const I: u8 = 0x80;

// Data-space addresses of the I/O registers used here (ATmega328P datasheet, register summary).
const PINB: u16 = 0x23;
const PORTD: u16 = 0x2b;
const TIFR0: u16 = 0x35;
const TIFR2: u16 = 0x37;
const PCIFR: u16 = 0x3b;
const EIFR: u16 = 0x3c;
const EIMSK: u16 = 0x3d;
const EECR: u16 = 0x3f;
const EEDR: u16 = 0x40;
const EEARL: u16 = 0x41;
const EEARH: u16 = 0x42;
const TCCR0A: u16 = 0x44;
const TCCR0B: u16 = 0x45;
const TCNT0: u16 = 0x46;
const OCR0A: u16 = 0x47;
const OCR0B: u16 = 0x48;
const SMCR: u16 = 0x53;
const SPCR: u16 = 0x4c;
const SPSR: u16 = 0x4d;
const SPDR: u16 = 0x4e;
const SPIF: u8 = 0x80;
const WCOL: u8 = 0x40;
const SPL: u16 = 0x5d;
const SPH: u16 = 0x5e;
const SREG: u16 = 0x5f;
const PCICR: u16 = 0x68;
const EICRA: u16 = 0x69;
const PCMSK0: u16 = 0x6b;
const PCMSK2: u16 = 0x6d;
const TIMSK0: u16 = 0x6e;
const TIMSK2: u16 = 0x70;
const ADCL: u16 = 0x78;
const ADCH: u16 = 0x79;
const ADCSRA: u16 = 0x7a;
const ADCSRB: u16 = 0x7b;
const ADMUX: u16 = 0x7c;
const TCCR1A: u16 = 0x80;
const TCCR1B: u16 = 0x81;
const TCNT1L: u16 = 0x84;
const TCNT1H: u16 = 0x85;
const ICR1L: u16 = 0x86;
const ICR1H: u16 = 0x87;
const OCR1AL: u16 = 0x88;
const OCR1AH: u16 = 0x89;
const OCR1BL: u16 = 0x8a;
const OCR1BH: u16 = 0x8b;
const TCCR2A: u16 = 0xb0;
const TCCR2B: u16 = 0xb1;
const TCNT2: u16 = 0xb2;
const OCR2A: u16 = 0xb3;
const OCR2B: u16 = 0xb4;
const TWBR: u16 = 0xb8;
const TWSR: u16 = 0xb9;
const TWAR: u16 = 0xba;
const TWDR: u16 = 0xbb;
const TWCR: u16 = 0xbc;
const TWAMR: u16 = 0xbd;
const TWINT: u8 = 0x80;
const TWEA: u8 = 0x40;
const TWSTA: u8 = 0x20;
const TWSTO: u8 = 0x10;
const TWEN: u8 = 0x04;
const TWIE: u8 = 0x01;
/// TWI lines: SDA on PC4, SCL on PC5 (pins 18, 19).
const SDA: u8 = 18;
const SCL: u8 = 19;
const UCSR0A: u16 = 0xc0;
const UCSR0B: u16 = 0xc1;
const UCSR0C: u16 = 0xc2;
const UBRR0L: u16 = 0xc4;
const UBRR0H: u16 = 0xc5;
const UDR0: u16 = 0xc6;

/// Uno pin number → (port index B=0 C=1 D=2, bit).
#[rustfmt::skip]
const PORT_BIT: [(usize, u8); 20] = [
    (2, 0), (2, 1), (2, 2), (2, 3), (2, 4), (2, 5), (2, 6), (2, 7),
    (0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5),
    (1, 0), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5),
];
pub const PINS: usize = PORT_BIT.len();

/// Timer output-compare pins: Uno pin → (timer, channel A=0/B=1).
fn oc_of(pin: usize) -> Option<(usize, u8)> {
    match pin {
        6 => Some((0, 0)),
        5 => Some((0, 1)),
        9 => Some((1, 0)),
        10 => Some((1, 1)),
        11 => Some((2, 0)),
        3 => Some((2, 1)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pin {
    Input,
    Pullup,
    Out(bool),
    /// Timer-driven pulse train.
    Pwm {
        high_ns: u32,
        period_ns: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Normal,
    Ctc,
    Fast,
    Phase,
}

const TOV: u8 = 1;
const OCFA: u8 = 2;
const OCFB: u8 = 4;
const ICF: u8 = 0x20;

#[derive(Debug, Clone, Default)]
struct Timer {
    wide: bool,
    t2: bool,
    a: u8,
    b: u8,
    cnt: u16,
    down: bool,
    ocra: u16,
    ocrb: u16,
    icr: u16,
    tifr: u8,
    timsk: u8,
    /// Cycle the counter was last brought up to date.
    synced: u64,
}

impl Timer {
    fn prescale(&self) -> u64 {
        let cs = (self.b & 7) as usize;
        if self.t2 {
            [0, 1, 8, 32, 64, 128, 256, 1024][cs]
        } else {
            [0, 1, 8, 64, 256, 1024, 0, 0][cs] // 6/7: external clock on T0/T1, not modelled
        }
    }

    fn wgm(&self) -> u8 {
        if self.wide {
            (self.a & 3) | ((self.b >> 1) & 0x0c)
        } else {
            (self.a & 3) | ((self.b >> 1) & 4)
        }
    }

    fn max(&self) -> u16 {
        if self.wide { 0xffff } else { 0xff }
    }

    fn mode(&self) -> (Kind, u16) {
        use Kind::*;
        if self.wide {
            match self.wgm() {
                1 => (Phase, 0xff),
                2 => (Phase, 0x1ff),
                3 => (Phase, 0x3ff),
                4 => (Ctc, self.ocra),
                5 => (Fast, 0xff),
                6 => (Fast, 0x1ff),
                7 => (Fast, 0x3ff),
                8 | 10 => (Phase, self.icr),
                9 | 11 => (Phase, self.ocra),
                12 => (Ctc, self.icr),
                14 => (Fast, self.icr),
                15 => (Fast, self.ocra),
                _ => (Normal, 0xffff),
            }
        } else {
            match self.wgm() {
                1 => (Phase, 0xff),
                2 => (Ctc, self.ocra),
                3 => (Fast, 0xff),
                5 => (Phase, self.ocra),
                7 => (Fast, self.ocra),
                _ => (Normal, 0xff),
            }
        }
    }

    /// One timer clock.
    fn tick(&mut self) {
        let (kind, top) = self.mode();
        if kind == Kind::Phase {
            if top == 0 {
                self.cnt = 0;
                self.tifr |= TOV;
                return;
            }
            if !self.down {
                if self.cnt >= top {
                    self.down = true;
                    self.cnt = top - 1;
                } else {
                    self.cnt += 1;
                }
            } else if self.cnt == 0 {
                self.down = false;
                self.cnt = 1;
            } else {
                self.cnt -= 1;
                if self.cnt == 0 {
                    self.tifr |= TOV;
                }
            }
        } else {
            let wrap_at = if self.cnt > top { self.max() } else { top };
            if self.cnt == wrap_at {
                self.cnt = 0;
                if kind != Kind::Ctc || wrap_at == self.max() {
                    self.tifr |= TOV;
                }
            } else {
                self.cnt += 1;
            }
            if self.wide && matches!(self.wgm(), 12 | 14) && self.cnt == self.icr {
                self.tifr |= ICF;
            }
        }
        if self.cnt == self.ocra {
            self.tifr |= OCFA;
        }
        if self.cnt == self.ocrb {
            self.tifr |= OCFB;
        }
    }

    /// Timer clocks until the next one that can set a flag, wrap or turn around (≥ 1).
    fn ticks_to_event(&self) -> u64 {
        let (kind, top) = self.mode();
        let (cnt, ocrs) = (self.cnt as u64, [self.ocra as u64, self.ocrb as u64]);
        if kind == Kind::Phase {
            if top == 0 || (!self.down && cnt >= top as u64) || (self.down && cnt == 0) {
                return 1;
            }
            let mut d = if self.down { cnt } else { top as u64 - cnt };
            for x in ocrs {
                if self.down && x < cnt {
                    d = d.min(cnt - x);
                } else if !self.down && x > cnt {
                    d = d.min(x - cnt);
                }
            }
            d
        } else {
            let wrap_at = if self.cnt > top { self.max() } else { top } as u64;
            let mut d = wrap_at - cnt + 1;
            for x in ocrs.into_iter().chain(self.wide.then_some(self.icr as u64)) {
                if x > cnt && x <= wrap_at {
                    d = d.min(x - cnt);
                }
            }
            d
        }
    }

    fn advance(&mut self, mut n: u64) {
        while n > 0 {
            let d = self.ticks_to_event();
            if d > n {
                // No flag, wrap or turn-around within these clocks.
                if self.down {
                    self.cnt -= n as u16;
                } else {
                    self.cnt += n as u16;
                }
                return;
            }
            if self.down {
                self.cnt -= (d - 1) as u16;
            } else {
                self.cnt += (d - 1) as u16;
            }
            self.tick();
            n -= d;
        }
    }

    /// Brings the counter to cycle `c` (the prescaler runs from reset, shared by all timers).
    fn sync(&mut self, c: u64) {
        let n = self.prescale();
        if n > 0 && c > self.synced {
            self.advance(c / n - self.synced / n);
        }
        self.synced = self.synced.max(c);
    }

    fn next_event(&self) -> u64 {
        match self.prescale() {
            0 => u64::MAX,
            n => (self.synced / n + self.ticks_to_event()) * n,
        }
    }

    /// What output-compare channel `ch` does to its pin, if connected.
    fn oc(&self, ch: u8) -> Option<Pin> {
        let com = (self.a >> (6 - 2 * ch)) & 3;
        if com == 0 {
            return None;
        }
        let (kind, top) = self.mode();
        let ocr = if ch == 0 { self.ocra } else { self.ocrb };
        let p = self.prescale();
        // Period in CPU cycles → pulse train (62.5 ns per cycle at 16 MHz).
        let pwm = |duty: f64, cycles: u64| {
            let period_ns = (cycles * 125 / 2).min(u32::MAX as u64) as u32;
            Pin::Pwm {
                high_ns: (duty.clamp(0.0, 1.0) * period_ns as f64 + 0.5) as u32,
                period_ns,
            }
        };
        // COM = 1 toggles channel A when TOP is OCRA (or ICR1 in fast mode): a 50% square wave.
        let toggles = ch == 0
            && if self.wide {
                matches!(self.wgm(), 9 | 11 | 14 | 15)
            } else {
                self.wgm() & 4 != 0
            };
        let max = self.max() as u64;
        Some(match (kind, com) {
            (Kind::Normal, 1) => pwm(0.5, 2 * (max + 1) * p),
            (Kind::Ctc, 1) => pwm(0.5, 2 * (top as u64 + 1) * p),
            (Kind::Normal | Kind::Ctc, 2) => Pin::Out(false),
            (Kind::Normal | Kind::Ctc, _) => Pin::Out(true),
            (Kind::Fast, 1) if toggles => pwm(0.5, 2 * (top as u64 + 1) * p),
            (_, 1) if toggles => pwm(0.5, 4 * top as u64 * p),
            (_, 1) => return None,
            (Kind::Fast, _) => {
                let d = if ocr >= top {
                    1.0
                } else {
                    (ocr as f64 + 1.0) / (top as f64 + 1.0)
                };
                pwm(if com == 3 { 1.0 - d } else { d }, (top as u64 + 1) * p)
            }
            (Kind::Phase, _) => {
                let d = if top == 0 {
                    0.0
                } else {
                    ocr.min(top) as f64 / top as f64
                };
                pwm(if com == 3 { 1.0 - d } else { d }, 2 * top as u64 * p)
            }
        })
    }
}

#[derive(Debug, Clone, Default)]
struct Usart {
    a: u8,
    b: u8,
    c: u8,
    ubrr: u16,
    /// Baud rate last announced with `UartBegin` (0: stopped).
    begun: u32,
    /// Cycle the byte in the shift register is fully sent.
    tx_end: Option<u64>,
    tx_buf: Option<u8>,
    rx: VecDeque<u8>,
    arrivals: VecDeque<(u64, u8)>,
}

const RXEN: u8 = 0x10;
const TXEN: u8 = 0x08;
const TXC: u8 = 0x40;
const DOR: u8 = 0x08;
const U2X: u8 = 0x02;

impl Usart {
    fn bit_cycles(&self) -> u64 {
        (if self.a & U2X != 0 { 8 } else { 16 }) * (self.ubrr as u64 + 1)
    }
    fn baud(&self) -> u32 {
        ((16_000_000 + self.bit_cycles() / 2) / self.bit_cycles()) as u32
    }
    fn ucsra(&self) -> u8 {
        (u8::from(!self.rx.is_empty()) << 7)
            | (self.a & (TXC | DOR | U2X | 1))
            | (u8::from(self.tx_buf.is_none()) << 5)
    }
}

/// What an answered request (`respond`) was for, oldest first.
#[derive(Debug, Clone, Copy)]
enum Waiter {
    Adc,
    /// TWI address phase (R/W bit), data byte sent, or byte received (ACK returned).
    TwiAddr(bool),
    TwiWrite,
    TwiRead(bool),
    /// SPI byte exchanged (answer: the byte read on MISO).
    Spi,
}

/// SPI controller (SPCR/SPSR/SPDR): the bus side is the simulator's, at byte level, on
/// SCK = PB5, MOSI = PB3, MISO = PB4 (pins 13, 11, 12).
/// shortcut: controller mode only; SCK/MOSI edges are not shown on the pins.
#[derive(Debug, Clone, Default)]
struct Spi {
    cr: u8,
    sr: u8,
    dr: u8,
    /// When the byte in flight is done, and the byte read back.
    done: Option<u64>,
    result: u8,
}

impl Spi {
    /// CPU cycles per SCK period: f/4, f/16, f/64, f/128, halved with SPI2X.
    fn bit_cycles(&self) -> u64 {
        [4, 16, 64, 128][(self.cr & 3) as usize] >> (self.sr & 1)
    }

    fn lsb_first(&self) -> bool {
        self.cr & 0x20 != 0
    }
}

/// TWI (I2C) in master mode: the bus side is the simulator's, at byte level.
#[derive(Debug, Clone, Default)]
struct Twi {
    br: u8,
    /// Status (bits 7–3) and prescaler (bits 1–0).
    sr: u8,
    dr: u8,
    cr: u8,
    ar: u8,
    amr: u8,
    /// This master holds the bus (START sent, no STOP yet).
    busy: bool,
    /// When the current action completes, and the status/data it leaves.
    done: Option<u64>,
    result: (u8, Option<u8>),
}

impl Twi {
    /// CPU cycles per SCL period: 16 + 2·TWBR·4^TWPS.
    fn bit_cycles(&self) -> u64 {
        16 + 2 * self.br as u64 * (1 << (2 * (self.sr & 3)))
    }
}

#[derive(Debug, Clone, Default)]
struct Adc {
    admux: u8,
    adcsra: u8,
    adcsrb: u8,
    sample: u16,
    result: u16,
    done: Option<u64>,
    started: bool,
}

/// Cloning is a snapshot (§4.7); the program is shared, not copied.
#[derive(Clone)]
pub struct Avr {
    ops: Arc<[Op]>,
    flash: Arc<[u8]>,
    data: Box<[u8; DATA]>,
    eeprom: Vec<u8>,
    pc: u32,
    sreg: u8,
    sp: u16,
    cycles: u64,
    /// `exec` runs while `cycles < stop_at`; 0 forces a stop after the current instruction.
    stop_at: u64,
    limit: u64,
    next_event: u64,
    sleeping: bool,
    /// After SEI/RETI one more instruction runs before an interrupt.
    irq_hold: bool,
    /// Pending, enabled interrupts: bit n = vector n.
    irq: u32,
    halted: Option<String>,
    out: VecDeque<(u64, Request)>,
    last_out: u64,
    emitted: [Pin; PINS],
    ddr: [u8; 3],
    port: [u8; 3],
    pin_in: [u8; 3],
    timers: [Timer; 3],
    temp: u8,
    usart: Usart,
    adc: Adc,
    twi: Twi,
    spi: Spi,
    waiting: VecDeque<Waiter>,
    eicra: u8,
    eimsk: u8,
    eifr: u8,
    pcicr: u8,
    pcifr: u8,
    pcmsk: [u8; 3],
    smcr: u8,
    eecr: u8,
    eedr: u8,
    eear: u16,
}

/// Parses Intel HEX into a 32 KiB flash image (unused bytes 0xFF, as erased flash).
pub fn parse_hex(text: &str) -> Result<Vec<u8>, String> {
    let mut flash = vec![0xff; FLASH_BYTES];
    let mut base = 0usize;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let err = |m: &str| format!("HEX line {}: {m}", n + 1);
        let digits = line.strip_prefix(':').ok_or_else(|| err("missing `:`"))?;
        if digits.len() % 2 != 0 || !digits.is_ascii() {
            return Err(err("odd or non-hex digits"));
        }
        let b = (0..digits.len() / 2)
            .map(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16))
            .collect::<Result<Vec<u8>, _>>()
            .map_err(|_| err("not hexadecimal"))?;
        if b.len() < 5 || b.len() != b[0] as usize + 5 {
            return Err(err("length does not match the record"));
        }
        if b.iter().fold(0u8, |s, x| s.wrapping_add(*x)) != 0 {
            return Err(err("bad checksum"));
        }
        let (addr, data) = (
            u16::from_be_bytes([b[1], b[2]]) as usize,
            &b[4..b.len() - 1],
        );
        match b[3] {
            0 => {
                for (i, d) in data.iter().enumerate() {
                    *flash
                        .get_mut(base + addr + i)
                        .ok_or_else(|| err("address beyond the 32 KiB flash"))? = *d;
                }
            }
            1 => break,
            2 if data.len() == 2 => base = (u16::from_be_bytes([data[0], data[1]]) as usize) << 4,
            4 if data.len() == 2 => base = (u16::from_be_bytes([data[0], data[1]]) as usize) << 16,
            3 | 5 => {}
            _ => return Err(err("unsupported record type")),
        }
    }
    Ok(flash)
}

impl Avr {
    /// Starts from reset with this flash image (at most 32 KiB).
    pub fn new(image: &[u8]) -> Result<Self, String> {
        if image.len() > FLASH_BYTES {
            return Err(format!(
                "firmware is {} bytes, flash is 32 KiB",
                image.len()
            ));
        }
        let mut flash = image.to_vec();
        flash.resize(FLASH_BYTES, 0xff);
        let word = |i: usize| u16::from_le_bytes([flash[2 * i], flash[2 * i + 1]]);
        let ops = (0..FLASH_WORDS)
            .map(|i| decode(word(i), word((i + 1) % FLASH_WORDS)))
            .collect();
        let timer = |wide, t2| Timer {
            wide,
            t2,
            ..Default::default()
        };
        Ok(Self {
            ops,
            flash: flash.into(),
            data: Box::new([0; DATA]),
            eeprom: vec![0xff; 1024],
            pc: 0,
            sreg: 0,
            sp: RAMEND,
            cycles: 0,
            stop_at: 0,
            limit: 0,
            next_event: u64::MAX,
            sleeping: false,
            irq_hold: false,
            irq: 0,
            halted: None,
            out: VecDeque::new(),
            last_out: 0,
            emitted: [Pin::Input; PINS],
            ddr: [0; 3],
            port: [0; 3],
            pin_in: [0; 3],
            timers: [timer(false, false), timer(true, false), timer(false, true)],
            temp: 0,
            usart: Usart::default(),
            adc: Adc::default(),
            twi: Twi::default(),
            spi: Spi::default(),
            waiting: VecDeque::new(),
            eicra: 0,
            eimsk: 0,
            eifr: 0,
            pcicr: 0,
            pcifr: 0,
            pcmsk: [0; 3],
            smcr: 0,
            eecr: 0,
            eedr: 0,
            eear: 0,
        })
    }

    pub fn time(&self) -> SimTime {
        self.cycles * PS_PER_CYCLE
    }

    /// Pin levels seen by the MCU (bit n = Uno pin n), applied now: edges set INTn/PCINT flags.
    pub fn set_inputs(&mut self, levels: u32) {
        let mut new = [0u8; 3];
        for (pin, &(p, b)) in PORT_BIT.iter().enumerate() {
            new[p] |= (((levels >> pin) & 1) as u8) << b;
        }
        for (p, &new_p) in new.iter().enumerate() {
            let changed = self.pin_in[p] ^ new_p;
            if changed & self.pcmsk[p] != 0 {
                self.pcifr |= 1 << p;
            }
            if p == 2 {
                for n in 0..2 {
                    let bit = 1 << (2 + n);
                    let rising = new_p & bit != 0;
                    let fires = match (self.eicra >> (2 * n)) & 3 {
                        1 => true,
                        2 => !rising,
                        3 => rising,
                        _ => false, // low level: see update_irq
                    };
                    if changed & bit != 0 && fires {
                        self.eifr |= 1 << n;
                    }
                }
            }
        }
        self.pin_in = new;
        self.update_irq();
    }

    /// A byte whose stop bit ends at `at` on UART `port` (only USART0 exists).
    pub fn rx(&mut self, port: u8, at: SimTime, byte: u8) {
        if port == 0 {
            self.usart
                .arrivals
                .push_back((at.div_ceil(PS_PER_CYCLE), byte));
            self.reschedule();
        }
    }

    /// In a sleep mode (SLEEP with SE set), until an interrupt wakes it.
    pub fn sleeping(&self) -> bool {
        self.sleeping
    }

    /// Answers the oldest request that returns a value: `AnalogRead` (0–1023) or an I2C step.
    pub fn respond(&mut self, value: i32) {
        let ack = value != 0;
        let status = |yes: u8, no: u8| if ack { yes } else { no };
        match self.waiting.pop_front() {
            Some(Waiter::Adc) => self.adc.sample = value.clamp(0, 1023) as u16,
            Some(Waiter::TwiAddr(false)) => self.twi.result = (status(0x18, 0x20), None),
            Some(Waiter::TwiAddr(true)) => self.twi.result = (status(0x40, 0x48), None),
            Some(Waiter::TwiWrite) => self.twi.result = (status(0x28, 0x30), None),
            Some(Waiter::TwiRead(acked)) => {
                let st = if acked { 0x50 } else { 0x58 };
                self.twi.result = (st, Some(value as u8));
            }
            Some(Waiter::Spi) => {
                let b = value as u8;
                self.spi.result = if self.spi.lsb_first() {
                    b.reverse_bits()
                } else {
                    b
                };
            }
            None => {}
        }
    }

    /// Runs until a request for the outside world, or until virtual time reaches `limit`
    /// (then `Wait` with the time reached).
    pub fn run(&mut self, limit: SimTime) -> Step {
        if let Some(m) = &self.halted {
            return Step::Halted(m.clone());
        }
        if let Some((c, r)) = self.out.pop_front() {
            return Step::Request(c * PS_PER_CYCLE, r);
        }
        self.limit = limit.div_ceil(PS_PER_CYCLE);
        loop {
            self.stop_at = self.limit.min(self.next_event);
            self.exec();
            if let Some(m) = &self.halted {
                return Step::Halted(m.clone());
            }
            if self.next_event <= self.cycles {
                self.events();
            }
            if let Some((c, r)) = self.out.pop_front() {
                return Step::Request(c * PS_PER_CYCLE, r);
            }
            if self.cycles >= self.limit {
                return Step::Wait(self.time());
            }
        }
    }

    fn exec(&mut self) {
        while self.cycles < self.stop_at {
            if self.irq_hold {
                self.irq_hold = false;
                self.step();
            } else if self.irq != 0 && self.sreg & I != 0 {
                self.interrupt();
            } else if self.sleeping {
                self.cycles = self.stop_at;
            } else {
                self.step();
            }
        }
    }

    fn interrupt(&mut self) {
        let v = self.irq.trailing_zeros();
        // Flags cleared by running the vector (level-triggered sources are not flags).
        match v {
            1 | 2 => self.eifr &= !(1 << (v - 1)),
            3..=5 => self.pcifr &= !(1 << (v - 3)),
            7..=9 => self.timers[2].tifr &= ![OCFA, OCFB, TOV][v as usize - 7],
            10..=13 => self.timers[1].tifr &= ![ICF, OCFA, OCFB, TOV][v as usize - 10],
            14..=16 => self.timers[0].tifr &= ![OCFA, OCFB, TOV][v as usize - 14],
            20 => self.usart.a &= !TXC,
            21 => self.adc.adcsra &= !0x10,
            _ => {}
        }
        self.sleeping = false;
        self.push_pc(self.pc);
        self.sreg &= !I;
        self.pc = v * 2;
        self.cycles += 4;
        self.update_irq();
    }

    fn update_irq(&mut self) {
        let mut m = 0u32;
        let mut set = |v: u32, on: bool| m |= u32::from(on) << v;
        let d = self.pin_in[2];
        for n in 0..2 {
            let low_level = (self.eicra >> (2 * n)) & 3 == 0 && d & (4 << n) == 0;
            set(
                1 + n as u32,
                self.eimsk & (1 << n) != 0 && (self.eifr & (1 << n) != 0 || low_level),
            );
        }
        for g in 0..3 {
            set(3 + g, self.pcicr & self.pcifr & (1 << g) != 0);
        }
        let pend = |t: &Timer, f: u8| t.timsk & t.tifr & f != 0;
        let [t0, t1, t2] = &self.timers;
        set(7, pend(t2, OCFA));
        set(8, pend(t2, OCFB));
        set(9, pend(t2, TOV));
        set(10, pend(t1, ICF));
        set(11, pend(t1, OCFA));
        set(12, pend(t1, OCFB));
        set(13, pend(t1, TOV));
        set(14, pend(t0, OCFA));
        set(15, pend(t0, OCFB));
        set(16, pend(t0, TOV));
        let (ua, ub) = (self.usart.ucsra(), self.usart.b);
        set(17, self.spi.cr & self.spi.sr & 0x80 != 0);
        set(18, ub & ua & 0x80 != 0);
        set(19, ub & ua & 0x20 != 0);
        set(20, ub & ua & 0x40 != 0);
        set(21, self.adc.adcsra & 0x18 == 0x18);
        set(22, self.eecr & 0x08 != 0);
        set(
            24,
            self.twi.cr & (TWINT | TWEN | TWIE) == TWINT | TWEN | TWIE,
        );
        self.irq = m;
    }

    fn reschedule(&mut self) {
        let t = self
            .timers
            .iter()
            .map(Timer::next_event)
            .min()
            .unwrap_or(u64::MAX);
        let u = self.usart.tx_end.unwrap_or(u64::MAX);
        let r = self.usart.arrivals.front().map_or(u64::MAX, |a| a.0);
        let a = self.adc.done.unwrap_or(u64::MAX);
        let w = self.twi.done.unwrap_or(u64::MAX);
        let p = self.spi.done.unwrap_or(u64::MAX);
        self.next_event = t.min(u).min(r).min(a).min(w).min(p);
        self.stop_at = self.stop_at.min(self.next_event);
    }

    fn events(&mut self) {
        let now = self.cycles;
        for t in &mut self.timers {
            if t.next_event() <= now {
                t.sync(now);
            }
        }
        while let Some(end) = self.usart.tx_end.filter(|&e| e <= now) {
            if let Some(b) = self.usart.tx_buf.take() {
                self.emit_at(
                    end,
                    Request::UartWrite {
                        port: 0,
                        bytes: vec![b],
                    },
                );
                self.usart.tx_end = Some(end + 10 * self.usart.bit_cycles());
            } else {
                self.usart.tx_end = None;
                self.usart.a |= TXC;
            }
        }
        while let Some(&(_, b)) = self.usart.arrivals.front().filter(|a| a.0 <= now) {
            self.usart.arrivals.pop_front();
            if self.usart.b & RXEN != 0 {
                if self.usart.rx.len() < 2 {
                    self.usart.rx.push_back(b);
                } else {
                    self.usart.a |= DOR;
                }
            }
        }
        if self.twi.done.is_some_and(|d| d <= now) {
            self.twi.done = None;
            let (st, data) = self.twi.result;
            self.twi.sr = st | (self.twi.sr & 3);
            if let Some(b) = data {
                self.twi.dr = b;
            }
            self.twi.cr |= TWINT;
        }
        if self.spi.done.is_some_and(|d| d <= now) {
            self.spi.done = None;
            self.spi.dr = self.spi.result;
            self.spi.sr |= SPIF;
        }
        if let Some(done) = self.adc.done.filter(|&d| d <= now) {
            self.adc.done = None;
            self.adc.result = self.adc.sample;
            self.adc.adcsra = (self.adc.adcsra & !0x40) | 0x10;
            if self.adc.adcsra & 0x20 != 0 && self.adc.adcsrb & 7 == 0 {
                self.adc_start(done); // free running
            }
        }
        self.update_irq();
        self.reschedule();
    }

    fn emit_at(&mut self, c: u64, r: Request) {
        match r {
            Request::AnalogRead { .. } => self.waiting.push_back(Waiter::Adc),
            Request::I2cStart { read, .. } => self.waiting.push_back(Waiter::TwiAddr(read)),
            Request::I2cWrite { .. } => self.waiting.push_back(Waiter::TwiWrite),
            Request::I2cRead { ack } => self.waiting.push_back(Waiter::TwiRead(ack)),
            Request::SpiTransfer { .. } => self.waiting.push_back(Waiter::Spi),
            _ => {}
        }
        let c = c.max(self.last_out);
        self.last_out = c;
        self.out.push_back((c, r));
        self.stop_at = 0;
    }

    fn emit(&mut self, r: Request) {
        self.emit_at(self.cycles, r);
    }

    fn pin_state(&self, pin: usize) -> Pin {
        let (p, b) = PORT_BIT[pin];
        let m = 1 << b;
        if pin == 1 && self.usart.b & TXEN != 0 {
            return Pin::Out(true);
        }
        let out = self.ddr[p] & m != 0 && !(pin == 0 && self.usart.b & RXEN != 0);
        let high = self.port[p] & m != 0;
        if out {
            oc_of(pin)
                .and_then(|(t, ch)| self.timers[t].oc(ch))
                .unwrap_or(Pin::Out(high))
        } else if high {
            Pin::Pullup
        } else {
            Pin::Input
        }
    }

    fn update_pins(&mut self) {
        for pin in 0..PINS {
            let (old, new) = (self.emitted[pin], self.pin_state(pin));
            if old == new {
                continue;
            }
            self.emitted[pin] = new;
            let p = pin as u8;
            let was_out = matches!(old, Pin::Out(_) | Pin::Pwm { .. });
            match new {
                Pin::Input => self.emit(Request::PinMode { pin: p, mode: 0 }),
                Pin::Pullup => self.emit(Request::PinMode { pin: p, mode: 2 }),
                Pin::Out(high) => {
                    if !was_out {
                        self.emit(Request::PinMode { pin: p, mode: 1 });
                    }
                    if was_out || high {
                        self.emit(Request::DigitalWrite { pin: p, high });
                    }
                }
                Pin::Pwm { high_ns, period_ns } => {
                    if !was_out {
                        self.emit(Request::PinMode { pin: p, mode: 1 });
                    }
                    self.emit(Request::PwmWrite {
                        pin: p,
                        period_ns,
                        high_ns,
                    });
                }
            }
        }
    }

    fn usart_config(&mut self) {
        let on = self.usart.b & (RXEN | TXEN) != 0;
        let baud = if on { self.usart.baud() } else { 0 };
        if baud != self.usart.begun {
            self.usart.begun = baud;
            self.emit(Request::UartBegin { port: 0, baud });
        }
    }

    /// SPDR written: a controller starts exchanging the byte (WCOL if one is in flight).
    fn spi_write(&mut self, v: u8) {
        self.spi.sr &= !SPIF;
        if self.spi.cr & 0x50 != 0x50 {
            self.spi.dr = v; // disabled or not controller: nothing is sent
            return;
        }
        if self.spi.done.is_some() {
            self.spi.sr |= WCOL;
            return;
        }
        let byte = if self.spi.lsb_first() {
            v.reverse_bits()
        } else {
            v
        };
        self.emit(Request::SpiTransfer {
            sck: 13,
            mosi: 11,
            miso: 12,
            byte,
        });
        self.spi.done = Some(self.cycles + 8 * self.spi.bit_cycles());
        self.update_irq();
        self.reschedule();
    }

    /// TWCR written: writing TWINT = 1 starts the action the other bits select.
    fn twi_control(&mut self, v: u8) {
        let go = v & TWINT != 0;
        self.twi.cr = (v & !TWINT) | if go { 0 } else { self.twi.cr & TWINT };
        if v & TWEN == 0 {
            (self.twi.busy, self.twi.done) = (false, None);
            return;
        }
        if !go {
            return;
        }
        let bit = self.twi.bit_cycles();
        let now = self.cycles;
        if v & TWSTA != 0 {
            let st = if self.twi.busy { 0x10 } else { 0x08 };
            (self.twi.busy, self.twi.result, self.twi.done) = (true, (st, None), Some(now + bit));
        } else if v & TWSTO != 0 {
            // shortcut: STOP completes at once (the hardware takes about one SCL period).
            if self.twi.busy {
                self.emit(Request::I2cStop);
            }
            self.twi.busy = false;
            self.twi.cr &= !TWSTO;
            self.twi.sr = 0xf8 | (self.twi.sr & 3);
        } else {
            let request = match self.twi.sr & 0xf8 {
                0x08 | 0x10 => Request::I2cStart {
                    sda: SDA,
                    scl: SCL,
                    addr: self.twi.dr >> 1,
                    read: self.twi.dr & 1 != 0,
                },
                0x18 | 0x20 | 0x28 | 0x30 => Request::I2cWrite { byte: self.twi.dr },
                0x40 | 0x50 => Request::I2cRead { ack: v & TWEA != 0 },
                _ => return, // after a NACK in receive mode only START or STOP make sense
            };
            self.emit(request);
            self.twi.done = Some(now + 9 * bit);
        }
        self.reschedule();
    }

    fn adc_start(&mut self, at: u64) {
        let ch = self.adc.admux & 0x0f;
        match ch {
            // ADC6/7 (pins 20/21) are on the Nano's TQFP package only; the UNO reports BAD_PIN.
            0..=7 => self.emit_at(at, Request::AnalogRead { pin: 14 + ch }),
            8 => self.adc.sample = 352, // temperature sensor ≈ 25 °C (typical, uncalibrated)
            14 => self.adc.sample = 225, // 1.1 V bandgap against 5 V AVcc
            _ => self.adc.sample = 0,   // 15 is GND
        }
        let div = [2, 2, 4, 8, 16, 32, 64, 128][(self.adc.adcsra & 7) as usize];
        let conv = if self.adc.started { 13 } else { 25 };
        self.adc.started = true;
        self.adc.adcsra |= 0x40;
        self.adc.done = Some(at + div * conv);
    }

    fn sync_timers(&mut self) {
        let now = self.cycles;
        for t in &mut self.timers {
            t.sync(now);
        }
    }

    fn io_read(&mut self, a: u16) -> u8 {
        match a {
            0x23 | 0x26 | 0x29 => self.pin_in[((a - PINB) / 3) as usize],
            0x24 | 0x27 | 0x2a => self.ddr[((a - PINB) / 3) as usize],
            0x25 | 0x28 | 0x2b => self.port[((a - PINB) / 3) as usize],
            TIFR0..=TIFR2 => {
                self.sync_timers();
                self.timers[(a - TIFR0) as usize].tifr
            }
            PCIFR => self.pcifr,
            EIFR => self.eifr,
            EIMSK => self.eimsk,
            EECR => self.eecr,
            EEDR => self.eedr,
            EEARL => self.eear as u8,
            EEARH => (self.eear >> 8) as u8,
            TCCR0A => self.timers[0].a,
            TCCR0B => self.timers[0].b,
            TCNT0 | TCNT2 | TCNT1L => {
                self.sync_timers();
                let t = &self.timers[match a {
                    TCNT0 => 0,
                    TCNT2 => 2,
                    _ => 1,
                }];
                self.temp = (t.cnt >> 8) as u8;
                t.cnt as u8
            }
            OCR0A => self.timers[0].ocra as u8,
            OCR0B => self.timers[0].ocrb as u8,
            SMCR => self.smcr,
            SPL => self.sp as u8,
            SPH => (self.sp >> 8) as u8,
            SREG => self.sreg,
            PCICR => self.pcicr,
            EICRA => self.eicra,
            PCMSK0..=PCMSK2 => self.pcmsk[(a - PCMSK0) as usize],
            TIMSK0..=TIMSK2 => self.timers[(a - TIMSK0) as usize].timsk,
            ADCL | ADCH => {
                let v = if self.adc.admux & 0x20 != 0 {
                    self.adc.result << 6
                } else {
                    self.adc.result
                };
                if a == ADCL { v as u8 } else { (v >> 8) as u8 }
            }
            ADCSRA => self.adc.adcsra,
            ADCSRB => self.adc.adcsrb,
            ADMUX => self.adc.admux,
            SPCR => self.spi.cr,
            SPSR => self.spi.sr,
            SPDR => {
                // shortcut: any SPDR access clears SPIF/WCOL (the chip wants SPSR read first).
                self.spi.sr &= !(SPIF | WCOL);
                self.update_irq();
                self.spi.dr
            }
            TWBR => self.twi.br,
            TWSR => self.twi.sr,
            TWAR => self.twi.ar,
            TWDR => self.twi.dr,
            TWCR => self.twi.cr,
            TWAMR => self.twi.amr,
            TCCR1A => self.timers[1].a,
            TCCR1B => self.timers[1].b,
            TCNT1H | ICR1H => self.temp,
            ICR1L => {
                self.temp = (self.timers[1].icr >> 8) as u8;
                self.timers[1].icr as u8
            }
            OCR1AL => self.timers[1].ocra as u8,
            OCR1AH => (self.timers[1].ocra >> 8) as u8,
            OCR1BL => self.timers[1].ocrb as u8,
            OCR1BH => (self.timers[1].ocrb >> 8) as u8,
            TCCR2A => self.timers[2].a,
            TCCR2B => self.timers[2].b,
            OCR2A => self.timers[2].ocra as u8,
            OCR2B => self.timers[2].ocrb as u8,
            UCSR0A => self.usart.ucsra(),
            UCSR0B => self.usart.b,
            UCSR0C => self.usart.c,
            UBRR0L => self.usart.ubrr as u8,
            UBRR0H => (self.usart.ubrr >> 8) as u8,
            UDR0 => {
                let v = self.usart.rx.pop_front().unwrap_or(0);
                self.usart.a &= !DOR;
                self.update_irq();
                v
            }
            _ => self.data[a as usize],
        }
    }

    fn io_write(&mut self, a: u16, v: u8) {
        match a {
            0x23 | 0x26 | 0x29 => {
                self.port[((a - PINB) / 3) as usize] ^= v; // writing 1 to PINx toggles PORTx
                self.update_pins();
            }
            0x24 | 0x27 | 0x2a => {
                self.ddr[((a - PINB) / 3) as usize] = v;
                self.update_pins();
            }
            0x25 | 0x28 | PORTD => {
                self.port[((a - PINB) / 3) as usize] = v;
                self.update_pins();
            }
            TIFR0..=TIFR2 => {
                self.sync_timers();
                self.timers[(a - TIFR0) as usize].tifr &= !v;
            }
            PCIFR => self.pcifr &= !v,
            EIFR => self.eifr &= !v,
            EIMSK => self.eimsk = v & 3,
            EECR => self.eeprom_control(v),
            EEDR => self.eedr = v,
            EEARL => self.eear = (self.eear & 0x300) | v as u16,
            EEARH => self.eear = (self.eear & 0xff) | ((v as u16 & 3) << 8),
            SMCR => self.smcr = v,
            SPL => self.sp = (self.sp & 0xff00) | v as u16,
            SPH => self.sp = (self.sp & 0xff) | ((v as u16) << 8),
            SREG => self.sreg = v,
            PCICR => self.pcicr = v & 7,
            EICRA => self.eicra = v & 0x0f,
            PCMSK0..=PCMSK2 => self.pcmsk[(a - PCMSK0) as usize] = v,
            ADCSRA => {
                let start = v & 0xc0 == 0xc0 && self.adc.adcsra & 0x40 == 0;
                let adif = self.adc.adcsra & 0x10 & !v;
                self.adc.adcsra = (v & !0x50) | adif | (self.adc.adcsra & 0x40);
                if v & 0x80 == 0 {
                    self.adc.adcsra &= !0x40;
                    self.adc.done = None;
                    self.adc.started = false;
                } else if start {
                    self.adc_start(self.cycles);
                }
            }
            ADCSRB => self.adc.adcsrb = v,
            ADMUX => self.adc.admux = v,
            SPCR => {
                self.spi.cr = v;
                self.update_irq();
            }
            SPSR => self.spi.sr = (self.spi.sr & (SPIF | WCOL)) | (v & 1),
            SPDR => self.spi_write(v),
            TWBR => self.twi.br = v,
            TWSR => self.twi.sr = (self.twi.sr & 0xf8) | (v & 3),
            TWAR => self.twi.ar = v,
            TWDR => self.twi.dr = v, // shortcut: no TWWC write-collision flag
            TWCR => self.twi_control(v),
            TWAMR => self.twi.amr = v,
            UCSR0A => {
                self.usart.a = (self.usart.a & !(U2X | 1)) | (v & (U2X | 1));
                self.usart.a &= !(v & TXC);
                self.usart_config();
            }
            UCSR0B => {
                self.usart.b = v;
                self.usart_config();
                self.update_pins();
            }
            UCSR0C => self.usart.c = v,
            UBRR0L => {
                self.usart.ubrr = (self.usart.ubrr & 0xf00) | v as u16;
                self.usart_config();
            }
            UBRR0H => {
                self.usart.ubrr = (self.usart.ubrr & 0xff) | ((v as u16 & 0x0f) << 8);
                self.usart_config();
            }
            UDR0 => self.transmit(v),
            TCCR0A..=OCR0B
            | TIMSK0..=TIMSK2
            | TCCR1A
            | TCCR1B
            | TCNT1L..=OCR1BH
            | TCCR2A..=OCR2B => {
                self.sync_timers();
                let temp = self.temp as u16;
                let word = (temp << 8) | v as u16;
                match a {
                    TCCR0A => self.timers[0].a = v,
                    TCCR0B => self.timers[0].b = v & 0x0f,
                    TCNT0 => self.timers[0].cnt = v as u16,
                    OCR0A => self.timers[0].ocra = v as u16,
                    OCR0B => self.timers[0].ocrb = v as u16,
                    TIMSK0..=TIMSK2 => self.timers[(a - TIMSK0) as usize].timsk = v,
                    TCCR1A => self.timers[1].a = v,
                    TCCR1B => self.timers[1].b = v & 0x1f,
                    TCNT1H | ICR1H | OCR1AH | OCR1BH => self.temp = v, // 16-bit write: high byte first
                    TCNT1L => self.timers[1].cnt = word,
                    ICR1L => self.timers[1].icr = word,
                    OCR1AL => self.timers[1].ocra = word,
                    OCR1BL => self.timers[1].ocrb = word,
                    TCCR2A => self.timers[2].a = v,
                    TCCR2B => self.timers[2].b = v & 0x0f,
                    TCNT2 => self.timers[2].cnt = v as u16,
                    OCR2A => self.timers[2].ocra = v as u16,
                    _ => self.timers[2].ocrb = v as u16,
                }
                self.update_pins();
            }
            _ => {
                if let Some(x) = self.data.get_mut(a as usize) {
                    *x = v;
                }
            }
        }
        self.update_irq();
        self.reschedule();
    }

    fn eeprom_control(&mut self, v: u8) {
        let a = self.eear as usize & 0x3ff;
        if v & 1 != 0 {
            self.eedr = self.eeprom[a]; // EERE
            self.cycles += 4;
        }
        if v & 2 != 0 && self.eecr & 4 != 0 {
            // EEPE after EEMPE. shortcut: the 3.4 ms write completes at once.
            self.eeprom[a] = match (self.eecr >> 4) & 3 {
                0 => self.eedr,
                1 => 0xff,
                2 => self.eeprom[a] & self.eedr,
                _ => self.eeprom[a],
            };
            self.cycles += 2;
            self.eecr &= !4;
            return;
        }
        self.eecr = v & 0x3c;
    }

    fn transmit(&mut self, b: u8) {
        if self.usart.b & TXEN == 0 {
            return;
        }
        if self.usart.tx_end.is_none() {
            self.emit(Request::UartWrite {
                port: 0,
                bytes: vec![b],
            });
            self.usart.tx_end = Some(self.cycles + 10 * self.usart.bit_cycles());
        } else if self.usart.tx_buf.is_none() {
            self.usart.tx_buf = Some(b);
        } // else: written while UDRE was clear, the byte is lost
    }

    fn ld(&mut self, a: u16) -> u8 {
        match a {
            0x100..RAMEND_PLUS1 => self.data[a as usize],
            0..0x20 => self.data[a as usize],
            0x20..0x100 => self.io_read(a),
            _ => 0,
        }
    }

    fn st(&mut self, a: u16, v: u8) {
        match a {
            0x100..RAMEND_PLUS1 | 0..0x20 => self.data[a as usize] = v,
            0x20..0x100 => self.io_write(a, v),
            _ => {}
        }
    }

    fn push(&mut self, v: u8) {
        self.st(self.sp, v);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pop(&mut self) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        self.ld(self.sp)
    }

    fn push_pc(&mut self, pc: u32) {
        self.push(pc as u8);
        self.push((pc >> 8) as u8);
    }

    fn pop_pc(&mut self) -> u32 {
        let hi = self.pop() as u32;
        let lo = self.pop() as u32;
        ((hi << 8) | lo) & (FLASH_WORDS as u32 - 1)
    }

    fn r(&self, n: u8) -> u8 {
        self.data[n as usize]
    }

    fn set_r(&mut self, n: u8, v: u8) {
        self.data[n as usize] = v;
    }

    fn word(&self, n: u8) -> u16 {
        u16::from_le_bytes([self.r(n), self.r(n + 1)])
    }

    fn set_word(&mut self, n: u8, v: u16) {
        let [lo, hi] = v.to_le_bytes();
        self.set_r(n, lo);
        self.set_r(n + 1, hi);
    }

    /// Sets H S V N Z C from an 8-bit result (`z` false keeps Z clear-only, for SBC/CPC).
    fn arith(&mut self, r: u8, carries: u8, v: u8, z: bool) {
        let (n, v) = (r >> 7, v & 1);
        self.sreg = (self.sreg & 0xc0)
            | (((carries >> 3) & 1) << 5)
            | ((n ^ v) << 4)
            | (v << 3)
            | (n << 2)
            | (u8::from(z) << 1)
            | (carries >> 7);
    }

    fn add_flags(&mut self, a: u8, b: u8, r: u8) {
        let c = (a & b) | (b & !r) | (!r & a);
        let v = ((a & b & !r) | (!a & !b & r)) >> 7;
        self.arith(r, c, v, r == 0);
    }

    fn sub_flags(&mut self, a: u8, b: u8, r: u8, keep_z: bool) {
        let c = (!a & b) | (b & r) | (r & !a);
        let v = ((a & !b & !r) | (!a & b & r)) >> 7;
        let z = r == 0 && (!keep_z || self.sreg & Z != 0);
        self.arith(r, c, v, z);
    }

    /// S V N Z from `r` with V = `v`; `keep` masks the flags left as they were.
    fn nzv(&mut self, r: u8, v: u8, c: Option<bool>) {
        let n = r >> 7;
        let keep = if c.is_some() { 0xe0 } else { 0xe1 };
        self.sreg = (self.sreg & keep)
            | ((n ^ v) << 4)
            | (v << 3)
            | (n << 2)
            | (u8::from(r == 0) << 1)
            | c.map_or(0, u8::from);
    }

    fn mul_flags(&mut self, r: u16, c: bool) {
        self.sreg = (self.sreg & !(Z | C)) | (u8::from(r == 0) << 1) | u8::from(c);
    }

    fn ptr_addr(&mut self, p: Ptr, m: Mode) -> u16 {
        let n = p as u8;
        let v = self.word(n);
        match m {
            Mode::Disp(q) => v.wrapping_add(q as u16),
            Mode::PostInc => {
                self.set_word(n, v.wrapping_add(1));
                v
            }
            Mode::PreDec => {
                let v = v.wrapping_sub(1);
                self.set_word(n, v);
                v
            }
        }
    }

    fn skip(&mut self) {
        let w = self.ops[self.pc as usize].words();
        self.pc = (self.pc + w) & (FLASH_WORDS as u32 - 1);
        self.cycles += w as u64;
    }

    fn branch(&mut self, k: i32) {
        self.pc = (self.pc as i32 + k) as u32 & (FLASH_WORDS as u32 - 1);
    }

    fn step(&mut self) {
        let op = self.ops[self.pc as usize];
        self.pc = (self.pc + 1) & (FLASH_WORDS as u32 - 1);
        self.cycles += 1;
        match op {
            Op::Nop => {}
            Op::Movw(d, r) => {
                let v = self.word(r);
                self.set_word(d, v);
            }
            Op::Mul(d, r) => {
                let p = self.r(d) as u16 * self.r(r) as u16;
                self.set_word(0, p);
                self.mul_flags(p, p & 0x8000 != 0);
                self.cycles += 1;
            }
            Op::Muls(d, r)
            | Op::Mulsu(d, r)
            | Op::Fmul(d, r)
            | Op::Fmuls(d, r)
            | Op::Fmulsu(d, r) => {
                let (a, b) = (self.r(d), self.r(r));
                let p = match op {
                    Op::Muls(..) | Op::Fmuls(..) => (a as i8 as i16 * b as i8 as i16) as u16,
                    Op::Mulsu(..) | Op::Fmulsu(..) => (a as i8 as i16 * b as i16) as u16,
                    _ => a as u16 * b as u16,
                };
                let r = if matches!(op, Op::Muls(..) | Op::Mulsu(..)) {
                    p
                } else {
                    p << 1
                };
                self.set_word(0, r);
                self.mul_flags(r, p & 0x8000 != 0);
                self.cycles += 1;
            }
            Op::Add(d, r) | Op::Adc(d, r) => {
                let (a, b) = (self.r(d), self.r(r));
                let c = u8::from(matches!(op, Op::Adc(..)) && self.sreg & C != 0);
                let res = a.wrapping_add(b).wrapping_add(c);
                self.add_flags(a, b, res);
                self.set_r(d, res);
            }
            Op::Sub(d, r) | Op::Sbc(d, r) | Op::Cp(d, r) | Op::Cpc(d, r) => {
                let (a, b) = (self.r(d), self.r(r));
                let carry = matches!(op, Op::Sbc(..) | Op::Cpc(..));
                let res = a
                    .wrapping_sub(b)
                    .wrapping_sub(u8::from(carry && self.sreg & C != 0));
                self.sub_flags(a, b, res, carry);
                if matches!(op, Op::Sub(..) | Op::Sbc(..)) {
                    self.set_r(d, res);
                }
            }
            Op::Subi(d, k) | Op::Sbci(d, k) | Op::Cpi(d, k) => {
                let a = self.r(d);
                let carry = matches!(op, Op::Sbci(..));
                let res = a
                    .wrapping_sub(k)
                    .wrapping_sub(u8::from(carry && self.sreg & C != 0));
                self.sub_flags(a, k, res, carry);
                if !matches!(op, Op::Cpi(..)) {
                    self.set_r(d, res);
                }
            }
            Op::Cpse(d, r) => {
                if self.r(d) == self.r(r) {
                    self.skip();
                }
            }
            Op::And(d, r) | Op::Eor(d, r) | Op::Or(d, r) => {
                let (a, b) = (self.r(d), self.r(r));
                let res = match op {
                    Op::And(..) => a & b,
                    Op::Eor(..) => a ^ b,
                    _ => a | b,
                };
                self.nzv(res, 0, None);
                self.set_r(d, res);
            }
            Op::Andi(d, k) | Op::Ori(d, k) => {
                let res = if matches!(op, Op::Andi(..)) {
                    self.r(d) & k
                } else {
                    self.r(d) | k
                };
                self.nzv(res, 0, None);
                self.set_r(d, res);
            }
            Op::Mov(d, r) => self.set_r(d, self.r(r)),
            Op::Ldi(d, k) => self.set_r(d, k),
            Op::Ld(d, p, m) => {
                let a = self.ptr_addr(p, m);
                let v = self.ld(a);
                self.set_r(d, v);
                self.cycles += 1;
            }
            Op::St(p, m, r) => {
                let v = self.r(r);
                let a = self.ptr_addr(p, m);
                self.cycles += 1; // effects are timed at the end of the instruction
                self.st(a, v);
            }
            Op::Lds(d, a) => {
                self.pc = (self.pc + 1) & (FLASH_WORDS as u32 - 1);
                self.cycles += 1;
                let v = self.ld(a);
                self.set_r(d, v);
            }
            Op::Sts(a, r) => {
                self.pc = (self.pc + 1) & (FLASH_WORDS as u32 - 1);
                self.cycles += 1;
                self.st(a, self.r(r));
            }
            Op::Lpm(d, inc) => {
                let z = self.word(30);
                self.set_r(d, self.flash[z as usize & (FLASH_BYTES - 1)]);
                if inc {
                    self.set_word(30, z.wrapping_add(1));
                }
                self.cycles += 2;
            }
            Op::Push(r) => {
                self.cycles += 1;
                self.push(self.r(r));
            }
            Op::Pop(d) => {
                let v = self.pop();
                self.set_r(d, v);
                self.cycles += 1;
            }
            Op::Com(d) => {
                let res = !self.r(d);
                self.nzv(res, 0, Some(true));
                self.set_r(d, res);
            }
            Op::Neg(d) => {
                let a = self.r(d);
                let res = 0u8.wrapping_sub(a);
                self.sub_flags(0, a, res, false);
                self.set_r(d, res);
            }
            Op::Swap(d) => self.set_r(d, self.r(d).rotate_left(4)),
            Op::Inc(d) | Op::Dec(d) => {
                let a = self.r(d);
                let (res, v) = if matches!(op, Op::Inc(_)) {
                    (a.wrapping_add(1), a == 0x7f)
                } else {
                    (a.wrapping_sub(1), a == 0x80)
                };
                self.nzv(res, u8::from(v), None);
                self.set_r(d, res);
            }
            Op::Asr(d) | Op::Lsr(d) | Op::Ror(d) => {
                let a = self.r(d);
                let top = match op {
                    Op::Asr(_) => a & 0x80,
                    Op::Lsr(_) => 0,
                    _ => (self.sreg & C) << 7,
                };
                let res = (a >> 1) | top;
                let c = a & 1;
                self.nzv(res, (res >> 7) ^ c, Some(c != 0));
                self.set_r(d, res);
            }
            Op::Bset(s) => {
                if s == 7 && self.sreg & I == 0 {
                    self.irq_hold = true;
                }
                self.sreg |= 1 << s;
            }
            Op::Bclr(s) => self.sreg &= !(1 << s),
            Op::Ret | Op::Reti => {
                self.pc = self.pop_pc();
                if op == Op::Reti {
                    self.sreg |= I;
                    self.irq_hold = true;
                }
                self.cycles += 3;
            }
            Op::Sleep => self.sleeping = self.smcr & 1 != 0,
            Op::Ijmp => {
                self.pc = self.word(30) as u32 & (FLASH_WORDS as u32 - 1);
                self.cycles += 1;
            }
            Op::Icall => {
                self.push_pc(self.pc);
                self.pc = self.word(30) as u32 & (FLASH_WORDS as u32 - 1);
                self.cycles += 2;
            }
            Op::Jmp(k) => {
                self.pc = k & (FLASH_WORDS as u32 - 1);
                self.cycles += 2;
            }
            Op::Call(k) => {
                self.push_pc(self.pc + 1);
                self.pc = k & (FLASH_WORDS as u32 - 1);
                self.cycles += 3;
            }
            Op::Adiw(d, k) | Op::Sbiw(d, k) => {
                let w = self.word(d);
                let add = matches!(op, Op::Adiw(..));
                let res = if add {
                    w.wrapping_add(k as u16)
                } else {
                    w.wrapping_sub(k as u16)
                };
                let (w15, r15) = ((w >> 15) as u8, (res >> 15) as u8);
                let (v, c) = if add {
                    ((!w15 & r15) & 1, (!r15 & w15) & 1)
                } else {
                    ((w15 & !r15) & 1, (r15 & !w15) & 1)
                };
                self.sreg = (self.sreg & 0xe0)
                    | ((r15 ^ v) << 4)
                    | (v << 3)
                    | (r15 << 2)
                    | (u8::from(res == 0) << 1)
                    | c;
                self.set_word(d, res);
                self.cycles += 1;
            }
            Op::Sbi(a, b) | Op::Cbi(a, b) => {
                let addr = a as u16 + 0x20;
                let m = 1 << b;
                // On PINx and flag registers only the addressed bit is written (as 1).
                let flags = matches!(addr, 0x23 | 0x26 | 0x29 | TIFR0..=TIFR2 | PCIFR | EIFR);
                self.cycles += 1;
                match (op, flags) {
                    (Op::Sbi(..), true) => self.io_write(addr, m),
                    (_, true) => {}
                    (Op::Sbi(..), false) => {
                        let v = self.io_read(addr);
                        self.io_write(addr, v | m);
                    }
                    _ => {
                        let v = self.io_read(addr);
                        self.io_write(addr, v & !m);
                    }
                }
            }
            Op::Sbic(a, b) | Op::Sbis(a, b) => {
                let set = self.io_read(a as u16 + 0x20) & (1 << b) != 0;
                if set == matches!(op, Op::Sbis(..)) {
                    self.skip();
                }
            }
            Op::Sbrc(r, b) | Op::Sbrs(r, b) => {
                let set = self.r(r) & (1 << b) != 0;
                if set == matches!(op, Op::Sbrs(..)) {
                    self.skip();
                }
            }
            Op::In(d, a) => {
                let v = self.io_read(a as u16 + 0x20);
                self.set_r(d, v);
            }
            Op::Out(a, r) => self.io_write(a as u16 + 0x20, self.r(r)),
            Op::Rjmp(k) => {
                self.branch(k as i32);
                self.cycles += 1;
            }
            Op::Rcall(k) => {
                self.push_pc(self.pc);
                self.branch(k as i32);
                self.cycles += 2;
            }
            Op::Brbs(s, k) | Op::Brbc(s, k) => {
                if (self.sreg >> s) & 1 == u8::from(matches!(op, Op::Brbs(..))) {
                    self.branch(k as i32);
                    self.cycles += 1;
                }
            }
            Op::Bld(d, b) => {
                let t = (self.sreg >> 6) & 1;
                self.set_r(d, (self.r(d) & !(1 << b)) | (t << b));
            }
            Op::Bst(d, b) => {
                self.sreg = (self.sreg & !0x40) | (((self.r(d) >> b) & 1) << 6);
            }
            Op::Illegal(w) => {
                let at = (self.pc.wrapping_sub(1) & (FLASH_WORDS as u32 - 1)) * 2;
                self.halted = Some(format!("illegal instruction {w:#06x} at {at:#06x}"));
                self.stop_at = 0;
            }
        }
    }
}

const RAMEND_PLUS1: u16 = RAMEND + 1;

#[cfg(test)]
mod tests {
    use super::*;

    fn avr(words: &[u16]) -> Avr {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Avr::new(&bytes).unwrap()
    }

    fn steps(a: &mut Avr, n: usize) {
        for _ in 0..n {
            a.step();
        }
    }

    #[test]
    fn arithmetic_flags_follow_the_instruction_set_manual() {
        // ldi r16,0x7f ; ldi r17,1 ; add r16,r17 → 0x80: V N H set, C Z clear
        let mut a = avr(&[0xe70f, 0xe011, 0x0f01]);
        steps(&mut a, 3);
        assert_eq!(a.r(16), 0x80);
        assert_eq!(a.sreg & 0x3f, 0b10_1100); // H . V N . .  (S = N^V = 0)
        // ldi r16,0 ; ldi r17,1 ; sub r16,r17 → 0xff: C H N S set
        let mut a = avr(&[0xe000, 0xe011, 0x1b01]);
        steps(&mut a, 3);
        assert_eq!(a.r(16), 0xff);
        assert_eq!(a.sreg & 0x3f, 0b11_0101);
        // 16-bit compare 0x0100 vs 0x0100 with cp/cpc keeps Z only when both bytes are equal
        // ldi r24,0 ; ldi r25,1 ; ldi r26,0 ; ldi r27,1 ; cp r24,r26 ; cpc r25,r27
        let mut a = avr(&[0xe080, 0xe091, 0xe0a0, 0xe0b1, 0x178a, 0x079b]);
        steps(&mut a, 6);
        assert_eq!(a.sreg & (Z | C), Z);
        // sbiw r24,1 from 0 → 0xffff, C N S set
        let mut a = avr(&[0xe080, 0xe090, 0x9701]);
        steps(&mut a, 3);
        assert_eq!((a.word(24), a.sreg & 0x1f), (0xffff, 0b1_0101));
        // ldi r16,-3 (0xfd) ; ldi r17,4 ; muls r16,r17 → -12 in r1:r0, C set (negative)
        let mut a = avr(&[0xef0d, 0xe014, 0x0201]);
        steps(&mut a, 3);
        assert_eq!((a.word(0) as i16, a.sreg & C), (-12, C));
        // asr of 0x81 → 0xc0, C=1, N=1, V=N^C=0
        let mut a = avr(&[0xe801, 0x9505]);
        steps(&mut a, 2);
        assert_eq!((a.r(16), a.sreg & 0x1f), (0xc0, 0b1_0101));
    }

    #[test]
    fn calls_branches_and_cycles() {
        // rcall +1 ; rjmp -1 (halt loop) ; ret        → call, ret, then loop
        let mut a = avr(&[0xd001, 0xcfff, 0x9508]);
        steps(&mut a, 2);
        assert_eq!((a.pc, a.cycles, a.sp), (1, 7, RAMEND));
        // ldi r16,3 ; dec r16 ; brne -2  → 1 + 3 + 2 + 2 + 1 cycles
        let mut a = avr(&[0xe003, 0x950a, 0xf7f1]);
        steps(&mut a, 7);
        assert_eq!((a.r(16), a.cycles, a.pc), (0, 9, 3));
    }

    #[test]
    fn port_writes_become_pin_requests() {
        // sbi DDRB,5 ; sbi PORTB,5 ; rjmp .-2
        let mut a = avr(&[0x9a25, 0x9a2d, 0xcfff]);
        let mut seen = vec![];
        for _ in 0..4 {
            if let Step::Request(t, r) = a.run(PS_PER_CYCLE * 100) {
                seen.push((t / PS_PER_CYCLE, r));
            }
        }
        assert_eq!(
            seen,
            [
                (2, Request::PinMode { pin: 13, mode: 1 }),
                (
                    4,
                    Request::DigitalWrite {
                        pin: 13,
                        high: true
                    }
                ),
            ]
        );
        assert!(matches!(a.run(PS_PER_CYCLE * 100), Step::Wait(t) if t >= PS_PER_CYCLE * 100));
    }

    #[test]
    fn timer0_overflow_interrupt_runs_on_time() {
        // Vectors: reset → jmp 0x40 (main); TIMER0_OVF (vector 16, word 0x20) → jmp 0x50.
        let mut w = vec![0u16; 0x60];
        w[0] = 0x940c;
        w[1] = 0x0040;
        w[0x20] = 0x940c;
        w[0x21] = 0x0050;
        // main: ldi r16,3 ; out TCCR0B,r16 (/64) ; ldi r16,1 ; sts TIMSK0,r16 ; sei ; rjmp .-2
        w[0x40..0x47].copy_from_slice(&[0xe003, 0xbd05, 0xe001, 0x9300, 0x006e, 0x9478, 0xcfff]);
        // isr: inc r20 ; reti
        w[0x50..0x52].copy_from_slice(&[0x9543, 0x9518]);
        let mut a = avr(&w);
        assert!(matches!(a.run(10 * sim_core::PS_PER_MS), Step::Wait(_)));
        // One overflow per 256 × 64 cycles = 1.024 ms → 9 in the first 10 ms.
        assert_eq!(a.r(20), 9);
    }

    #[test]
    fn hex_parser_checks_records() {
        let img = parse_hex(":0400000001020304F2\n:00000001FF\n").unwrap();
        assert_eq!(&img[..5], &[1, 2, 3, 4, 0xff]);
        assert!(
            parse_hex(":0400000001020304F3\n")
                .unwrap_err()
                .contains("checksum")
        );
        assert!(parse_hex(":02FFFF000102FD\n:020000040001F9\n:01FFFF0001FF\n").is_err());
    }
}
