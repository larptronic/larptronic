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
pub(crate) const MODELS: [&str; 3] = ["ssd1306", "lcd1602_i2c", "lm75"];

#[derive(Clone)]
pub(crate) enum Chip {
    Oled(Box<Oled>),
    Lcd(Box<Lcd>),
    Lm75(Lm75),
}

impl Chip {
    pub(crate) fn new(model: &str) -> Option<Self> {
        match model {
            "ssd1306" => Some(Chip::Oled(Box::default())),
            "lcd1602_i2c" => Some(Chip::Lcd(Box::default())),
            "lm75" => Some(Chip::Lm75(Lm75::default())),
            _ => None,
        }
    }

    /// A (repeated) START carried this chip's address.
    pub(crate) fn start(&mut self, read: bool) {
        match self {
            Chip::Oled(o) => o.next = Next::Control,
            Chip::Lcd(_) => {}
            Chip::Lm75(t) => (t.first, t.idx) = (!read, 0),
        }
    }

    /// A byte written to the chip; answers its ACK.
    pub(crate) fn write(&mut self, b: u8) -> bool {
        match self {
            Chip::Oled(o) => o.write(b),
            Chip::Lcd(l) => l.write(b),
            Chip::Lm75(t) => t.write(b),
        }
        true
    }

    /// A byte the chip sends; `temp_c` is the sensor's live temperature.
    pub(crate) fn read(&mut self, temp_c: f64) -> u8 {
        match self {
            Chip::Oled(_) => 0xff, // write-only over I2C: nobody drives SDA
            Chip::Lcd(l) => l.port,
            Chip::Lm75(t) => t.read(temp_c),
        }
    }

    pub(crate) fn display(&self, powered: bool) -> Option<Display> {
        match self {
            Chip::Oled(o) => Some(o.display(powered)),
            Chip::Lcd(l) => Some(l.display(powered)),
            Chip::Lm75(_) => None,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn send(chip: &mut Chip, bytes: &[u8]) {
        chip.start(false);
        for &b in bytes {
            assert!(chip.write(b));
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
        assert_eq!([c.read(25.125), c.read(25.125)], [0x19, 0x20]);
        c.start(true);
        assert_eq!([c.read(-0.5), c.read(-0.5)], [0xff, 0x80]);
        send(&mut c, &[0x03]);
        c.start(true);
        assert_eq!(c.read(0.0), 0x50, "Tos 80 °C");
        send(&mut c, &[0x01, 0x02]);
        send(&mut c, &[0x01]);
        c.start(true);
        assert_eq!(c.read(0.0), 0x02, "config written then read back");
    }
}
