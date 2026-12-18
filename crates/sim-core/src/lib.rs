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

/// What a board's firmware asks of the outside world (fast mode: HAL calls; accurate mode:
/// register writes with external effects). Pins are firmware pin numbers.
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
    /// A periodic pulse train on `pin`: high for `high_ns` of every `period_ns` (servo pulses,
    /// tones, PWM at a chosen frequency). `high_ns` 0 drives low, `high_ns ≥ period_ns` high.
    PwmWrite {
        pin: u8,
        period_ns: u32,
        high_ns: u32,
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
    /// Write the board's 6-byte MAC at `ptr` (the board's memory).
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
    /// I2C master on firmware pins `sda`/`scl`: (repeated) START and the 7-bit address with
    /// the R/W bit; answers 1 when a device acknowledges.
    I2cStart {
        sda: u8,
        scl: u8,
        addr: u8,
        read: bool,
    },
    /// One byte to the addressed device; answers 1 on ACK.
    I2cWrite {
        byte: u8,
    },
    /// One byte from the addressed device (`ack`: the master wants more); answers the byte.
    I2cRead {
        ack: bool,
    },
    I2cStop,
    /// `attachInterrupt` on firmware pin `pin`: watch it for `mode` (CHANGE 1, FALLING 2,
    /// RISING 3); [`DETACH`] stops watching. The board runs the handler itself.
    AttachInterrupt {
        pin: u8,
        mode: u8,
    },
    /// One SPI byte, mode 0, MSB first, on firmware pins `sck`/`mosi`/`miso`, to the devices
    /// whose chip select is low; answers the byte read on MISO (0xff with nothing driving it).
    SpiTransfer {
        sck: u8,
        mosi: u8,
        miso: u8,
        byte: u8,
    },
    /// The MCU enters (`on`) or leaves a sleep mode: the board draws its sleep current.
    Sleep {
        on: bool,
    },
    /// ESP32 deep sleep: the chip is off for `us` µs, then boots afresh (setup() again).
    DeepSleep {
        us: u64,
    },
    /// Join (`on`) or leave the simulated Wi-Fi network.
    WifiConnect {
        on: bool,
    },
    /// Arduino `WL_*` status: 3 connected, 6 disconnected or still joining.
    WifiStatus,
    /// The board's IPv4 address (first octet in the low byte), 0 while not connected.
    WifiIp,
    /// Open (`on`) or close a UDP socket on `port`.
    UdpBind {
        port: u16,
        on: bool,
    },
    /// One datagram from local port `from` to `ip`:`port`; answers 1 if it left the board.
    UdpSend {
        ip: [u8; 4],
        port: u16,
        from: u16,
        data: Vec<u8>,
    },
    /// Payload length of the next datagram queued on `port`, or -1.
    UdpAvailable {
        port: u16,
    },
    /// Write sender IP (4 bytes), sender port (2, big-endian) and payload (at most `cap`
    /// bytes in all) at `ptr`; answer the payload length or -1.
    UdpRecv {
        port: u16,
        ptr: u32,
        cap: u32,
    },
}

/// [`Request::AttachInterrupt`] mode that detaches the pin's handler.
pub const DETACH: u8 = 0xff;

impl Request {
    /// Whether the sketch expects an `i32` answer via the board's `respond`.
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
                | Request::I2cStart { .. }
                | Request::I2cWrite { .. }
                | Request::I2cRead { .. }
                | Request::SpiTransfer { .. }
                | Request::WifiStatus
                | Request::WifiIp
                | Request::UdpSend { .. }
                | Request::UdpAvailable { .. }
                | Request::UdpRecv { .. }
        )
    }
}

#[derive(Debug, Clone)]
pub enum Step {
    /// The sketch needs the outside world at this virtual time.
    Request(SimTime, Request),
    /// Nothing to service: run the board again once global time reaches this.
    Wait(SimTime),
    Halted(String),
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
