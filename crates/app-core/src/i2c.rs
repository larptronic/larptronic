//! I2C peripherals as a bus master sees them: START (address), bytes, STOP (§4.2).
//! Clean-room state machines written from the controllers' datasheets: SSD1306 OLED driver,
//! PCF8574 port expander wired to an HD44780 character LCD, LM75A temperature sensor.

use serde::{Deserialize, Serialize};

/// What a display part shows, for the canvas and the report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Display {
    /// Monochrome panel as seen by the user: one hex string per row, MSB = leftmost pixel.
    Pixels {
        w: u32,
        h: u32,
        on: bool,
        rows: Vec<String>,
    },
    /// Character LCD: the visible text of each row.
    Text {
        rows: Vec<String>,
        on: bool,
        backlight: bool,
    },
}

/// Builtin model ids of I2C parts.
pub(crate) const MODELS: [&str; 6] = [
    "ssd1306",
    "lcd1602_i2c",
    "lm75",
    "bmp280",
    "mpu6050",
    "ds3231",
];

#[derive(Clone)]
pub(crate) enum Chip {
    Oled(Box<Oled>),
    Lcd(Box<Lcd>),
    Lm75(Lm75),
    Bmp280(Box<Bmp280>),
    Mpu6050(Box<Mpu6050>),
    Ds3231(Box<Ds3231>),
}

impl Chip {
    pub(crate) fn new(model: &str) -> Option<Self> {
        match model {
            "ssd1306" => Some(Chip::Oled(Box::default())),
            "lcd1602_i2c" => Some(Chip::Lcd(Box::default())),
            "lm75" => Some(Chip::Lm75(Lm75::default())),
            "bmp280" => Some(Chip::Bmp280(Box::new(Bmp280::new()))),
            "mpu6050" => Some(Chip::Mpu6050(Box::new(Mpu6050::new()))),
            "ds3231" => Some(Chip::Ds3231(Box::new(Ds3231::new()))),
            _ => None,
        }
    }

    /// A (repeated) START carried this chip's address.
    pub(crate) fn start(&mut self, read: bool) {
        match self {
            Chip::Oled(o) => o.next = Next::Control,
            Chip::Lcd(_) => {}
            Chip::Lm75(t) => (t.first, t.idx) = (!read, 0),
            Chip::Bmp280(b) => (b.bank.first, b.bank.fresh) = (!read, read),
            Chip::Mpu6050(m) => (m.bank.first, m.bank.fresh) = (!read, read),
            Chip::Ds3231(c) => (c.bank.first, c.bank.fresh) = (!read, read),
        }
    }

    /// A byte written to the chip; answers its ACK. `live` as for [`Chip::read`].
    pub(crate) fn write(&mut self, b: u8, live: &dyn Fn(&str) -> f64) -> bool {
        match self {
            Chip::Oled(o) => o.write(b),
            Chip::Lcd(l) => l.write(b),
            Chip::Lm75(t) => t.write(b),
            Chip::Bmp280(c) => {
                if let Some((reg, v)) = c.bank.write(b) {
                    c.set(reg, v);
                }
            }
            Chip::Mpu6050(c) => {
                if let Some((reg, v)) = c.bank.write(b) {
                    c.bank.regs[reg as usize] = v;
                }
            }
            Chip::Ds3231(c) => {
                if let Some((reg, v)) = c.bank.write(b) {
                    c.set(reg, v, live);
                }
                c.bank.ptr %= 0x13;
            }
        }
        true
    }

    /// A byte the chip sends; `live` gives the part's live params (`temp_c`, …) and the virtual
    /// time in seconds as `now_s`.
    pub(crate) fn read(&mut self, live: &dyn Fn(&str) -> f64) -> u8 {
        match self {
            Chip::Oled(_) => 0xff, // write-only over I2C: nobody drives SDA
            Chip::Lcd(l) => l.port,
            Chip::Lm75(t) => t.read(live("temp_c")),
            Chip::Bmp280(c) => {
                if std::mem::take(&mut c.bank.fresh) && (0xf7..=0xfc).contains(&c.bank.ptr) {
                    c.sample(live("temp_c"), live("pressure_hpa"));
                }
                c.bank.read()
            }
            Chip::Mpu6050(c) => {
                if std::mem::take(&mut c.bank.fresh) && (0x3b..=0x48).contains(&c.bank.ptr) {
                    c.sample(live);
                }
                c.bank.read()
            }
            Chip::Ds3231(c) => {
                if std::mem::take(&mut c.bank.fresh) {
                    c.sample(live);
                }
                let b = c.bank.read();
                c.bank.ptr %= 0x13;
                b
            }
        }
    }

    pub(crate) fn display(&self, powered: bool) -> Option<Display> {
        match self {
            Chip::Oled(o) => Some(o.display(powered)),
            Chip::Lcd(l) => Some(l.display(powered)),
            Chip::Lm75(_) | Chip::Bmp280(_) | Chip::Mpu6050(_) | Chip::Ds3231(_) => None,
        }
    }
}

/// What the SSD1306 expects next in a write: a control byte, or command/data bytes
/// (`once`: Co = 1, a single byte before the next control byte).
#[derive(Clone, Copy, Default)]
pub(crate) enum Next {
    #[default]
    Control,
    Command {
        once: bool,
    },
    Data {
        once: bool,
    },
}

/// SSD1306, 128 × 64. GDDRAM: 8 pages × 128 columns, bit 0 = top row of the page.
#[derive(Clone)]
pub(crate) struct Oled {
    ram: [u8; 1024],
    next: Next,
    /// A command and its arguments, collected across transactions.
    cmd: Vec<u8>,
    /// 0 horizontal, 1 vertical, 2 page addressing (reset value).
    mode: u8,
    col: u8,
    page: u8,
    cols: (u8, u8),
    pages: (u8, u8),
    start_line: u8,
    seg_remap: bool,
    com_dec: bool,
    invert: bool,
    all_on: bool,
    on: bool,
}

impl Default for Oled {
    fn default() -> Self {
        Self {
            ram: [0; 1024],
            next: Next::Control,
            cmd: vec![],
            mode: 2,
            col: 0,
            page: 0,
            cols: (0, 127),
            pages: (0, 7),
            start_line: 0,
            seg_remap: false,
            com_dec: false,
            invert: false,
            all_on: false,
            on: false,
        }
    }
}

impl Oled {
    fn write(&mut self, b: u8) {
        match self.next {
            Next::Control => {
                let once = b & 0x80 != 0;
                self.next = if b & 0x40 != 0 {
                    Next::Data { once }
                } else {
                    Next::Command { once }
                };
            }
            Next::Command { once } => {
                self.command(b);
                if once {
                    self.next = Next::Control;
                }
            }
            Next::Data { once } => {
                self.data(b);
                if once {
                    self.next = Next::Control;
                }
            }
        }
    }

    fn command(&mut self, b: u8) {
        self.cmd.push(b);
        let args = match self.cmd[0] {
            0x20 | 0x81 | 0x8d | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb => 1,
            0x21 | 0x22 | 0xa3 => 2,
            0x29 | 0x2a => 5,
            0x26 | 0x27 => 6,
            _ => 0,
        };
        if self.cmd.len() <= args {
            return;
        }
        let c = std::mem::take(&mut self.cmd);
        match c[0] {
            0x00..=0x0f => self.col = (self.col & 0xf0) | (c[0] & 0x0f),
            0x10..=0x1f => self.col = (self.col & 0x0f) | ((c[0] & 0x07) << 4),
            0x20 => self.mode = c[1] & 3,
            0x21 => (self.cols, self.col) = ((c[1] & 0x7f, c[2] & 0x7f), c[1] & 0x7f),
            0x22 => (self.pages, self.page) = ((c[1] & 7, c[2] & 7), c[1] & 7),
            0x40..=0x7f => self.start_line = c[0] & 0x3f,
            0xa0 | 0xa1 => self.seg_remap = c[0] & 1 != 0,
            0xa4 | 0xa5 => self.all_on = c[0] & 1 != 0,
            0xa6 | 0xa7 => self.invert = c[0] & 1 != 0,
            0xae | 0xaf => self.on = c[0] & 1 != 0,
            0xb0..=0xb7 => self.page = c[0] & 7,
            0xc0..=0xcf => self.com_dec = c[0] & 0x08 != 0,
            _ => {} // contrast, clocks, charge pump, scrolling: no effect on the image
        }
    }

    fn data(&mut self, b: u8) {
        self.ram[self.page as usize * 128 + self.col as usize] = b;
        let wrap = |v: &mut u8, (lo, hi): (u8, u8)| {
            let end = *v >= hi;
            *v = if end { lo } else { *v + 1 };
            end
        };
        match self.mode {
            0 => {
                if wrap(&mut self.col, self.cols) {
                    wrap(&mut self.page, self.pages);
                }
            }
            1 => {
                if wrap(&mut self.page, self.pages) {
                    wrap(&mut self.col, self.cols);
                }
            }
            _ => self.col = (self.col + 1) & 0x7f,
        }
    }

    /// The panel as mounted on common modules: upright with segment remap (A1) and COM
    /// scan reversed (C8), upside down with the reset defaults, as on the hardware.
    fn display(&self, powered: bool) -> Display {
        let rows = (0..64)
            .map(|y| {
                let k = if self.com_dec { y } else { 63 - y };
                let r = (k + self.start_line as usize) % 64;
                (0..16)
                    .map(|byte| {
                        let bits = (0..8).fold(0u8, |acc, bit| {
                            let x = byte * 8 + bit;
                            let col = if self.seg_remap { x } else { 127 - x };
                            let on =
                                self.all_on || self.ram[(r / 8) * 128 + col] >> (r % 8) & 1 != 0;
                            acc << 1 | (on != self.invert) as u8
                        });
                        format!("{bits:02x}")
                    })
                    .collect()
            })
            .collect();
        Display::Pixels {
            w: 128,
            h: 64,
            on: self.on && powered,
            rows,
        }
    }
}

/// HD44780 16 × 2 behind a PCF8574: P0 RS, P1 RW, P2 E, P3 backlight, P4–P7 → D4–D7.
#[derive(Clone)]
pub(crate) struct Lcd {
    port: u8,
    four_bit: bool,
    /// High nibble of a byte in 4-bit mode, waiting for the low one.
    high: Option<u8>,
    /// Line 1 at 0x00–0x27, line 2 at 0x40–0x67.
    ddram: [u8; 0x68],
    cgram: [u8; 64],
    addr: u8,
    to_cgram: bool,
    inc: bool,
    shift_on_write: bool,
    /// Display shifted left by this many columns (mod 40).
    shift: i32,
    on: bool,
}

impl Default for Lcd {
    fn default() -> Self {
        Self {
            port: 0xff, // PCF8574 outputs come up high
            four_bit: false,
            high: None,
            ddram: [b' '; 0x68],
            cgram: [0; 64],
            addr: 0,
            to_cgram: false,
            inc: true,
            shift_on_write: false,
            shift: 0,
            on: false,
        }
    }
}

const E: u8 = 0x04;

impl Lcd {
    fn write(&mut self, b: u8) {
        let falling = self.port & E != 0 && b & E == 0;
        self.port = b;
        if !falling || b & 0x02 != 0 {
            return; // RW high: a read cycle, nothing latched
        }
        let (nibble, rs) = (b >> 4, b & 1 != 0);
        if !self.four_bit {
            self.exec(rs, nibble << 4); // 8-bit interface with D0–D3 not connected
        } else if let Some(h) = self.high.take() {
            self.exec(rs, h << 4 | nibble);
        } else {
            self.high = Some(nibble);
        }
    }

    fn step(&mut self, forward: bool) {
        if self.to_cgram {
            self.addr = (if forward {
                self.addr + 1
            } else {
                self.addr.wrapping_sub(1)
            }) & 0x3f;
            return;
        }
        self.addr = match (forward, self.addr) {
            (true, 0x27) => 0x40,
            (true, 0x67) => 0x00,
            (true, a) => a + 1,
            (false, 0x00) => 0x67,
            (false, 0x40) => 0x27,
            (false, a) => a - 1,
        };
    }

    fn exec(&mut self, rs: bool, b: u8) {
        if rs {
            if self.to_cgram {
                self.cgram[self.addr as usize & 0x3f] = b;
            } else if let Some(c) = self.ddram.get_mut(self.addr as usize) {
                *c = b;
            }
            self.step(self.inc);
            if self.shift_on_write && !self.to_cgram {
                self.shift += if self.inc { 1 } else { -1 };
            }
            return;
        }
        match b.leading_zeros() {
            0 => (self.addr, self.to_cgram) = (b & 0x7f, false),
            1 => (self.addr, self.to_cgram) = (b & 0x3f, true),
            2 => {
                self.four_bit = b & 0x10 == 0;
                self.high = None;
            }
            3 if b & 0x08 != 0 => self.shift += if b & 0x04 != 0 { -1 } else { 1 },
            3 => self.step(b & 0x04 != 0),
            4 => self.on = b & 0x04 != 0,
            5 => (self.inc, self.shift_on_write) = (b & 0x02 != 0, b & 0x01 != 0),
            6 => (self.addr, self.shift, self.to_cgram) = (0, 0, false),
            7 => {
                self.ddram = [b' '; 0x68];
                (self.addr, self.shift, self.to_cgram, self.inc) = (0, 0, false, true);
            }
            _ => {} // 0x00: no instruction
        }
    }

    fn display(&self, powered: bool) -> Display {
        let glyph = |c: u8| match c {
            0x00..=0x0f => '▒', // user-defined character (CGRAM)
            0x5c => '¥',
            0x7e => '→',
            0x7f => '←',
            0xdf => '°',
            0x20..=0x7d => c as char,
            _ => '?',
        };
        let rows = [0x00, 0x40]
            .iter()
            .map(|&base| {
                (0..16)
                    .map(|c| glyph(self.ddram[base + (c + self.shift).rem_euclid(40) as usize]))
                    .collect()
            })
            .collect();
        Display::Text {
            rows,
            on: self.on && powered,
            backlight: self.port & 0x08 != 0 && powered,
        }
    }
}

/// LM75A: pointer register, then temperature (11 bits, 0.125 °C), config, Thyst, Tos.
#[derive(Clone)]
pub(crate) struct Lm75 {
    pointer: u8,
    /// The next written byte sets the pointer.
    first: bool,
    idx: usize,
    regs: [[u8; 2]; 4],
}

impl Default for Lm75 {
    fn default() -> Self {
        // Power-on: Tos 80 °C, Thyst 75 °C, config 0.
        Self {
            pointer: 0,
            first: true,
            idx: 0,
            regs: [[0; 2], [0; 2], [0x4b, 0], [0x50, 0]],
        }
    }
}

impl Lm75 {
    fn write(&mut self, b: u8) {
        if std::mem::take(&mut self.first) {
            (self.pointer, self.idx) = (b & 3, 0);
        } else if self.pointer != 0 {
            let len = if self.pointer == 1 { 1 } else { 2 };
            self.regs[self.pointer as usize][self.idx % len] = b;
            self.idx += 1;
        }
    }

    fn read(&mut self, temp_c: f64) -> u8 {
        let raw = (libm::round(temp_c.clamp(-55.0, 125.0) * 8.0) as i16) << 5;
        self.regs[0] = raw.to_be_bytes();
        let len = if self.pointer == 1 { 1 } else { 2 };
        let b = self.regs[self.pointer as usize][self.idx % len];
        self.idx += 1;
        b
    }
}

/// A byte-addressed register file: the first byte written after START sets the pointer,
/// later bytes write and reads return from it; the pointer auto-increments.
#[derive(Clone)]
pub(crate) struct Bank {
    regs: [u8; 256],
    ptr: u8,
    first: bool,
    /// A read transaction started: data registers are sampled at its first byte.
    fresh: bool,
}

impl Bank {
    fn new() -> Self {
        Self {
            regs: [0; 256],
            ptr: 0,
            first: true,
            fresh: false,
        }
    }

    /// The register write a byte makes, if it is not the pointer.
    fn write(&mut self, b: u8) -> Option<(u8, u8)> {
        if std::mem::take(&mut self.first) {
            self.ptr = b;
            return None;
        }
        let reg = self.ptr;
        self.ptr = self.ptr.wrapping_add(1);
        Some((reg, b))
    }

    fn read(&mut self) -> u8 {
        let b = self.regs[self.ptr as usize];
        self.ptr = self.ptr.wrapping_add(1);
        b
    }
}

/// Trimming values of the modelled BMP280 (the datasheet's example device).
const BMP_T: (u16, i16, i16) = (27504, 26435, -1000);
const BMP_P: (u16, [i16; 8]) = (36477, [-10685, 3024, 2855, 140, -7, 15500, -14600, 6000]);

/// Bosch BMP280 integer compensation (datasheet §8.2): raw temperature → (0.01 °C, t_fine).
pub(crate) fn bmp280_temp(adc_t: i32) -> (i32, i32) {
    let (t1, t2, t3) = (BMP_T.0 as i32, BMP_T.1 as i32, BMP_T.2 as i32);
    let v1 = (((adc_t >> 3) - (t1 << 1)) * t2) >> 11;
    let v2 = (((((adc_t >> 4) - t1) * ((adc_t >> 4) - t1)) >> 12) * t3) >> 14;
    let fine = v1 + v2;
    ((fine * 5 + 128) >> 8, fine)
}

/// Raw pressure → Pa in Q24.8 (datasheet's 64-bit version).
pub(crate) fn bmp280_press(adc_p: i32, fine: i32) -> u32 {
    let p1 = BMP_P.0 as i64;
    let [p2, p3, p4, p5, p6, p7, p8, p9] = BMP_P.1.map(i64::from);
    let mut v1 = fine as i64 - 128000;
    let mut v2 = v1 * v1 * p6;
    v2 += (v1 * p5) << 17;
    v2 += p4 << 35;
    v1 = ((v1 * v1 * p3) >> 8) + ((v1 * p2) << 12);
    v1 = (((1i64 << 47) + v1) * p1) >> 33;
    if v1 == 0 {
        return 0;
    }
    let mut p = 1048576 - adc_p as i64;
    p = (((p << 31) - v2) * 3125) / v1;
    let v1 = (p9 * (p >> 13) * (p >> 13)) >> 25;
    let v2 = (p8 * p) >> 19;
    (((p + v1 + v2) >> 8) + (p7 << 4)) as u32
}

/// BMP280: id 0x58, calibration at 0x88, ctrl_meas 0xF4, data 0xF7–0xFC (20-bit raw values
/// found by inverting the compensation, so firmware recovers the live temperature/pressure).
#[derive(Clone)]
pub(crate) struct Bmp280 {
    bank: Bank,
}

impl Bmp280 {
    fn new() -> Self {
        let mut bank = Bank::new();
        bank.regs[0xd0] = 0x58;
        let mut cal = vec![];
        cal.extend(BMP_T.0.to_le_bytes());
        cal.extend(BMP_T.1.to_le_bytes());
        cal.extend(BMP_T.2.to_le_bytes());
        cal.extend(BMP_P.0.to_le_bytes());
        for v in BMP_P.1 {
            cal.extend(v.to_le_bytes());
        }
        bank.regs[0x88..0x88 + cal.len()].copy_from_slice(&cal);
        let mut c = Self { bank };
        c.set(0xe0, 0xb6);
        c
    }

    fn set(&mut self, reg: u8, v: u8) {
        match reg {
            0xe0 if v == 0xb6 => {
                // Soft reset: sleep mode, data registers at their reset value 0x80000.
                for r in [0xf4, 0xf5] {
                    self.bank.regs[r] = 0;
                }
                self.bank.regs[0xf7..0xfd].copy_from_slice(&[0x80, 0, 0, 0x80, 0, 0]);
            }
            0xf4 | 0xf5 => self.bank.regs[reg as usize] = v,
            _ => {}
        }
    }

    /// A read of the data registers: a measurement exists once a mode other than sleep
    /// was set; a skipped channel (osrs = 0) keeps 0x80000.
    fn sample(&mut self, temp_c: f64, hpa: f64) {
        let ctrl = self.bank.regs[0xf4];
        if ctrl & 3 == 0 {
            return;
        }
        let (adc_t, fine) = bmp280_raw_temp(temp_c);
        let adc_p = bmp280_raw_press(hpa * 100.0, fine);
        let put = |regs: &mut [u8], at: usize, raw: i32, on: bool| {
            let raw = if on { raw as u32 } else { 0x80000 };
            regs[at..at + 3].copy_from_slice(&[
                (raw >> 12) as u8,
                (raw >> 4) as u8,
                (raw << 4) as u8,
            ]);
        };
        put(&mut self.bank.regs, 0xf7, adc_p, ctrl & 0x1c != 0);
        put(&mut self.bank.regs, 0xfa, adc_t, ctrl & 0xe0 != 0);
        if ctrl & 3 != 3 {
            self.bank.regs[0xf4] &= !3; // forced mode: one measurement, then sleep
        }
    }
}

/// Smallest raw value in 0..2^20 for which `f` is true (`f` monotonic, false then true).
fn first_raw(f: impl Fn(i32) -> bool) -> i32 {
    let (mut lo, mut hi) = (0, 1 << 20);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if f(mid) { hi = mid } else { lo = mid + 1 }
    }
    lo.min((1 << 20) - 1)
}

fn bmp280_raw_temp(temp_c: f64) -> (i32, i32) {
    let want = libm::round(temp_c.clamp(-40.0, 85.0) * 100.0) as i32;
    let adc = first_raw(|a| bmp280_temp(a).0 >= want);
    (adc, bmp280_temp(adc).1)
}

/// Pressure falls as the raw value rises.
fn bmp280_raw_press(pa: f64, fine: i32) -> i32 {
    let want = libm::round(pa.clamp(30000.0, 110000.0) * 256.0) as u32;
    first_raw(|a| bmp280_press(a, fine) <= want)
}

/// MPU-6050 at its reset state: asleep (PWR_MGMT_1 0x40), WHO_AM_I 0x68; accel/temp/gyro at
/// 0x3B–0x48 scaled by ACCEL_CONFIG / GYRO_CONFIG full-scale ranges.
#[derive(Clone)]
pub(crate) struct Mpu6050 {
    bank: Bank,
}

impl Mpu6050 {
    fn new() -> Self {
        let mut bank = Bank::new();
        bank.regs[0x6b] = 0x40;
        bank.regs[0x75] = 0x68;
        Self { bank }
    }

    fn sample(&mut self, live: &dyn Fn(&str) -> f64) {
        let r = &mut self.bank.regs;
        if r[0x6b] & 0x40 != 0 {
            return; // asleep: data registers keep their last value
        }
        let a_lsb = 16384.0 / f64::from(1u8 << ((r[0x1c] >> 3) & 3));
        let g_lsb = 131.0 / f64::from(1u8 << ((r[0x1b] >> 3) & 3));
        let word = |v: f64| (libm::round(v).clamp(-32768.0, 32767.0) as i16).to_be_bytes();
        let vals = [
            live("ax") * a_lsb,
            live("ay") * a_lsb,
            live("az") * a_lsb,
            (live("temp_c") - 36.53) * 340.0,
            live("gx") * g_lsb,
            live("gy") * g_lsb,
            live("gz") * g_lsb,
        ];
        for (k, v) in vals.into_iter().enumerate() {
            r[0x3b + 2 * k..0x3d + 2 * k].copy_from_slice(&word(v));
        }
    }
}

/// Maxim DS3231 RTC: BCD time at 0x00–0x06 (24-hour), alarms and control kept as plain
/// registers, temperature at 0x11–0x12 (¼ °C). The clock is `start_unix` (live param, UTC)
/// plus virtual time; writing a time register restarts it from the new value. The pointer
/// wraps after 0x12.
/// shortcut: 12-hour mode, alarms, square wave and the day-of-week register are not modelled
/// (the day is computed from the date); add them when a sketch uses one.
#[derive(Clone)]
pub(crate) struct Ds3231 {
    bank: Bank,
    /// Clock seconds minus virtual seconds, once the time was written.
    offset_s: Option<f64>,
}

fn bcd(v: i64) -> u8 {
    (((v / 10) << 4) | (v % 10)) as u8
}

fn unbcd(b: u8) -> i64 {
    i64::from(b >> 4) * 10 + i64::from(b & 15)
}

/// Days since 1970-01-01 → (year, month, day) in the proleptic Gregorian calendar.
pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

impl Ds3231 {
    fn new() -> Self {
        let mut bank = Bank::new();
        bank.regs[0x0e] = 0x1c;
        bank.regs[0x0f] = 0x88; // OSF: the oscillator was stopped (never set)
        Self {
            bank,
            offset_s: None,
        }
    }

    fn clock(&self, live: &dyn Fn(&str) -> f64) -> i64 {
        let offset = self.offset_s.unwrap_or_else(|| live("start_unix"));
        libm::floor(offset + live("now_s")) as i64
    }

    fn sample(&mut self, live: &dyn Fn(&str) -> f64) {
        let t = self.clock(live);
        let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
        let (y, m, d) = civil_from_days(days);
        let r = &mut self.bank.regs;
        r[0] = bcd(secs % 60);
        r[1] = bcd(secs / 60 % 60);
        r[2] = bcd(secs / 3600);
        r[3] = (days + 4).rem_euclid(7) as u8 + 1; // 1 = Sunday
        r[4] = bcd(d);
        r[5] = bcd(m) | if y >= 2100 { 0x80 } else { 0 };
        r[6] = bcd(y.rem_euclid(100));
        let q = libm::round(live("temp_c").clamp(-128.0, 127.75) * 4.0) as i16;
        r[0x11] = (q >> 2) as u8;
        r[0x12] = ((q & 3) << 6) as u8;
    }

    fn set(&mut self, reg: u8, v: u8, live: &dyn Fn(&str) -> f64) {
        if reg > 6 {
            if reg != 0x11 && reg != 0x12 {
                self.bank.regs[reg as usize] = if reg == 0x0f {
                    v & 0x7f | self.bank.regs[0x0f] & 0x80 & v
                } else {
                    v
                };
            }
            return;
        }
        self.sample(live);
        self.bank.regs[reg as usize] = v;
        let r = &self.bank.regs;
        let century = if r[5] & 0x80 != 0 { 2100 } else { 2000 };
        let days = days_from_civil(
            century + unbcd(r[6]),
            unbcd(r[5] & 0x1f),
            unbcd(r[4] & 0x3f),
        );
        let secs = unbcd(r[2] & 0x3f) * 3600 + unbcd(r[1] & 0x7f) * 60 + unbcd(r[0] & 0x7f);
        self.offset_s = Some((days * 86_400 + secs) as f64 - live("now_s"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(chip: &mut Chip, bytes: &[u8]) {
        chip.start(false);
        for &b in bytes {
            assert!(chip.write(b, &|_| 0.0));
        }
    }

    #[test]
    fn oled_horizontal_mode_fills_the_window_and_mounting_is_upright() {
        let mut c = Chip::new("ssd1306").unwrap();
        // Init as common libraries do: remap, COM reversed, horizontal mode, display on.
        send(
            &mut c,
            &[0x00, 0xa1, 0xc8, 0x20, 0x00, 0x21, 0, 127, 0x22, 0, 7, 0xaf],
        );
        send(&mut c, &[0x40, 0x01, 0x80]); // two columns: top pixel, then bottom of page 0
        let Some(Display::Pixels { on, rows, .. }) = c.display(true) else {
            panic!()
        };
        assert!(on);
        assert_eq!(&rows[0][..4], "8000", "top-left pixel");
        assert_eq!(&rows[7][..4], "4000", "column 1, row 7");
        // Without remap and COM reversal the same RAM shows rotated by 180°.
        send(&mut c, &[0x80, 0xa0, 0x80, 0xc0]);
        let Some(Display::Pixels { rows, .. }) = c.display(true) else {
            panic!()
        };
        assert_eq!(&rows[63][28..], "0001");
        // Commands split over transactions (Co = 1 per byte) still pair with their argument.
        send(&mut c, &[0x80, 0x81]);
        send(&mut c, &[0x80, 0x7f]);
        send(&mut c, &[0x80, 0xa7]);
        let Some(Display::Pixels { rows, .. }) = c.display(true) else {
            panic!()
        };
        assert_eq!(&rows[0][..2], "ff", "inverted");
    }

    /// The bytes a PCF8574 backpack driver writes for one HD44780 byte in 4-bit mode.
    fn lcd_byte(b: u8, rs: bool) -> Vec<u8> {
        [b & 0xf0, b << 4]
            .iter()
            .flat_map(|&n| {
                let p = n | 0x08 | rs as u8;
                [p | E, p]
            })
            .collect()
    }

    #[test]
    fn lcd_4bit_init_text_and_lines() {
        let mut c = Chip::new("lcd1602_i2c").unwrap();
        let mut bytes = vec![0x08];
        for n in [0x30, 0x30, 0x30, 0x20] {
            bytes.extend([n | 0x08 | E, n | 0x08]); // 8-bit mode nibbles, then 4-bit
        }
        for cmd in [0x28, 0x0c, 0x01, 0x06] {
            bytes.extend(lcd_byte(cmd, false));
        }
        for &ch in b"Hi" {
            bytes.extend(lcd_byte(ch, true));
        }
        bytes.extend(lcd_byte(0xc0 | 0x02, false)); // line 2, column 2
        for ch in [b'2', b'5', 0xdf, b'C'] {
            bytes.extend(lcd_byte(ch, true));
        }
        send(&mut c, &bytes);
        let Some(Display::Text {
            rows,
            on,
            backlight,
        }) = c.display(true)
        else {
            panic!()
        };
        assert!(on && backlight);
        assert_eq!(rows, ["Hi              ", "  25°C          "]);
        let Some(Display::Text { on, backlight, .. }) = c.display(false) else {
            panic!()
        };
        assert!(!on && !backlight, "unpowered");
    }

    #[test]
    fn lm75_reads_temperature_and_registers() {
        let mut c = Chip::new("lm75").unwrap();
        send(&mut c, &[0x00]);
        c.start(true);
        let t = |v: f64| move |_: &str| v;
        assert_eq!([c.read(&t(25.125)), c.read(&t(25.125))], [0x19, 0x20]);
        c.start(true);
        assert_eq!([c.read(&t(-0.5)), c.read(&t(-0.5))], [0xff, 0x80]);
        send(&mut c, &[0x03]);
        c.start(true);
        assert_eq!(c.read(&t(0.0)), 0x50, "Tos 80 °C");
        send(&mut c, &[0x01, 0x02]);
        send(&mut c, &[0x01]);
        c.start(true);
        assert_eq!(c.read(&t(0.0)), 0x02, "config written then read back");
    }

    fn read_regs(c: &mut Chip, reg: u8, n: usize, live: &dyn Fn(&str) -> f64) -> Vec<u8> {
        send(c, &[reg]);
        c.start(true);
        (0..n).map(|_| c.read(live)).collect()
    }

    #[test]
    fn bmp280_raw_values_compensate_back_to_the_live_reading() {
        let mut c = Chip::new("bmp280").unwrap();
        let live = |k: &str| if k == "temp_c" { 21.37 } else { 1002.5 };
        assert_eq!(read_regs(&mut c, 0xd0, 1, &live), [0x58]);
        let cal = read_regs(&mut c, 0x88, 2, &live);
        assert_eq!(u16::from_le_bytes([cal[0], cal[1]]), 27504);
        assert_eq!(
            read_regs(&mut c, 0xfa, 3, &live),
            [0x80, 0, 0],
            "asleep: reset value"
        );
        send(&mut c, &[0xf4, 0x27]); // osrs ×1, normal mode
        let d = read_regs(&mut c, 0xf7, 6, &live);
        let raw =
            |b: &[u8]| (i32::from(b[0]) << 12) | (i32::from(b[1]) << 4) | (i32::from(b[2]) >> 4);
        let (t, fine) = bmp280_temp(raw(&d[3..]));
        assert_eq!(t, 2137);
        let pa = f64::from(bmp280_press(raw(&d[..3]), fine)) / 256.0;
        assert!((pa - 100250.0).abs() < 1.0, "{pa} Pa");
    }

    #[test]
    fn mpu6050_sleeps_until_woken_then_scales_by_full_range() {
        let mut c = Chip::new("mpu6050").unwrap();
        let live = |k: &str| match k {
            "az" => 1.0,
            "gx" => -10.0,
            "temp_c" => 36.53,
            _ => 0.0,
        };
        assert_eq!(read_regs(&mut c, 0x75, 1, &live), [0x68]);
        assert_eq!(read_regs(&mut c, 0x3f, 2, &live), [0, 0], "asleep");
        send(&mut c, &[0x6b, 0x00]);
        let d = read_regs(&mut c, 0x3b, 14, &live);
        assert_eq!(i16::from_be_bytes([d[4], d[5]]), 16384, "1 g at ±2 g");
        assert_eq!(i16::from_be_bytes([d[6], d[7]]), 0, "36.53 °C");
        assert_eq!(i16::from_be_bytes([d[8], d[9]]), -1310, "-10 °/s at ±250");
        send(&mut c, &[0x1c, 0x18]); // ±16 g
        let d = read_regs(&mut c, 0x3f, 2, &live);
        assert_eq!(i16::from_be_bytes([d[0], d[1]]), 2048);
    }

    #[test]
    fn ds3231_counts_from_start_and_from_a_set_time() {
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        let mut c = Chip::new("ds3231").unwrap();
        let read = |c: &mut Chip, reg: u8, n: usize, now: f64| -> Vec<u8> {
            let live = move |k: &str| match k {
                "now_s" => now,
                "start_unix" => 1_767_225_599.0, // 2025-12-31 23:59:59 UTC, a Wednesday
                "temp_c" => -3.3,
                _ => 0.0,
            };
            c.start(false);
            c.write(reg, &live);
            c.start(true);
            (0..n).map(|_| c.read(&live)).collect()
        };
        assert_eq!(
            read(&mut c, 0, 7, 0.5),
            [0x59, 0x59, 0x23, 4, 0x31, 0x12, 0x25]
        );
        assert_eq!(read(&mut c, 0, 7, 1.0), [0, 0, 0, 5, 0x01, 0x01, 0x26]);
        // -3.25 °C: MSB -4, LSB 0b11 quarters.
        assert_eq!(read(&mut c, 0x11, 2, 1.0), [0xfc, 0xc0]);
        // Wraps after 0x12; OSF set until cleared.
        assert_eq!(read(&mut c, 0x0f, 5, 1.0)[0] & 0x80, 0x80);
        // Set 2030-06-15 08:30:00 at t = 10 s; 75 s later it reads 08:31:15.
        let live = |k: &str| if k == "now_s" { 10.0 } else { 0.0 };
        c.start(false);
        for b in [0x00, 0x00, 0x30, 0x08, 1, 0x15, 0x06, 0x30] {
            c.write(b, &live);
        }
        assert_eq!(
            read(&mut c, 0, 7, 85.0),
            [0x15, 0x31, 0x08, 7, 0x15, 0x06, 0x30]
        );
    }
}
