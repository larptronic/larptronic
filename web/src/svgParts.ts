// Part artwork from the pack (`visual.svg`, packs/core/svg): geometry is read from the SVG,
// colours are `{token}` placeholders filled from the active theme. Rules: docs/PART_STYLE.md.
import type { Part } from './backend/types';
import { partDef, type PartDef } from './library';
import type { PartLayout } from './parts';

const SOURCES = Object.fromEntries(
  Object.entries(import.meta.glob<string>('../../packs/core/svg/*.svg', { query: '?raw', import: 'default', eager: true })).map(([path, src]) => [path.slice(path.lastIndexOf('/') + 1), src]),
);

/** Material colours: flat print inks that sit on the paper theme; darker, quieter on dark themes. */
const MATERIALS = {
  light: { pcb: '#3a87a6', silk: '#fbf7ea', ic: '#26262e', header: '#26262e', metal: '#c9c3b2', pin: '#d6b45a', lead: '#8f8a7d', resistor: '#e2c48e', gold: '#c9a227', red: '#c8453c', 'led-off': '#e8e0c8', breadboard: '#f3efe3', hole: '#4a4740', blue: '#2f63b5', 'pcb-green': '#3f8a4f', 'pcb-purple': '#6b4c9a', yellow: '#e0b21b' },
  dark: { pcb: '#2a6a85', silk: '#e9e3d2', ic: '#0d0f16', header: '#0d0f16', metal: '#8d887b', pin: '#c3a24e', lead: '#77736a', resistor: '#b99a64', gold: '#b8962a', red: '#b3443b', 'led-off': '#3a3d48', breadboard: '#4a4c55', hole: '#14161d', blue: '#4a7bc8', 'pcb-green': '#2f6a3c', 'pcb-purple': '#4f3a75', yellow: '#a8861a' },
};
/** Theme tokens: CSS custom property each one reads. */
const THEME_TOKENS: Record<string, string> = { ink: '--border', text: '--text', muted: '--muted', paper: '--surface', canvas: '--canvas', accent: '--accent', 'accent-alt': '--accent-alt', 'font-ui': '--font-ui', 'font-display': '--font-display', 'font-mono': '--font-mono' };
const BANDS = ['#26262e', '#7a4a1d', '#c8453c', '#e07b22', '#e8c330', '#3b8f4a', '#2f63b5', '#7c4bb0', '#8a8a8a', '#f2f2f2'];

/** Colour bands of a resistance: two digits and a multiplier (gold ×0.1, silver ×0.01). */
export function bands(ohms: number): [string, string, string] {
  const e = Math.floor(Math.log10(Math.max(ohms, 0.1)) + 1e-9) - 1;
  const digits = Math.round(ohms / 10 ** e);
  const [d1, d2] = digits >= 100 ? [1, 0] : [Math.floor(digits / 10), digits % 10]; // rounding up to the next decade
  const m = digits >= 100 ? e + 1 : e;
  return [BANDS[d1], BANDS[d2], m >= 0 ? BANDS[Math.min(m, 9)] : m === -1 ? '#c9a227' : '#a8a8a8'];
}

const escape = (s: string) => s.replace(/[<>&"]/g, (c) => `&#${c.charCodeAt(0)};`);

/** The part's artwork with every `{token}` filled for the current theme; unknown tokens stay visible as magenta. */
export function paint(src: string, part: Part): string {
  const css = getComputedStyle(document.documentElement);
  const mode = document.documentElement.dataset.mode === 'dark' ? 'dark' : 'light';
  const def = partDef(part.kind);
  const ohms = part.params?.ohms ?? def?.model.params.ohms ?? 0;
  const [band1, band2, band3] = bands(ohms);
  const params = { ...def?.model.params, ...part.params };
  const on = (params.on ?? 0) > 0.5;
  const values: Record<string, string> = {
    ...MATERIALS[mode],
    color: def?.visual.color ?? '#ff3b30',
    band1,
    band2,
    band3,
    id: escape(part.id),
    mpn: escape(def?.mpn?.[0] ?? ''),
    on: on ? '1' : '0',
    off: on ? '0' : '1',
    knob: String(270 * (params.pos ?? 0.5) - 135),
    ...Object.fromEntries(Object.entries(params).map(([k, v]) => [`p-${k}`, String(v)])),
  };
  const filled = src.replace(/\{([a-z0-9_=-]+)\}/g, (_, k: string) => {
    if (k in values) return values[k];
    const eq = /^p-([a-z0-9_]+)=(\d+)$/.exec(k); // `1` when the param rounds to the number, for `opacity`
    if (eq) return Math.round(params[eq[1]] ?? 0) === +eq[2] ? '1' : '0';
    const v = THEME_TOKENS[k] && css.getPropertyValue(THEME_TOKENS[k]).trim();
    return v ? escape(v) : '#ff00ff';
  });
  return uprightText(filled, !!part.flip, (((part.rot ?? 0) % 360) + 360) % 360 === 180);
}

const SWAP: Record<string, string> = { start: 'end', end: 'start' };

/**
 * The canvas mirrors and turns the whole texture (`placement`); undo that for each label, about its own
 * centre, so text never reads mirrored or upside down. A quarter turn is left alone: sideways text reads.
 */
export function uprightText(svg: string, flip: boolean, upsideDown: boolean): string {
  if (!flip && !upsideDown) return svg;
  const doc = new DOMParser().parseFromString(svg, 'image/svg+xml');
  // Mirror + half turn is a vertical flip; either one alone also swaps which side the text grows from.
  const t = flip && upsideDown ? 'scale(1,-1)' : flip ? 'scale(-1,1)' : 'rotate(180)';
  for (const el of doc.querySelectorAll('text')) {
    const attr = (k: string) => el.closest(`[${k}]`)?.getAttribute(k) ?? '';
    const x = +(el.getAttribute('x') ?? 0);
    const y = +(el.getAttribute('y') ?? 0) - 0.35 * (parseFloat(attr('font-size')) || 6.5); // baseline → middle of the glyphs
    el.setAttribute('transform', `translate(${x} ${y}) ${t} translate(${-x} ${-y}) ${el.getAttribute('transform') ?? ''}`.trim());
    const anchor = attr('text-anchor') || 'start';
    if (!(flip && upsideDown) && SWAP[anchor]) el.setAttribute('text-anchor', SWAP[anchor]);
  }
  return new XMLSerializer().serializeToString(doc);
}

const cache = new WeakMap<PartDef, PartLayout | null>();

/** A layout read from the part's SVG: size from its viewBox, pins from `pin-<id>`, glows from `led` / `led-<suffix>`, the live screen's window from `screen`. */
export function svgLayout(def: PartDef): PartLayout | null {
  if (cache.has(def)) return cache.get(def)!;
  const src = def.visual.art || (def.visual.svg && SOURCES[def.visual.svg]);
  let layout: PartLayout | null = null;
  if (src) {
    const doc = new DOMParser().parseFromString(src.replace(/\{[a-z0-9_=-]+\}/g, 'none'), 'image/svg+xml');
    const [, , w, h] = (doc.documentElement.getAttribute('viewBox') ?? '0 0 0 0').split(/\s+/).map(Number);
    const at = (el: Element): [number, number] => [+(el.getAttribute('cx') ?? 0), +(el.getAttribute('cy') ?? 0)];
    const pins = Object.fromEntries([...doc.querySelectorAll('[id^="pin-"]')].map((el) => [el.id.slice(4), at(el)]));
    const leds = [...doc.querySelectorAll('[id="led"], [id^="led-"]')].map((el) => {
      const suffix = el.id.slice(4);
      return { key: (p: Part) => (suffix ? `${p.id}.${suffix}` : p.id), at: at(el), r: +(el.getAttribute('r') ?? 6), color: el.getAttribute('data-glow') ?? undefined };
    });
    const sc = doc.getElementById('screen');
    const num = (a: string) => +(sc?.getAttribute(a) ?? 0);
    // The screen's contents come from the Canvas2D layout of the same name (layoutOf joins them).
    const screen = sc ? { at: [num('x'), num('y')] as [number, number], w: num('width'), h: num('height'), px: [1, 1] as [number, number], draw() {} } : undefined;
    layout = { w, h, pins, leds, screen, draw() {}, svg: (part) => paint(src, part) };
  }
  cache.set(def, layout);
  return layout;
}
