// Programs a real board from the browser over Web Serial (Chromium): the STK500v1 subset of the
// Uno/Nano bootloaders, as crates/flasher speaks it on the desktop, and esptool-js for the ESP32.

/** The Web Serial port members used here. */
export interface SerialLink {
  open(options: { baudRate: number }): Promise<void>;
  close(): Promise<void>;
  setSignals(signals: { dataTerminalReady?: boolean; requestToSend?: boolean }): Promise<void>;
  readable: ReadableStream<Uint8Array> | null;
  writable: WritableStream<Uint8Array> | null;
}
export type Progress = (done: number, total: number) => void;

/** ATmega328P flash page size in bytes. */
export const PAGE = 128;
const [OK, INSYNC, EOP] = [0x10, 0x14, 0x20];
const [GET_SYNC, ENTER, LEAVE, LOAD_ADDRESS, PROG_PAGE, READ_PAGE] = [0x30, 0x50, 0x51, 0x55, 0x64, 0x74];
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** The bytes to program from Intel HEX text: the 32 KiB image up to its last used page. */
export function imageFromHex(text: string): Uint8Array {
  const flash = new Uint8Array(32 * 1024).fill(0xff);
  let base = 0;
  let used = 0;
  for (const [n, raw] of text.split(/\r?\n/).entries()) {
    const line = raw.trim();
    if (!line) continue;
    const fail = (m: string) => new Error(`HEX line ${n + 1}: ${m}`);
    if (!/^:([0-9a-fA-F]{2})+$/.test(line)) throw fail('not a HEX record');
    const b = line.slice(1).match(/../g)!.map((h) => parseInt(h, 16));
    if (b.length !== b[0] + 5) throw fail('length does not match the record');
    if (b.reduce((s, x) => s + x, 0) & 0xff) throw fail('bad checksum');
    const [addr, type, data] = [(b[1] << 8) | b[2], b[3], b.slice(4, -1)];
    if (type === 0) {
      if (base + addr + data.length > flash.length) throw fail('address beyond the 32 KiB flash');
      flash.set(data, base + addr);
      used = Math.max(used, base + addr + data.length);
    } else if (type === 1) break;
    else if (type === 2) base = ((data[0] << 8) | data[1]) << 4;
    else if (type === 4) base = ((data[0] << 8) | data[1]) << 16;
    else if (type !== 3 && type !== 5) throw fail('unsupported record type');
  }
  while (used > 0 && flash[used - 1] === 0xff) used--;
  return flash.slice(0, Math.ceil(used / PAGE) * PAGE);
}

/** A byte link: write all, or read exactly `n` bytes (rejects on timeout). */
export interface ByteIo {
  write(bytes: Uint8Array): Promise<void>;
  read(n: number): Promise<Uint8Array>;
}

async function command(io: ByteIo, bytes: number[], reply = 0): Promise<Uint8Array> {
  await io.write(new Uint8Array([...bytes, EOP]));
  const r = await io.read(reply + 2);
  if (r[0] !== INSYNC || r[reply + 1] !== OK) throw new Error(`bootloader out of sync (answered ${[...r].map((x) => x.toString(16))})`);
  return r.slice(1, reply + 1);
}

/** Writes `image` page by page, reads it back to verify, and starts the sketch. */
export async function programStk500(io: ByteIo, image: Uint8Array, progress: Progress = () => {}) {
  if (image.length > 32 * 1024 - 512) throw new Error(`${image.length} bytes do not fit beside the bootloader`);
  let synced: unknown = null;
  for (let i = 0; i < 10; i++) {
    try {
      await command(io, [GET_SYNC]);
      synced = true;
      break;
    } catch (e) {
      synced = e;
    }
  }
  if (synced !== true) throw new Error(`no STK500 bootloader on this port (${synced})`);
  await command(io, [ENTER]);
  const pages = Math.ceil(image.length / PAGE);
  const at = async (n: number) => {
    const word = (n * PAGE) / 2; // the bootloader counts flash in 16-bit words
    await command(io, [LOAD_ADDRESS, word & 0xff, word >> 8]);
    return image.subarray(n * PAGE, (n + 1) * PAGE);
  };
  for (let n = 0; n < pages; n++) {
    const data = await at(n);
    await command(io, [PROG_PAGE, data.length >> 8, data.length & 0xff, 0x46, ...data]);
    progress(n + 1, 2 * pages);
  }
  for (let n = 0; n < pages; n++) {
    const data = await at(n);
    const back = await command(io, [READ_PAGE, data.length >> 8, data.length & 0xff, 0x46], data.length);
    if (back.some((x, i) => x !== data[i])) throw new Error(`verify failed in the page at 0x${(n * PAGE).toString(16)}`);
    progress(pages + n + 1, 2 * pages);
  }
  await command(io, [LEAVE]);
}

/** Resets the Uno/Nano on `port` into its bootloader (DTR pulse) and programs `image`. */
export async function flashAvr(port: SerialLink, image: Uint8Array, progress: Progress, baudRate = 115200) {
  await port.open({ baudRate });
  const reader = port.readable!.getReader();
  const writer = port.writable!.getWriter();
  let buf: number[] = [];
  let closed = false;
  const pump = (async () => {
    while (!closed) {
      const { value, done } = await reader.read().catch(() => ({ value: undefined, done: true }));
      if (done) break;
      buf.push(...value!);
    }
  })();
  const io: ByteIo = {
    write: (b) => writer.write(b),
    async read(n) {
      for (const end = Date.now() + 500; buf.length < n; await sleep(2)) {
        if (Date.now() > end) throw new Error('timed out');
      }
      return new Uint8Array(buf.splice(0, n));
    },
  };
  try {
    await port.setSignals({ dataTerminalReady: false, requestToSend: false });
    await sleep(50);
    await port.setSignals({ dataTerminalReady: true, requestToSend: true });
    await sleep(100);
    buf = [];
    await programStk500(io, image, progress);
  } finally {
    closed = true;
    await reader.cancel().catch(() => {});
    await pump;
    reader.releaseLock();
    writer.releaseLock();
    await port.close();
  }
}

/** Writes an ESP32 application image (`.bin`) at 0x10000 with esptool-js, then resets the chip.
 *  shortcut: the app partition only, as `lt flash` does; the board keeps its bootloader. */
export async function flashEsp32(port: SerialLink, bin: Uint8Array, progress: Progress) {
  const { ESPLoader, Transport } = await import('esptool-js');
  const transport = new Transport(port as never);
  try {
    const loader = new ESPLoader({ transport, baudrate: 115200 });
    await loader.main();
    await loader.writeFlash({
      fileArray: [{ data: bin, address: 0x10000 }],
      flashMode: 'keep',
      flashFreq: 'keep',
      flashSize: 'keep',
      eraseAll: false,
      compress: true,
      reportProgress: (_, written, total) => progress(written, total),
    });
    await loader.after('hard_reset');
  } finally {
    await transport.disconnect();
  }
}

/** Asks the browser for a port (Chromium shows its picker). */
export function requestPort(): Promise<SerialLink> {
  return (navigator as unknown as { serial: { requestPort(): Promise<SerialLink> } }).serial.requestPort();
}
