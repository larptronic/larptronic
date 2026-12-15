// Canvas2D layouts named by a part's `visual.layout` (clean-room, schematic-style artwork).
// shortcut: drawn with Canvas2D into one texture per part; SVG artwork + atlas come with the asset pipeline.
import type { Part } from './backend/types';
import { partDef } from './library';

export interface PartLayout {
  w: number;
  h: number;
  pins: Record<string, [number, number]>;
  /** Glow spots driven by `RunReport.leds_ma` keys, relative to the part origin; color defaults to `visual.color`. */
  leds?: { key: (p: Part) => string; at: [number, number]; r: number; color?: string }[];
  draw(ctx: CanvasRenderingContext2D, part: Part): void;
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
    pins: { '1': [4, 12], '2': [76, 12] },
    draw(ctx, part) {
      ctx.strokeStyle = '#999';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(4, 12);
      ctx.lineTo(76, 12);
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
    pins: { A: [10, 52], K: [22, 52] },
    leds: [{ key: (p) => p.id, at: [16, 18], r: 14 }],
    draw(ctx, part) {
      ctx.strokeStyle = '#aaa';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(10, 30);
      ctx.lineTo(10, 52);
      ctx.moveTo(22, 30);
      ctx.lineTo(22, 52);
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(16, 18, 12, 0, Math.PI * 2);
      ctx.fillStyle = '#222';
      ctx.fill();
      ctx.globalAlpha = 0.45; // unlit lens: a dim tint of the emitted color
      ctx.fillStyle = partDef(part.kind)?.visual.color ?? '#ff3b30';
      ctx.fill();
      ctx.globalAlpha = 1;
      ctx.fillStyle = '#ccc';
      ctx.font = '7px sans-serif';
      ctx.fillText('+', 3, 46);
      ctx.fillText(part.id, 0, 7);
      pinDots(ctx, this.pins);
    },
  },
  button: {
    w: 44,
    h: 44,
    pins: { '1': [4, 22], '2': [40, 22] },
    draw(ctx, part) {
      ctx.fillStyle = '#444';
      ctx.fillRect(6, 6, 32, 32);
      ctx.fillStyle = '#222';
      ctx.beginPath();
      ctx.arc(22, 22, 10, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = '#ccc';
      ctx.font = '7px sans-serif';
      ctx.fillText(part.id, 6, 5);
      pinDots(ctx, this.pins);
    },
  },
  pot: {
    w: 52,
    h: 56,
    pins: { '1': [8, 52], W: [26, 52], '2': [44, 52] },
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
      ctx.fillStyle = '#ccc';
      ctx.font = '7px sans-serif';
      ctx.fillText(part.id, 4, 52 - 2);
      pinDots(ctx, this.pins);
    },
  },
};

export const layoutOf = (kind: string): PartLayout | undefined => LAYOUTS[partDef(kind)?.visual.layout ?? ''];
