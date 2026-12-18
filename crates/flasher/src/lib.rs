//! Programming real boards from the desktop and the CLI.
//!
//! AVR boards (Uno, Nano): the STK500v1 subset Arduino's bootloaders speak (Optiboot at
//! 115200 baud, the old Nano bootloader at 57600), written from the protocol's public
//! command list. The board resets into its bootloader when DTR drops, as with the IDE.
//! ESP32: an installed `espflash` writes the application image (see `lt flash`).

use std::io::{Read, Write};
use std::time::Duration;

/// ATmega328P flash page size in bytes.
pub const PAGE: usize = 128;

const STK_OK: u8 = 0x10;
const STK_INSYNC: u8 = 0x14;
const CRC_EOP: u8 = 0x20;
const GET_SYNC: u8 = 0x30;
const ENTER_PROGMODE: u8 = 0x50;
const LEAVE_PROGMODE: u8 = 0x51;
const LOAD_ADDRESS: u8 = 0x55;
const PROG_PAGE: u8 = 0x64;
const READ_PAGE: u8 = 0x74;

/// The bytes to program from an Intel HEX file: the 32 KiB image up to its last used page.
pub fn image_from_hex(text: &str) -> Result<Vec<u8>, String> {
    let mut flash = mcu_accurate::parse_hex(text)?;
    let used = flash.iter().rposition(|&b| b != 0xff).map_or(0, |i| i + 1);
    flash.truncate(used.div_ceil(PAGE) * PAGE);
    Ok(flash)
}

fn command(port: &mut (impl Read + Write), bytes: &[u8], reply: usize) -> Result<Vec<u8>, String> {
    port.write_all(bytes)
        .and_then(|()| port.write_all(&[CRC_EOP]))
        .and_then(|()| port.flush())
        .map_err(|e| format!("write: {e}"))?;
    let mut buf = vec![0; reply + 2];
    port.read_exact(&mut buf)
        .map_err(|e| format!("no answer from the bootloader: {e}"))?;
    if buf[0] != STK_INSYNC || buf[reply + 1] != STK_OK {
        return Err(format!("bootloader out of sync (answered {buf:02x?})"));
    }
    Ok(buf[1..=reply].to_vec())
}

fn load_address(port: &mut (impl Read + Write), byte_addr: usize) -> Result<(), String> {
    let word = (byte_addr / 2) as u16; // the bootloader counts flash in 16-bit words
    command(port, &[LOAD_ADDRESS, word as u8, (word >> 8) as u8], 0).map(drop)
}

/// Writes `image` page by page, reads it back to verify, and starts the sketch.
/// `progress(done, total)` follows the pages written then verified.
pub fn program_stk500(
    port: &mut (impl Read + Write),
    image: &[u8],
    mut progress: impl FnMut(usize, usize),
) -> Result<(), String> {
    if image.len() > 32 * 1024 - 512 {
        return Err(format!(
            "{} bytes do not fit beside the bootloader",
            image.len()
        ));
    }
    // The bootloader may still be starting, or see line noise first: retry the handshake.
    let mut synced = Err(String::new());
    for _ in 0..10 {
        synced = command(port, &[GET_SYNC], 0);
        if synced.is_ok() {
            break;
        }
    }
    synced.map_err(|e| format!("no STK500 bootloader on this port ({e})"))?;
    command(port, &[ENTER_PROGMODE], 0)?;
    let pages: Vec<_> = image.chunks(PAGE).enumerate().collect();
    let total = 2 * pages.len();
    for &(n, data) in &pages {
        load_address(port, n * PAGE)?;
        let len = (data.len() as u16).to_be_bytes();
        command(
            port,
            &[&[PROG_PAGE, len[0], len[1], b'F'][..], data].concat(),
            0,
        )?;
        progress(n + 1, total);
    }
    for &(n, data) in &pages {
        load_address(port, n * PAGE)?;
        let len = (data.len() as u16).to_be_bytes();
        let back = command(port, &[READ_PAGE, len[0], len[1], b'F'], data.len())?;
        if back != data {
            return Err(format!("verify failed in the page at {:#06x}", n * PAGE));
        }
        progress(pages.len() + n + 1, total);
    }
    command(port, &[LEAVE_PROGMODE], 0).map(drop)
}

/// Serial ports the system lists (USB boards appear as ttyUSB/ttyACM, COM, cu.usbserial…).
pub fn ports() -> Vec<String> {
    serialport::available_ports()
        .map(|ps| ps.into_iter().map(|p| p.port_name).collect())
        .unwrap_or_default()
}

/// Resets the AVR board on `port` into its bootloader and programs `image`.
pub fn flash_avr(
    port: &str,
    baud: u32,
    image: &[u8],
    progress: impl FnMut(usize, usize),
) -> Result<(), String> {
    let mut p = serialport::new(port, baud)
        .timeout(Duration::from_millis(500))
        .open()
        .map_err(|e| format!("{port}: {e}"))?;
    // DTR low then high pulses RESET through the board's 100 nF capacitor.
    p.write_data_terminal_ready(false)
        .and_then(|()| {
            std::thread::sleep(Duration::from_millis(50));
            p.write_data_terminal_ready(true)
        })
        .map_err(|e| format!("{port}: cannot reset the board: {e}"))?;
    std::thread::sleep(Duration::from_millis(100));
    p.clear(serialport::ClearBuffer::Input)
        .map_err(|e| e.to_string())?;
    program_stk500(&mut p, image, progress)
}

/// Writes an ESP32 application image (`.bin`, as Arduino-ESP32 or ESP-IDF build it) at 0x10000
/// through an installed `espflash` (`LT_ESPFLASH` overrides the command).
/// shortcut: the app partition only; the board keeps the bootloader and partition table it
/// has (any board flashed from the Arduino IDE once). Flash a merged image when needed.
pub fn flash_esp32(port: &str, bin: &std::path::Path) -> Result<(), String> {
    let cli = std::env::var("LT_ESPFLASH").unwrap_or_else(|_| "espflash".into());
    let out = std::process::Command::new(&cli)
        .args(["write-bin", "--port", port, "0x10000"])
        .arg(bin)
        .output()
        .map_err(|e| format!("cannot start {cli} (install espflash): {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "{cli} failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::io;

    /// A bootloader that answers the commands above and keeps a flash array.
    struct FakeBoot {
        flash: Vec<u8>,
        addr: usize,
        rx: Vec<u8>,
        tx: VecDeque<u8>,
        /// Sync requests to ignore first (a board still resetting).
        deaf: usize,
    }

    impl Write for FakeBoot {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.rx.extend_from_slice(buf);
            while let Some(end) = self.frame_end() {
                let cmd: Vec<u8> = self.rx.drain(..=end).collect();
                self.serve(&cmd[..cmd.len() - 1]);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for FakeBoot {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.tx.is_empty() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let n = buf.len().min(self.tx.len());
            for b in buf.iter_mut().take(n) {
                *b = self.tx.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    impl FakeBoot {
        fn new(deaf: usize) -> Self {
            Self {
                flash: vec![0xff; 32 * 1024],
                addr: 0,
                rx: vec![],
                tx: VecDeque::new(),
                deaf,
            }
        }
        /// Where the command at the front ends (its CRC_EOP), from its length.
        fn frame_end(&self) -> Option<usize> {
            let len = match *self.rx.first()? {
                LOAD_ADDRESS => 3,
                PROG_PAGE => 4 + u16::from_be_bytes([*self.rx.get(1)?, *self.rx.get(2)?]) as usize,
                READ_PAGE => 4,
                _ => 1,
            };
            (self.rx.len() > len).then_some(len)
        }
        fn serve(&mut self, cmd: &[u8]) {
            let mut reply = vec![];
            match cmd[0] {
                GET_SYNC if self.deaf > 0 => {
                    self.deaf -= 1;
                    return;
                }
                LOAD_ADDRESS => self.addr = 2 * u16::from_le_bytes([cmd[1], cmd[2]]) as usize,
                PROG_PAGE => {
                    let data = &cmd[4..];
                    self.flash[self.addr..self.addr + data.len()].copy_from_slice(data);
                }
                READ_PAGE => {
                    let n = u16::from_be_bytes([cmd[1], cmd[2]]) as usize;
                    reply = self.flash[self.addr..self.addr + n].to_vec();
                }
                _ => {}
            }
            self.tx.push_back(STK_INSYNC);
            self.tx.extend(reply);
            self.tx.push_back(STK_OK);
        }
    }

    #[test]
    fn programs_and_verifies_a_hex_image() {
        let hex = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/uno-accurate/firmware/uno/firmware.hex"
        ))
        .unwrap();
        let image = image_from_hex(&hex).unwrap();
        assert!(image.len().is_multiple_of(PAGE) && image.len() > PAGE);
        let mut boot = FakeBoot::new(3);
        let mut last = (0, 0);
        program_stk500(&mut boot, &image, |d, t| last = (d, t)).unwrap();
        assert_eq!(&boot.flash[..image.len()], &image[..]);
        assert_eq!(last, (2 * image.len() / PAGE, 2 * image.len() / PAGE));
    }

    #[test]
    fn a_silent_port_and_a_bad_verify_are_errors() {
        let mut deaf = FakeBoot::new(usize::MAX);
        let err = program_stk500(&mut deaf, &[0; PAGE], |_, _| {}).unwrap_err();
        assert!(err.contains("no STK500 bootloader"), "{err}");
        // A stuck bit: page 0 reads back with bit 0 set.
        struct Stuck(FakeBoot);
        impl Write for Stuck {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                let n = self.0.write(b)?;
                self.0.flash[0] |= 1;
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl Read for Stuck {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                self.0.read(b)
            }
        }
        let err = program_stk500(&mut Stuck(FakeBoot::new(0)), &[0; PAGE], |_, _| {}).unwrap_err();
        assert!(err.contains("verify failed"), "{err}");
    }
}
