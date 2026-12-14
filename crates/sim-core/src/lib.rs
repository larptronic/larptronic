//! Virtual time and deterministic trace hashing shared by every simulation crate.
//! No clocks, no threads, no hash-map iteration: identical results on native and wasm32.

/// Virtual time in picoseconds (exact for common MCU clocks; wraps after ~213 days).
pub type SimTime = u64;
pub const PS_PER_US: SimTime = 1_000_000;
pub const PS_PER_MS: SimTime = 1_000_000_000;
pub const PS_PER_S: SimTime = 1_000_000_000_000;

/// Records simulation-observable events and folds them into a 64-bit FNV-1a hash,
/// so two runs (or two targets) can be compared cheaply.
#[derive(Debug, Clone)]
pub struct Trace {
    hash: u64,
    pub events: u64,
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            hash: 0xcbf2_9ce4_8422_2325,
            events: 0,
        }
    }
}

impl Trace {
    pub fn record(&mut self, t: SimTime, tag: u8, payload: &[u8]) {
        self.events += 1;
        self.feed(&t.to_le_bytes());
        self.feed(&[tag]);
        self.feed(payload);
    }

    fn feed(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.hash ^= *b as u64;
            self.hash = self.hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub fn hash(&self) -> u64 {
        self.hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_depends_on_time_and_payload() {
        let mut a = Trace::default();
        let mut b = Trace::default();
        a.record(1, 0, &[1]);
        b.record(1, 0, &[1]);
        assert_eq!(a.hash(), b.hash());
        b.record(2, 0, &[1]);
        a.record(3, 0, &[1]);
        assert_ne!(a.hash(), b.hash());
    }
}
