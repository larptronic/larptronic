// Canvas2D layouts named by a part's `visual.layout` (clean-room, schematic-style artwork).
// shortcut: drawn with Canvas2D into one texture per part; SVG artwork + atlas come with the asset pipeline.
import type { Actuator, Display, Part } from './backend/types';
import { partDef } from './library';
import { svgLayout } from './svgParts';

export type Live = Display | Actuator;

/** Ink for labels drawn directly on the bench background; kept in sync with the active theme. */
let canvasInk = '#ccc';
export const setCanvasInk = (color: string) => {
  canvasInk = color;
};

export interface PartLayout {
  w: number;
  h: number;
  pins: Record<string, [number, number]>;
  /** Glow spots driven by `RunReport.leds_ma` keys, relative to the part origin; color defaults to `visual.color`. */
  leds?: { key: (p: Part) => string; at: [number, number]; r: number; color?: string }[];
  draw(ctx: CanvasRenderingContext2D, part: Part): void;
  /** Artwork as SVG text for this part (theme tokens already filled), rasterized in place of `draw`. */
  svg?: (part: Part) => string;
  /** Live screen at `at` (w×h world units), drawn into its own `px`-sized canvas from `RunReport.displays[part.id]` or `.actuators[part.id]`. */
  screen?: { at: [number, number]; w: number; h: number; px: [number, number]; draw(ctx: CanvasRenderingContext2D, d: Live | undefined): void };
}

const UNO_TOP = ['D13', 'D12', 'D11', 'D10', 'D9', 'D8', 'D7', 'D6', 'D5', 'D4', 'D3', 'D2', 'D1', 'D0'];
const UNO_BOTTOM = ['3V3', '5V', 'GND', '', 'A0', 'A1', 'A2', 'A3', 'A4', 'A5'];

function unoPins() {
  const pins: Record<string, [number, number]> = {};
  UNO_TOP.forEach((p, i) => (pins[p] = [70 + i * 16, 12]));
  UNO_BOTTOM.forEach((p, i) => p && (pins[p] = [70 + i * 16, 188]));
  return pins;
}

// 30-pin ESP32 DevKit header order (EN and the second GND are not modelled).
const ESP32_TOP = ['', 'VP', 'VN', 'D34', 'D35', 'D32', 'D33', 'D25', 'D26', 'D27', 'D14', 'D12', 'D13', 'GND', 'VIN'];
const ESP32_BOTTOM = ['D23', 'D22', 'TX0', 'RX0', 'D21', 'D19', 'D18', 'D5', 'TX2', 'RX2', 'D4', 'D2', 'D15', '', '3V3'];

function esp32Pins() {
  const pins: Record<string, [number, number]> = {};
  ESP32_TOP.forEach((p, i) => p && (pins[p] = [34 + i * 18, 12]));
  ESP32_BOTTOM.forEach((p, i) => p && (pins[p] = [34 + i * 18, 128]));
  return pins;
}

function pinDots(ctx: CanvasRenderingContext2D, pins: Record<string, [number, number]>) {
  ctx.fillStyle = '#d8c27a';
  for (const [x, y] of Object.values(pins)) {
    ctx.beginPath();
    ctx.arc(x, y, 4, 0, Math.PI * 2);
    ctx.fill();
  }
}

/** A pin header: names ('' leaves a gap) from `at` in steps of `step`; labels drawn at `label` offset. */
type Header = { names: string[]; at: [number, number]; step: [number, number]; label: [number, number] };

/** Board drawn as headers around a body, with the on-board LED (`<id>.L`) at `led`. */
function headerBoard(w: number, h: number, color: string, title: string, led: [number, number], headers: Header[]): PartLayout {
  const pins: Record<string, [number, number]> = {};
  const labels: [string, number, number][] = [];
  for (const { names, at, step, label } of headers)
    names.forEach((n, i) => {
      if (!n) return;
      const [x, y] = [at[0] + i * step[0], at[1] + i * step[1]];
      pins[n] = [x, y];
      labels.push([n, x + label[0], y + label[1]]);
    });
  return {
    w,
    h,
    pins,
    leds: [{ key: (p) => `${p.id}.L`, at: led, r: 7, color: '#ffb02e' }],
    draw(ctx, part) {
      ctx.fillStyle = color;
      ctx.fillRect(0, 0, w, h);
      ctx.fillStyle = 'rgba(0, 0, 0, 0.25)';
      for (const { names, at, step } of headers) {
        const [ex, ey] = [at[0] + (names.length - 1) * step[0], at[1] + (names.length - 1) * step[1]];
        ctx.fillRect(Math.min(at[0], ex) - 9, Math.min(at[1], ey) - 9, Math.abs(ex - at[0]) + 18, Math.abs(ey - at[1]) + 18);
      }
      ctx.fillStyle = '#e8f1f5';
      ctx.font = '7px sans-serif';
      ctx.textAlign = 'center';
      for (const [n, x, y] of labels) ctx.fillText(n, x, y);
      ctx.font = 'bold 14px sans-serif';
      ctx.fillText(`${part.id} · ${title}`, w / 2, h / 2 - 4);
      ctx.font = '9px sans-serif';
      ctx.fillText('L', led[0], led[1] + 18);
      ctx.fillStyle = '#333';
      ctx.fillRect(w / 2 - 22, h / 2 + 6, 44, 22); // MCU package
      pinDots(ctx, pins);
    },
  };
}

const range = (prefix: string, from: number, to: number) => Array.from({ length: Math.abs(to - from) + 1 }, (_, i) => `${prefix}${from + (to > from ? i : -i)}`);

export const LAYOUTS: Record<string, PartLayout> = {
  uno: {
    w: 320,
    h: 200,
    pins: unoPins(),
    leds: [{ key: (p) => `${p.id}.L`, at: [40, 40], r: 7, color: '#ffb02e' }],
    draw(ctx, part) {
      ctx.fillStyle = '#1f6f8b';
      ctx.fillRect(0, 0, 320, 200);
      ctx.fillStyle = '#16536a';
      ctx.fillRect(56, 0, 236, 24);
      ctx.fillRect(56, 176, 172, 24);
      ctx.fillStyle = '#e8f1f5';
      ctx.font = '7px sans-serif';
      ctx.textAlign = 'center';
      for (const [name, [x, y]] of Object.entries(unoPins())) ctx.fillText(name, x, y < 100 ? y + 18 : y - 12);
      ctx.font = 'bold 16px sans-serif';
      ctx.fillText(`${part.id} · UNO-compatible`, 180, 100);
      ctx.font = '9px sans-serif';
      ctx.fillText('L', 40, 58);
      ctx.fillStyle = '#333';
      ctx.fillRect(130, 120, 80, 40); // MCU package
      pinDots(ctx, unoPins());
    },
  },
  // Nano header order (RESET, AREF, VIN and the second GND are not modelled).
  nano: headerBoard(280, 120, '#1f5f8b', 'Nano-compatible', [250, 50], [
    { names: ['D1', 'D0', '', 'GND', ...range('D', 2, 12)], at: [28, 12], step: [16, 0], label: [0, 18] },
    { names: ['D13', '3V3', '', ...range('A', 0, 7), '5V'], at: [28, 108], step: [16, 0], label: [0, -12] },
  ]),
  // Mega 2560: UNO-style headers plus D14–D21 and A8–A15, and the D22–D53 double header at the end.
  mega: headerBoard(560, 300, '#1f6f8b', 'Mega 2560-compatible', [40, 60], [
    { names: [...range('D', 13, 0), '', ...range('D', 14, 21)], at: [70, 12], step: [16, 0], label: [0, 18] },
    { names: ['3V3', '5V', 'GND', '', ...range('A', 0, 15)], at: [70, 288], step: [16, 0], label: [0, -12] },
    { names: range('D', 22, 52).filter((_, i) => i % 2 === 0), at: [490, 30], step: [0, 16], label: [-16, 3] },
    { names: range('D', 23, 53).filter((_, i) => i % 2 === 0), at: [506, 30], step: [0, 16], label: [16, 3] },
  ]),
  esp32: {
    w: 320,
    h: 140,
    pins: esp32Pins(),
    leds: [{ key: (p) => `${p.id}.L`, at: [290, 70], r: 6, color: '#3b8cff' }],
    draw(ctx, part) {
      ctx.fillStyle = '#20262e';
      ctx.fillRect(0, 0, 320, 140);
      ctx.fillStyle = '#2b333d';
      ctx.fillRect(20, 0, 280, 24);
      ctx.fillRect(20, 116, 280, 24);
      ctx.fillStyle = '#9aa4ae';
      ctx.fillRect(60, 40, 150, 60); // module shield
      ctx.fillStyle = '#e8f1f5';
      ctx.font = '7px sans-serif';
      ctx.textAlign = 'center';
      for (const [name, [x, y]] of Object.entries(esp32Pins())) ctx.fillText(name, x, y < 70 ? y + 18 : y - 12);
      ctx.fillStyle = '#20262e';
      ctx.font = 'bold 13px sans-serif';
      ctx.fillText('ESP32', 135, 68);
      ctx.font = '9px sans-serif';
      ctx.fillText(part.id, 135, 84);
      ctx.fillStyle = '#e8f1f5';
      ctx.fillText('D2', 290, 88);
      pinDots(ctx, esp32Pins());
    },
  },
  resistor: {
    w: 80,
    h: 24,
    pins: { '1': [8, 12], '2': [72, 12] },
    draw(ctx, part) {
      ctx.strokeStyle = '#999';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(8, 12);
      ctx.lineTo(72, 12);
      ctx.stroke();
      ctx.fillStyle = '#d9b38c';
      ctx.fillRect(20, 4, 40, 16);
      ctx.fillStyle = '#222';
      ctx.font = '9px sans-serif';
      ctx.textAlign = 'center';
      ctx.fillText(`${part.params?.ohms ?? 220} Ω`, 40, 15);
      pinDots(ctx, this.pins);
    },
  },
  led: {
    w: 32,
    h: 56,
    pins: { A: [8, 52], K: [24, 52] },
    leds: [{ key: (p) => p.id, at: [16, 18], r: 14 }],
    draw(ctx, part) {
      ctx.strokeStyle = '#aaa';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(8, 30);
      ctx.lineTo(8, 52);
      ctx.moveTo(24, 30);
      ctx.lineTo(24, 52);
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(16, 18, 12, 0, Math.PI * 2);
      ctx.fillStyle = '#222';
      ctx.fill();
      ctx.globalAlpha = 0.45; // unlit lens: a dim tint of the emitted color
      ctx.fillStyle = partDef(part.kind)?.visual.color ?? '#ff3b30';
      ctx.fill();
      ctx.globalAlpha = 1;
      ctx.fillStyle = canvasInk;
      ctx.font = '7px sans-serif';
      ctx.fillText('+', 3, 46);
      ctx.fillText(part.id, 0, 7);
      pinDots(ctx, this.pins);
    },
  },
  button: {
    w: 44,
    h: 44,
    pins: { '1': [6, 22], '2': [38, 22] },
    draw(ctx, part) {
      ctx.fillStyle = '#444';
      ctx.fillRect(6, 6, 32, 32);
      ctx.fillStyle = '#222';
      ctx.beginPath();
      ctx.arc(22, 22, 10, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = canvasInk;
      ctx.font = '7px sans-serif';
      ctx.fillText(part.id, 6, 5);
      pinDots(ctx, this.pins);
    },
  },
  pot: {
    w: 52,
    h: 56,
    pins: { '1': [10, 52], W: [26, 52], '2': [42, 52] },
    draw(ctx, part) {
      ctx.fillStyle = '#2b4c7e';
      ctx.fillRect(4, 4, 44, 38);
      ctx.fillStyle = '#ddd';
      ctx.beginPath();
      ctx.arc(26, 23, 12, 0, Math.PI * 2);
      ctx.fill();
      const pos = part.params?.pos ?? 0.5;
      const a = Math.PI * (0.75 + 1.5 * pos);
      ctx.strokeStyle = '#222';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(26, 23);
      ctx.lineTo(26 + Math.cos(a) * 11, 23 + Math.sin(a) * 11);
      ctx.stroke();
      ctx.fillStyle = canvasInk;
      ctx.font = '7px sans-serif';
      ctx.fillText(part.id, 4, 52 - 2);
      pinDots(ctx, this.pins);
    },
  },
};

function label(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, align: CanvasTextAlign = 'left', color = '#ccc') {
  ctx.fillStyle = color;
  ctx.font = '7px sans-serif';
  ctx.textAlign = align;
  ctx.fillText(text, x, y);
}

/** Label on the bench background (themed ink). */
function tag(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, align: CanvasTextAlign = 'left') {
  label(ctx, text, x, y, align, canvasInk);
}

function leads(ctx: CanvasRenderingContext2D, segs: [number, number, number, number][]) {
  ctx.strokeStyle = '#999';
  ctx.lineWidth = 2;
  ctx.beginPath();
  for (const [x1, y1, x2, y2] of segs) {
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
  }
  ctx.stroke();
}

const mpn = (p: Part) => partDef(p.kind)?.mpn?.[0] ?? '';

/** Axial two-lead body (diodes, sensors): pins 1/A left, 2/K right. */
function axial(ids: [string, string], body: string, deco: (ctx: CanvasRenderingContext2D, p: Part) => void): PartLayout {
  return {
    w: 80,
    h: 28,
    pins: { [ids[0]]: [8, 14], [ids[1]]: [72, 14] },
    draw(ctx, part) {
      leads(ctx, [[8, 14, 72, 14]]);
      ctx.fillStyle = body;
      ctx.fillRect(22, 7, 36, 14);
      deco(ctx, part);
      tag(ctx, part.id, 2, 6);
      pinDots(ctx, this.pins);
    },
  };
}

/** Three-lead package; `order` lists pin ids left to right. */
function package3(order: string[], tab: boolean): PartLayout {
  const pins = Object.fromEntries(order.map((id, i) => [id, [10 + i * 16, 60] as [number, number]]));
  return {
    w: 52,
    h: 64,
    pins,
    draw(ctx, part) {
      leads(ctx, order.map((_, i) => [10 + i * 16, 36, 10 + i * 16, 60]));
      ctx.fillStyle = '#222';
      if (tab) {
        ctx.fillStyle = '#9aa4ae';
        ctx.fillRect(4, 0, 44, 12); // heatsink tab
        ctx.fillStyle = '#222';
        ctx.fillRect(4, 12, 44, 24);
      } else {
        ctx.beginPath();
        ctx.moveTo(6, 36);
        ctx.lineTo(6, 18);
        ctx.arc(26, 18, 20, Math.PI, 0);
        ctx.lineTo(46, 36);
        ctx.fill();
      }
      label(ctx, mpn(part), 26, 28, 'center');
      ctx.font = '6px sans-serif';
      order.forEach((id, i) => ctx.fillText(id, 10 + i * 16 + 5, 52));
      label(ctx, part.id, 26, 8, 'center');
      pinDots(ctx, this.pins);
    },
  };
}

Object.assign(LAYOUTS, {
  diode: axial(['A', 'K'], '#333', (ctx, p) => {
    ctx.fillStyle = '#ddd';
    ctx.fillRect(52, 7, 3, 14); // cathode band
    label(ctx, mpn(p), 38, 17, 'center');
  }),
  zener: axial(['A', 'K'], '#c96a2b', (ctx, p) => {
    ctx.fillStyle = '#222';
    ctx.fillRect(52, 7, 3, 14);
    label(ctx, `${p.params?.vz ?? partDef(p.kind)?.model.params.vz} V`, 38, 17, 'center');
  }),
  ldr: axial(['1', '2'], '#b5651d', (ctx, p) => {
    ctx.strokeStyle = '#e8d38a';
    ctx.beginPath();
    for (let x = 24; x <= 56; x += 4) ctx.lineTo(x, x % 8 ? 10 : 18);
    ctx.stroke();
    tag(ctx, `LDR ${p.params?.lux ?? partDef(p.kind)?.model.params.lux} lx`, 40, 27, 'center');
  }),
  ntc: axial(['1', '2'], '#1f4f9a', (ctx, p) => label(ctx, `NTC ${p.params?.temp_c ?? partDef(p.kind)?.model.params.temp_c} °C`, 40, 17, 'center')),
  'to92-ebc': package3(['E', 'B', 'C'], false),
  'to92-cbe': package3(['C', 'B', 'E'], false),
  'to92-sgd': package3(['S', 'G', 'D'], false),
  'to220-gds': package3(['G', 'D', 'S'], true),
  'to220-bce': package3(['B', 'C', 'E'], true),
  switch: {
    w: 52,
    h: 32,
    pins: { '1': [10, 26], '2': [42, 26] },
    draw(ctx, part) {
      const on = (part.params?.on ?? 0) > 0.5;
      ctx.fillStyle = '#444';
      ctx.fillRect(4, 10, 44, 12);
      leads(ctx, [[14, 16, on ? 38 : 30, on ? 16 : 4]]);
      tag(ctx, part.id, 2, 6);
      pinDots(ctx, this.pins);
    },
  },
  spdt: {
    w: 60,
    h: 32,
    pins: { '1': [14, 26], C: [30, 26], '2': [46, 26] },
    draw(ctx, part) {
      const on = (part.params?.on ?? 0) > 0.5;
      ctx.fillStyle = '#444';
      ctx.fillRect(4, 8, 52, 12);
      ctx.fillStyle = '#ddd';
      ctx.fillRect(on ? 32 : 14, 4, 14, 8); // slider knob
      tag(ctx, part.id, 2, 6);
      ctx.font = '6px sans-serif';
      ctx.fillText('C', 33, 22);
      pinDots(ctx, this.pins);
    },
  },
  battery: {
    w: 72,
    h: 36,
    pins: { '+': [66, 30], '-': [6, 30] },
    draw(ctx, part) {
      ctx.fillStyle = '#2a2a2a';
      ctx.fillRect(10, 6, 52, 18);
      ctx.fillStyle = '#c9a227';
      ctx.fillRect(62, 11, 4, 8); // positive terminal
      label(ctx, `${part.params?.v ?? partDef(part.kind)?.model.params.v} V`, 36, 18, 'center');
      tag(ctx, '+', 60, 34);
      tag(ctx, '−', 10, 34);
      tag(ctx, part.id, 10, 4);
      pinDots(ctx, this.pins);
    },
  },
} satisfies Record<string, PartLayout>);

/** Module board with a header (`pins` left to right at y = 6, breadboard pitch) and a screen window. */
function module(w: number, h: number, color: string, names: string[], title: (p: Part) => string): PartLayout {
  const step = 16;
  const pins = Object.fromEntries(names.map((n, i) => [n, [w / 2 - ((names.length - 1) * step) / 2 + i * step, 6] as [number, number]]));
  return {
    w,
    h,
    pins,
    draw(ctx, part) {
      ctx.fillStyle = color;
      ctx.fillRect(0, 0, w, h);
      ctx.font = '6px sans-serif';
      ctx.textAlign = 'center';
      ctx.fillStyle = '#e8f1f5';
      for (const [n, [x]] of Object.entries(pins)) ctx.fillText(n, x, 18);
      label(ctx, title(part), 4, h - 3);
      pinDots(ctx, pins);
    },
  };
}

const OLED_ON = '#8fd8ff';
/** Segment centres of the `seg7` layout. */
const SEG7: Record<string, [number, number]> = { A: [35, 22], B: [50, 36], C: [50, 64], D: [35, 78], E: [20, 64], F: [20, 36], G: [35, 50], DP: [60, 80] };
const LCD = { lit: '#9ccc3c', dark: '#3d4f1c', ink: '#1d2a0c', inkDark: '#93a86a' };

Object.assign(LAYOUTS, {
  // 0.96" OLED breakout: 128×64 pixels, header GND VCC SCL SDA.
  oled: {
    ...module(100, 82, '#1c3a63', ['GND', 'VCC', 'SCL', 'SDA'], (p) => `${p.id} · SSD1306`),
    screen: {
      at: [6, 24],
      w: 88,
      h: 44,
      px: [128, 64],
      draw(ctx, d) {
        ctx.fillStyle = '#05070a';
        ctx.fillRect(0, 0, 128, 64);
        if (d?.kind !== 'pixels' || !d.on) return;
        ctx.fillStyle = OLED_ON;
        d.rows.forEach((row, y) => {
          for (let x = 0; x < d.w; x++) if ((parseInt(row[x >> 2], 16) >> (3 - (x & 3))) & 1) ctx.fillRect(x, y, 1, 1);
        });
      },
    },
  },
  // 16×2 character LCD with an I2C backpack (header GND VCC SDA SCL).
  lcd1602: {
    ...module(200, 82, '#1a5b2a', ['GND', 'VCC', 'SDA', 'SCL'], (p) => `${p.id} · LCD 1602 I2C`),
    screen: {
      at: [12, 24],
      w: 176,
      h: 44,
      px: [352, 88],
      draw(ctx, d) {
        const lit = d?.kind === 'text' && d.backlight;
        ctx.fillStyle = lit ? LCD.lit : LCD.dark;
        ctx.fillRect(0, 0, 352, 88);
        if (d?.kind !== 'text' || !d.on) return;
        ctx.fillStyle = lit ? LCD.ink : LCD.inkDark;
        ctx.font = '28px monospace';
        ctx.textAlign = 'center';
        d.rows.forEach((row, y) => [...row].forEach((c, x) => ctx.fillText(c, 14 + x * 20.5, 34 + y * 38)));
      },
    },
  },
  // LM75A breakout: header VCC GND SDA SCL; the temperature is a live input.
  lm75: module(70, 48, '#5b1a4a', ['VCC', 'GND', 'SDA', 'SCL'], (p) => `${p.id} · LM75A ${p.params?.temp_c ?? partDef(p.kind)?.model.params.temp_c} °C`),
} satisfies Record<string, PartLayout>);

/** Dark readout window for an actuator's live value. */
function readout(ctx: CanvasRenderingContext2D, text: string, w: number, h: number) {
  ctx.fillStyle = '#10141a';
  ctx.fillRect(0, 0, w, h);
  ctx.fillStyle = '#9fe870';
  ctx.font = `${Math.round(h * 0.45)}px monospace`;
  ctx.textAlign = 'center';
  ctx.fillText(text, w / 2, h * 0.68);
}

Object.assign(LAYOUTS, {
  // Hobby servo: header GND VCC SIG; the horn turns to the reported angle (0° pointing left).
  servo: {
    ...module(80, 80, '#2b4f9e', ['GND', 'VCC', 'SIG'], (p) => `${p.id} · servo`),
    screen: {
      at: [10, 22],
      w: 60,
      h: 46,
      px: [120, 92],
      draw(ctx, d) {
        const a = d?.kind === 'servo' ? d.angle_deg : 90;
        ctx.fillStyle = '#16264d';
        ctx.fillRect(0, 0, 120, 92);
        const [cx, cy] = [60, 70];
        ctx.strokeStyle = '#f2f2f2';
        ctx.lineWidth = 10;
        ctx.lineCap = 'round';
        ctx.beginPath();
        ctx.moveTo(cx, cy);
        const rad = Math.PI - (a * Math.PI) / 180;
        ctx.lineTo(cx + 46 * Math.cos(rad), cy - 46 * Math.sin(rad));
        ctx.stroke();
        ctx.fillStyle = '#9fe870';
        ctx.font = '16px monospace';
        ctx.textAlign = 'center';
        ctx.fillText(`${a.toFixed(0)}°`, cx, 88);
      },
    },
  },
  bmp280: module(80, 48, '#5a2d82', ['VCC', 'GND', 'SCL', 'SDA'], (p) => `${p.id} · BMP280 ${p.params?.pressure_hpa ?? partDef(p.kind)?.model.params.pressure_hpa} hPa`),
  mpu6050: module(80, 56, '#1c4f8a', ['VCC', 'GND', 'SCL', 'SDA'], (p) => `${p.id} · MPU-6050`),
  dht: module(60, 70, '#2f7fbf', ['VCC', 'DATA', 'GND'], (p) => `${p.id} · ${partDef(p.kind)?.model.params.dht11 ? 'DHT11' : 'DHT22'}`),
  'to92-temp': module(60, 40, '#2a2a2a', ['VCC', 'VOUT', 'GND'], (p) => `${p.id} · ${p.params?.temp_c ?? partDef(p.kind)?.model.params.temp_c} °C`),
  // 28BYJ-48 + ULN2003 board: header IN1–IN4, VCC, GND; the dial shows the shaft angle.
  stepper: {
    ...module(110, 96, '#1f6b4a', ['IN1', 'IN2', 'IN3', 'IN4', 'VCC', 'GND'], (p) => `${p.id} · 28BYJ-48`),
    screen: {
      at: [25, 24],
      w: 60,
      h: 60,
      px: [120, 120],
      draw(ctx, d) {
        const a = d?.kind === 'stepper' ? d.angle_deg : 0;
        ctx.fillStyle = '#c9c9c9';
        ctx.beginPath();
        ctx.arc(60, 60, 58, 0, Math.PI * 2);
        ctx.fill();
        ctx.strokeStyle = '#d93a2b';
        ctx.lineWidth = 10;
        ctx.lineCap = 'round';
        ctx.beginPath();
        ctx.moveTo(60, 60);
        const rad = (a * Math.PI) / 180 - Math.PI / 2; // 0° up, clockwise
        ctx.lineTo(60 + 44 * Math.cos(rad), 60 + 44 * Math.sin(rad));
        ctx.stroke();
        ctx.fillStyle = '#10141a';
        ctx.font = '18px monospace';
        ctx.textAlign = 'center';
        ctx.fillText(`${a.toFixed(0)}°`, 60, 112);
      },
    },
  },
  // Gear motor: terminals 1 and 2; the readout shows output-shaft rpm (sign = direction).
  motor: {
    ...module(70, 56, '#c9a227', ['1', '2'], (p) => `${p.id} · motor`),
    screen: { at: [6, 22], w: 58, h: 22, px: [116, 44], draw: (ctx, d) => readout(ctx, d?.kind === 'motor' ? `${d.rpm} rpm` : '—', 116, 44) },
  },
  // Passive buzzer: + and −; the readout shows the tone frequency.
  buzzer: {
    ...module(60, 52, '#222', ['+', '-'], (p) => `${p.id} · buzzer`),
    screen: { at: [6, 22], w: 48, h: 18, px: [96, 36], draw: (ctx, d) => readout(ctx, d?.kind === 'tone' && d.hz > 0 ? `${Math.round(d.hz)} Hz` : 'silent', 96, 36) },
  },
  // 8×8 LED matrix on a MAX7219 module: header VCC GND DIN CS CLK; red dots for lit pixels.
  max7219: {
    ...module(84, 96, '#1d4d2b', ['VCC', 'GND', 'DIN', 'CS', 'CLK'], (p) => `${p.id} · MAX7219`),
    screen: {
      at: [10, 24],
      w: 64,
      h: 64,
      px: [128, 128],
      draw(ctx, d) {
        ctx.fillStyle = '#111';
        ctx.fillRect(0, 0, 128, 128);
        const rows = d?.kind === 'pixels' && d.on ? d.rows : null;
        for (let y = 0; y < 8; y++)
          for (let x = 0; x < 8; x++) {
            const lit = rows && (parseInt(rows[y], 16) >> (7 - x)) & 1;
            ctx.fillStyle = lit ? '#ff3b30' : '#3a1d1d';
            ctx.beginPath();
            ctx.arc(8 + x * 16, 8 + y * 16, 6, 0, Math.PI * 2);
            ctx.fill();
          }
      },
    },
  },
  // MCP3008 on a breakout: one 16-pin header.
  mcp3008: module(270, 40, '#222', ['CH0', 'CH1', 'CH2', 'CH3', 'CH4', 'CH5', 'CH6', 'CH7', 'VCC', 'VREF', 'AGND', 'CLK', 'DOUT', 'DIN', 'CS', 'GND'], (p) => `${p.id} · MCP3008`),
  // L298N dual H-bridge module.
  l298n: module(220, 48, '#a3262a', ['IN1', 'IN2', 'IN3', 'IN4', 'ENA', 'ENB', 'OUT1', 'OUT2', 'OUT3', 'OUT4', 'VS', 'GND'], (p) => `${p.id} · L298N`),
  hcsr04: module(90, 48, '#1d5fa8', ['VCC', 'TRIG', 'ECHO', 'GND'], (p) => `${p.id} · ${p.params?.distance_cm ?? partDef(p.kind)?.model.params.distance_cm} cm`),
  pir: module(70, 48, '#2f7a3a', ['VCC', 'OUT', 'GND'], (p) => `${p.id} · PIR${(p.params?.motion ?? 0) >= 0.5 ? ' ●' : ''}`),
  hc595: module(360, 40, '#222', ['Q1', 'Q2', 'Q3', 'Q4', 'Q5', 'Q6', 'Q7', 'GND', 'Q7S', 'SRCLR', 'SRCLK', 'RCLK', 'OE', 'SER', 'Q0', 'VCC'], (p) => `${p.id} · 74HC595`),
  relay: module(110, 48, '#1a4f8a', ['VCC', 'GND', 'IN', 'COM', 'NO', 'NC'], (p) => `${p.id} · relay 5 V`),
  // 7-segment digit: one glow per segment pin (`<id>.A`…`<id>.DP`).
  seg7: {
    w: 70,
    h: 100,
    pins: Object.fromEntries([
      ...['G', 'F', 'COM', 'A', 'B'].map((n, i) => [n, [11 + i * 12, 6]]),
      ...['E', 'D', 'C', 'DP'].map((n, i) => [n, [11 + i * 12, 94]]),
    ]) as Record<string, [number, number]>,
    leds: Object.entries(SEG7).map(([seg, [x, y]]) => ({ key: (p: Part) => `${p.id}.${seg}`, at: [x, y] as [number, number], r: seg === 'DP' ? 3 : 6 })),
    draw(ctx, part) {
      ctx.fillStyle = '#1b1b1b';
      ctx.fillRect(0, 0, 70, 100);
      ctx.fillStyle = '#3a2a2a';
      for (const [seg, [x, y]] of Object.entries(SEG7)) {
        if (seg === 'DP') ctx.fillRect(x - 3, y - 3, 6, 6);
        else if (y === 22 || y === 50 || y === 78) ctx.fillRect(x - 12, y - 3, 24, 6);
        else ctx.fillRect(x - 3, y - 11, 6, 22);
      }
      ctx.fillStyle = '#ccc';
      ctx.font = '6px sans-serif';
      ctx.textAlign = 'center';
      for (const [n, [x, y]] of Object.entries(this.pins)) ctx.fillText(n, x, y < 50 ? y + 11 : y - 7);
      ctx.textAlign = 'left';
      ctx.fillText(part.id, 2, 52);
      pinDots(ctx, this.pins);
    },
  },
  // RGB LED: one glow per die (`<id>.R`, `.G`, `.B`).
  rgb: {
    w: 44,
    h: 56,
    pins: { R: [7, 52], COM: [17, 52], G: [27, 52], B: [37, 52] },
    leds: (
      [
        ['R', 14, '#ff3b30'],
        ['G', 22, '#34c759'],
        ['B', 30, '#0a84ff'],
      ] as const
    ).map(([c, x, color]) => ({ key: (p: Part) => `${p.id}.${c}`, at: [x, 18] as [number, number], r: 9, color })),
    draw(ctx, part) {
      ctx.strokeStyle = '#aaa';
      ctx.lineWidth = 2;
      ctx.beginPath();
      for (const [x] of Object.values(this.pins)) {
        ctx.moveTo(x, 30);
        ctx.lineTo(x, 52);
      }
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(22, 18, 13, 0, Math.PI * 2);
      ctx.fillStyle = '#3a3a3a';
      ctx.fill();
      ctx.fillStyle = canvasInk;
      ctx.font = '6px sans-serif';
      ctx.textAlign = 'center';
      for (const [n, [x]] of Object.entries(this.pins)) ctx.fillText(n === 'COM' ? 'C' : n, x, 43);
      ctx.textAlign = 'left';
      ctx.font = '7px sans-serif';
      ctx.fillText(part.id, 0, 7);
      pinDots(ctx, this.pins);
    },
  },
} satisfies Record<string, PartLayout>);

const KEYPAD = '123A456B789C*0#D';
/** A part's param, else its definition's default. */
const param = (p: Part, k: string) => p.params?.[k] ?? partDef(p.kind)?.model.params[k] ?? 0;

Object.assign(LAYOUTS, {
  // TM1637 4-digit module: the screen shows the digits the script decoded (red, colon inline).
  tm1637: {
    ...module(110, 62, '#1d3f73', ['CLK', 'DIO', 'VCC', 'GND'], (p) => `${p.id} · TM1637`),
    screen: {
      at: [8, 22],
      w: 94,
      h: 30,
      px: [188, 60],
      draw(ctx, d) {
        ctx.fillStyle = '#111';
        ctx.fillRect(0, 0, 188, 60);
        ctx.fillStyle = '#ff3b30';
        ctx.font = 'bold 40px monospace';
        ctx.textAlign = 'center';
        ctx.fillText(d?.kind === 'text' ? d.rows[0] : '', 94, 46);
      },
    },
  },
  ds3231: module(80, 48, '#1d4d8a', ['VCC', 'GND', 'SCL', 'SDA'], (p) => `${p.id} · DS3231`),
  keypad: module(120, 48, '#333', ['R1', 'R2', 'R3', 'R4', 'C1', 'C2', 'C3', 'C4'], (p) => {
    const k = Math.round(param(p, 'key'));
    return `${p.id} · keypad${k >= 1 && k <= 16 ? ` [${KEYPAD[k - 1]}]` : ''}`;
  }),
  joystick: module(84, 48, '#222', ['GND', 'VCC', 'VRx', 'VRy', 'SW'], (p) => `${p.id} · joystick`),
  encoder: module(84, 48, '#1d4d8a', ['CLK', 'DT', 'SW', 'VCC', 'GND'], (p) => `${p.id} · KY-040 ${param(p, 'position')}`),
  soil: module(70, 48, '#7a4a1d', ['VCC', 'GND', 'DO', 'AO'], (p) => `${p.id} · soil ${param(p, 'moisture')} %`),
  tcrt5000: module(70, 48, '#1d4d8a', ['VCC', 'GND', 'DO', 'AO'], (p) => `${p.id} · line ${param(p, 'reflectance')}`),
  irobstacle: module(60, 48, '#1d4d8a', ['OUT', 'GND', 'VCC'], (p) => `${p.id} · IR ${param(p, 'range_cm')} cm`),
  water: module(60, 48, '#a32020', ['S', '+', '-'], (p) => `${p.id} · ${param(p, 'level_mm')} mm`),
  // Bench multimeter: the screen shows the core's reading; jacks COM, V, A along the bottom.
  multimeter: {
    w: 72,
    h: 100,
    pins: { COM: [16, 90], V: [36, 90], A: [56, 90] },
    draw(ctx, part) {
      ctx.fillStyle = '#e0b21b';
      ctx.fillRect(0, 0, 72, 100);
      ctx.fillStyle = '#2b2b2b';
      ctx.fillRect(4, 4, 64, 92);
      ctx.fillStyle = '#e8f1f5';
      ctx.font = '6px sans-serif';
      ctx.textAlign = 'center';
      for (const [n, [x]] of Object.entries(this.pins)) ctx.fillText(n === 'V' ? 'VΩ' : n, x, 80);
      ctx.font = '7px sans-serif';
      ctx.fillText(part.id, 36, 46);
      pinDots(ctx, this.pins);
    },
    screen: {
      at: [8, 10],
      w: 56,
      h: 26,
      px: [224, 104],
      draw(ctx, d) {
        ctx.fillStyle = '#b9c7a3';
        ctx.fillRect(0, 0, 224, 104);
        ctx.fillStyle = '#1d2a0c';
        ctx.font = 'bold 40px monospace';
        ctx.textAlign = 'center';
        ctx.fillText(d?.kind === 'text' ? d.rows[0] : '', 112, 68);
      },
    },
  },
} satisfies Record<string, PartLayout>);

// Project components get a generic box: pins down the left side, then the right, labelled.
const userLayouts = new WeakMap<object, PartLayout>();
function userLayout(def: NonNullable<ReturnType<typeof partDef>>): PartLayout {
  const half = Math.ceil(def.pins.length / 2);
  const pins: Record<string, [number, number]> = {};
  def.pins.forEach((p, i) => (pins[p.id] = i < half ? [4, 20 + i * 16] : [86, 20 + (i - half) * 16]));
  return {
    w: 90,
    h: 24 + half * 16,
    pins,
    draw(ctx, part) {
      ctx.fillStyle = '#3a3f4b';
      ctx.fillRect(10, 8, 70, this.h - 12);
      ctx.fillStyle = canvasInk;
      ctx.font = '7px sans-serif';
      ctx.fillText(part.id, 10, 6);
      ctx.font = '6px monospace';
      def.pins.forEach((p, i) => {
        ctx.textAlign = i < half ? 'left' : 'right';
        ctx.fillText(p.id, i < half ? 12 : 78, 22 + (i < half ? i : i - half) * 16);
      });
      ctx.textAlign = 'left';
      pinDots(ctx, this.pins);
    },
  };
}

export const layoutOf = (kind: string): PartLayout | undefined => {
  const def = partDef(kind);
  const art = def && svgLayout(def);
  if (art) return art;
  if (def?.visual.layout !== 'user') return LAYOUTS[def?.visual.layout ?? ''];
  if (!userLayouts.has(def)) userLayouts.set(def, userLayout(def));
  return userLayouts.get(def);
};

/** Affine map of a part's turn and mirror: local (px, py) → [a·px + b·py + tx, c·px + d·py + ty]. */
export type Placement = { w: number; h: number; m: [number, number, number, number, number, number] };

/** Footprint and transform of a part after `flip` (left–right) then `rot` (clockwise quarter turns), top-left kept at its x, y. */
export function placement(part: Pick<Part, 'kind' | 'rot' | 'flip'>): Placement {
  const l = layoutOf(part.kind)!;
  let { w, h } = l;
  let m: Placement['m'] = part.flip ? [-1, 0, 0, 1, w, 0] : [1, 0, 0, 1, 0, 0];
  for (let r = part.rot ?? 0; r > 0; r -= 90) {
    const [a, b, c, d, tx, ty] = m;
    m = [-c, -d, a, b, h - ty, tx]; // (x, y) → (h − y, x)
    [w, h] = [h, w];
  }
  return { w, h, m };
}

/** A local point of the part's artwork in project coordinates. */
export const placePt = (part: Part, p: [number, number], pl = placement(part)): [number, number] => {
  const [a, b, c, d, tx, ty] = pl.m;
  return [part.x + a * p[0] + b * p[1] + tx, part.y + c * p[0] + d * p[1] + ty];
};
