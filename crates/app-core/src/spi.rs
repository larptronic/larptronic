//! SPI peripherals at byte level (§4.2). Clean-room, from the datasheets: MAX7219 16-bit
//! words (address in D11–D8, data in D7–D0) shifted in while LOAD/CS is low and latched on
//! its rising edge; MCP3008 start bit, SGL/DIFF + D2–D0, null bit, then B9–B0 on DOUT.

use crate::i2c::Display;

/// Builtin model ids of SPI parts (pins VCC, GND, DIN, CS, CLK; DOUT if they answer).
pub(crate) const MODELS: [&str; 2] = ["max7219", "mcp3008"];

/// An SPI device on the bus, by model.
#[derive(Clone)]
pub(crate) enum SpiChip {
    Max7219(Max7219),
    Mcp3008(Mcp3008),
}

impl SpiChip {
    pub(crate) fn new(model: &str) -> Self {
        match model {
            "mcp3008" => Self::Mcp3008(Mcp3008::default()),
            _ => Self::Max7219(Max7219::default()),
        }
    }

    /// CS fell.
    pub(crate) fn select(&mut self) {
        if let Self::Mcp3008(c) = self {
            *c = Mcp3008::default();
        }
    }

    /// CS rose.
    pub(crate) fn latch(&mut self) {
        if let Self::Max7219(m) = self {
            m.latch();
        }
    }

    /// Shifts `b` in; returns what the device drives on DOUT meanwhile (1 bits when it
    /// drives nothing). `volts` gives a pin's voltage to GND.
    pub(crate) fn transfer(&mut self, b: u8, volts: impl Fn(&str) -> f64) -> u8 {
        match self {
            Self::Max7219(m) => {
                m.byte(b);
                0xff
            }
            Self::Mcp3008(c) => c.transfer(b, volts),
        }
    }

    pub(crate) fn display(&self, powered: bool) -> Option<Display> {
        match self {
            Self::Max7219(m) => Some(m.display(powered)),
            Self::Mcp3008(_) => None,
        }
    }
}

/// MCP3008 10-bit ADC: the first 1 on DIN after CS falls is the start bit (s); SGL/DIFF and
/// D2–D0 follow; the input is sampled after D0, DOUT gives a null bit at s+6 and B9–B0 at
/// s+7..=s+16, MSB first.
/// shortcut: DOUT drives nothing after B0 (the chip repeats the result LSB first), the
/// sample is instantaneous and the analog inputs load nothing; model them if a sketch
/// relies on that.
#[derive(Clone, Default)]
pub(crate) struct Mcp3008 {
    /// Clocks since CS fell.
    n: u32,
    start: Option<u32>,
    config: u8,
    code: u16,
}

impl Mcp3008 {
    fn transfer(&mut self, b: u8, volts: impl Fn(&str) -> f64) -> u8 {
        let mut out = 0u8;
        for i in (0..8).rev() {
            let bit = b >> i & 1;
            let dout = match self.start.map(|s| self.n.wrapping_sub(s)) {
                Some(6) => 0,
                Some(k @ 7..=16) => (self.code >> (16 - k) & 1) as u8,
                _ => 1,
            };
            out |= dout << i;
            match self.start.map(|s| self.n - s) {
                None if bit == 1 => self.start = Some(self.n),
                Some(k @ 1..=4) => {
                    self.config = self.config << 1 | bit;
                    if k == 4 {
                        self.code = self.sample(&volts);
                    }
                }
                _ => {}
            }
            self.n += 1;
        }
        out
    }

    /// Single-ended: CHn to GND; differential: pair 2k/2k+1, D0 picks which is IN+.
    fn sample(&self, volts: &impl Fn(&str) -> f64) -> u16 {
        let ch = self.config & 7;
        let single = self.config & 8 != 0;
        let mut v = volts(&format!("CH{ch}"));
        if !single {
            v -= volts(&format!("CH{}", ch ^ 1));
        }
        let code = (1024.0 * v / volts("VREF")).round();
        code.clamp(0.0, 1023.0) as u16
    }
}

/// MAX7219 driving an 8×8 LED matrix: digit register n (1–8) is row n − 1, bit 7 the
/// leftmost column.
/// shortcut: one module (no DOUT daisy chain), no code-B decoding (matrix wiring), no
/// brightness in the report; add them with a 7-segment or 4-in-1 module.
#[derive(Clone, Default)]
pub(crate) struct Max7219 {
    /// Bits shifted in since CS went low (the last 16 count).
    shift: u16,
    rows: [u8; 8],
    scan_limit: u8,
    /// Out of shutdown (the power-up state is shutdown).
    on: bool,
    test: bool,
}

impl Max7219 {
    pub(crate) fn byte(&mut self, b: u8) {
        self.shift = self.shift << 8 | b as u16;
    }

    /// CS rose: the last 16 bits take effect.
    pub(crate) fn latch(&mut self) {
        let (addr, data) = ((self.shift >> 8) as u8 & 0x0f, self.shift as u8);
        match addr {
            1..=8 => self.rows[addr as usize - 1] = data,
            0x0b => self.scan_limit = data & 7,
            0x0c => self.on = data & 1 != 0,
            0x0f => self.test = data & 1 != 0,
            _ => {} // no-op, decode mode, intensity
        }
    }

    pub(crate) fn display(&self, powered: bool) -> Display {
        let rows = (0..8)
            .map(|r| {
                let v = if self.test {
                    0xff
                } else if self.on && r <= self.scan_limit as usize {
                    self.rows[r]
                } else {
                    0
                };
                format!("{v:02x}")
            })
            .collect();
        Display::Pixels {
            w: 8,
            h: 8,
            on: powered && (self.on || self.test),
            rows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp3008_answers_the_usual_three_byte_read() {
        let mut c = SpiChip::new("mcp3008");
        let volts = |pin: &str| match pin {
            "VREF" => 5.0,
            "CH2" => 2.5,
            "CH3" => 1.0,
            _ => 0.0,
        };
        let read = |c: &mut SpiChip, cmd: u8| {
            c.select();
            assert_eq!(c.transfer(0x01, volts), 0xff);
            let hi = c.transfer(cmd, volts);
            let lo = c.transfer(0, volts);
            assert_eq!(hi & 0xf8, 0xf8, "high-Z before the null bit");
            (u16::from(hi & 3) << 8) | u16::from(lo)
        };
        assert_eq!(read(&mut c, 0x80 | 2 << 4), 512, "CH2 single-ended");
        assert_eq!(read(&mut c, 2 << 4), 307, "differential CH2+ CH3−: 1.5 V");
        assert_eq!(
            read(&mut c, 3 << 4),
            0,
            "CH3+ CH2− is negative: clamps to 0"
        );
    }

    #[test]
    fn words_latch_on_cs_and_shutdown_blanks() {
        let mut m = Max7219::default();
        let word = |m: &mut Max7219, a: u8, d: u8| {
            m.byte(a);
            m.byte(d);
            m.latch();
        };
        word(&mut m, 0x0b, 7);
        word(&mut m, 3, 0x81);
        let Display::Pixels { on, rows, .. } = m.display(true) else {
            panic!()
        };
        assert!(!on, "still in shutdown");
        assert_eq!(rows[2], "00");
        word(&mut m, 0x0c, 1);
        let Display::Pixels { on, rows, .. } = m.display(true) else {
            panic!()
        };
        assert!(on);
        assert_eq!(rows[2], "81");
        // Only the last 16 bits before CS rises count; scan limit hides rows.
        m.byte(0xaa);
        word(&mut m, 0x0b, 1);
        let Display::Pixels { rows, .. } = m.display(true) else {
            panic!()
        };
        assert_eq!(rows[2], "00");
    }
}
