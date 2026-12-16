// Project persistence (§8.1, ADR-012): a project is a tree of files, kept in a real folder on
// desktop, in OPFS on the web, and exported/imported as a `.ltp` zip anywhere.
import type { Project } from './backend/types';
import { sketchFile } from './library';

/** Relative path ("project.json", "firmware/uno/sketch.ino", ".build/uno.wasm" or ".hex") → bytes. */
export type Files = Record<string, Uint8Array>;

/** Accurate-mode firmware is Intel HEX text (`firmware/<board>/firmware.hex`); fast mode is wasm. */
export const isHex = (fw?: Uint8Array) => fw?.[0] === 0x3a; // ':'

const enc = new TextEncoder();
const dec = new TextDecoder();


/** The project tree for one project; `.build/` holds compiled firmware as a cache. */
export function toFiles(project: Project, sketches: Record<string, string>, firmware: Record<string, Uint8Array>): Files {
  // shortcut: plain JSON.stringify, not the canonical sorted writer of §8.1; switch when project-format lands.
  const files: Files = { 'project.json': enc.encode(JSON.stringify(project, null, 2) + '\n') };
  for (const [board, src] of Object.entries(sketches)) {
    const part = project.parts.find((p) => p.id === board) ?? { kind: '' };
    files[`firmware/${board}/${sketchFile(part)}`] = enc.encode(src);
  }
  // HEX built from a sketch is a cache like wasm; HEX without a sketch is the firmware itself.
  for (const [board, fw] of Object.entries(firmware)) {
    files[!isHex(fw) ? `.build/${board}.wasm` : board in sketches ? `.build/${board}.hex` : `firmware/${board}/firmware.hex`] = fw;
  }
  return files;
}

export function fromFiles(files: Files) {
  if (!files['project.json']) throw new Error('not a project: project.json is missing');
  const project: Project = JSON.parse(dec.decode(files['project.json']));
  const sketches: Record<string, string> = {};
  const firmware: Record<string, Uint8Array> = {};
  for (const [path, bytes] of Object.entries(files)) {
    const s = path.match(/^firmware\/([^/]+)\/(?:sketch\.ino|main\.py)$/);
    if (s) sketches[s[1]] = dec.decode(bytes);
    const w = path.match(/^\.build\/([^/]+)\.(?:wasm|hex)$/);
    if (w && !isHex(firmware[w[1]])) firmware[w[1]] = bytes;
    const h = path.match(/^firmware\/([^/]+)\/firmware\.hex$/);
    if (h) firmware[h[1]] = bytes; // a HEX file chooses accurate mode over a cached sketch build
  }
  return { project, sketches, firmware };
}

// ---- web: OPFS, one directory per project ----

const opfsRoot = async () => (await navigator.storage.getDirectory()).getDirectoryHandle('projects', { create: true });

export const opfs = {
  available: () => typeof navigator !== 'undefined' && !!navigator.storage?.getDirectory,

  async list(): Promise<string[]> {
    const names: string[] = [];
    for await (const [name, h] of (await opfsRoot()) as unknown as AsyncIterable<[string, FileSystemHandle]>) if (h.kind === 'directory') names.push(name);
    return names.sort();
  },

  async save(name: string, files: Files) {
    navigator.storage.persist?.(); // best effort: browsers may still evict, hence Export
    const root = await opfsRoot();
    await root.removeEntry(name, { recursive: true }).catch(() => {}); // drop stale files
    const dir = await root.getDirectoryHandle(name, { create: true });
    for (const [path, bytes] of Object.entries(files)) {
      const parts = path.split('/');
      let d = dir;
      for (const p of parts.slice(0, -1)) d = await d.getDirectoryHandle(p, { create: true });
      const w = await (await d.getFileHandle(parts.at(-1)!, { create: true })).createWritable();
      await w.write(bytes as BufferSource);
      await w.close();
    }
  },

  async load(name: string): Promise<Files> {
    const files: Files = {};
    const walk = async (d: FileSystemDirectoryHandle, prefix: string) => {
      for await (const [n, h] of d as unknown as AsyncIterable<[string, FileSystemHandle]>) {
        if (h.kind === 'directory') await walk(h as FileSystemDirectoryHandle, `${prefix}${n}/`);
        else files[prefix + n] = new Uint8Array(await (await (h as FileSystemFileHandle).getFile()).arrayBuffer());
      }
    };
    await walk(await (await opfsRoot()).getDirectoryHandle(name), '');
    return files;
  },
};

// ---- .ltp: a plain zip (stored entries on write; stored or deflated on read) ----

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
export function crc32(b: Uint8Array) {
  let c = 0xffffffff;
  for (const x of b) c = CRC_TABLE[(c ^ x) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

export function zip(files: Files): Uint8Array {
  const chunks: Uint8Array[] = [];
  const central: Uint8Array[] = [];
  let offset = 0;
  const header = (size: number) => {
    const b = new Uint8Array(size);
    return [b, new DataView(b.buffer)] as const;
  };
  for (const [path, data] of Object.entries(files)) {
    const name = enc.encode(path);
    const crc = crc32(data);
    const [local, l] = header(30);
    l.setUint32(0, 0x04034b50, true);
    l.setUint16(4, 20, true);
    l.setUint16(6, 0x0800, true); // UTF-8 names
    l.setUint32(14, crc, true);
    l.setUint32(18, data.length, true);
    l.setUint32(22, data.length, true);
    l.setUint16(26, name.length, true);
    const [cen, c] = header(46);
    c.setUint32(0, 0x02014b50, true);
    c.setUint16(4, 20, true);
    c.setUint16(6, 20, true);
    c.setUint16(8, 0x0800, true);
    c.setUint32(16, crc, true);
    c.setUint32(20, data.length, true);
    c.setUint32(24, data.length, true);
    c.setUint16(28, name.length, true);
    c.setUint32(42, offset, true);
    chunks.push(local, name, data);
    central.push(cen, name);
    offset += 30 + name.length + data.length;
  }
  const size = central.reduce((n, b) => n + b.length, 0);
  const [end, e] = header(22);
  e.setUint32(0, 0x06054b50, true);
  e.setUint16(8, central.length / 2, true);
  e.setUint16(10, central.length / 2, true);
  e.setUint32(12, size, true);
  e.setUint32(16, offset, true);
  const out = new Uint8Array(offset + size + 22);
  let p = 0;
  for (const b of [...chunks, ...central, end]) out.set(b, (p += b.length) - b.length);
  return out;
}

const MAX_FILE = 64 << 20; // untrusted input: refuse absurd entries before inflating

export async function unzip(bytes: Uint8Array): Promise<Files> {
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let eocd = bytes.length - 22;
  while (eocd >= 0 && v.getUint32(eocd, true) !== 0x06054b50) eocd--;
  if (eocd < 0) throw new Error('not a .ltp/zip file');
  const files: Files = {};
  let p = v.getUint32(eocd + 16, true);
  for (let i = v.getUint16(eocd + 10, true); i > 0; i--) {
    if (v.getUint32(p, true) !== 0x02014b50) throw new Error('corrupt zip directory');
    const method = v.getUint16(p + 10, true);
    const crc = v.getUint32(p + 16, true);
    const csize = v.getUint32(p + 20, true);
    const usize = v.getUint32(p + 24, true);
    const nlen = v.getUint16(p + 28, true);
    const name = dec.decode(bytes.subarray(p + 46, p + 46 + nlen));
    const local = v.getUint32(p + 42, true);
    p += 46 + nlen + v.getUint16(p + 30, true) + v.getUint16(p + 32, true);
    if (name.endsWith('/')) continue;
    if (usize > MAX_FILE || name.split('/').some((s) => s === '..' || s === '') ) throw new Error(`refusing zip entry ${name}`);
    const start = local + 30 + v.getUint16(local + 26, true) + v.getUint16(local + 28, true);
    const raw = bytes.subarray(start, start + csize);
    let data: Uint8Array;
    if (method === 0) data = raw;
    else if (method === 8) data = new Uint8Array(await new Response(new Blob([raw as BlobPart]).stream().pipeThrough(new DecompressionStream('deflate-raw'))).arrayBuffer());
    else throw new Error(`${name}: unsupported zip compression ${method}`);
    if (crc32(data) !== crc) throw new Error(`${name}: checksum mismatch`);
    files[name] = data;
  }
  return files;
}

// ---- desktop: real folders through Rust commands ----

export const folder = {
  async pick(): Promise<string | null> {
    const { open } = await import('@tauri-apps/plugin-dialog');
    return (await open({ directory: true, title: 'Project folder' })) as string | null;
  },
  async save(dir: string, files: Files) {
    const { invoke } = await import('@tauri-apps/api/core');
    await invoke('write_project', { dir, files: Object.fromEntries(Object.entries(files).map(([k, v]) => [k, Array.from(v)])) });
  },
  async load(dir: string): Promise<Files> {
    const { invoke } = await import('@tauri-apps/api/core');
    const raw = await invoke<Record<string, number[]>>('read_project', { dir });
    return Object.fromEntries(Object.entries(raw).map(([k, v]) => [k, new Uint8Array(v)]));
  },
};
