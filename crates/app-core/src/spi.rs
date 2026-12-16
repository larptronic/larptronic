//! SPI peripherals at byte level (§4.2). Clean-room, from the MAX7219 datasheet: 16-bit
//! words (address in D11–D8, data in D7–D0) shifted in while LOAD/CS is low and latched on
//! its rising edge.

use crate::i2c::Display;

/// Builtin model ids of SPI parts (pins VCC, GND, DIN, CS, CLK).
pub(crate) const MODELS: [&str; 1] = ["max7219"];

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
