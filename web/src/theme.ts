// Themes: built-in palettes (light and dark), fonts, accent overrides and user-uploaded JSON.
// The whole UI and both canvas views read these tokens from CSS custom properties on :root.
import { setCanvasInk } from './parts';

export type ThemeMode = 'light' | 'dark';

export interface ThemeColors {
  bg: string;
  panel: string;
  panelAlt: string;
  surface: string;
  border: string;
  text: string;
  muted: string;
  accent: string;
  accentAlt: string;
  ok: string;
  warn: string;
  danger: string;
  canvas: string;
  grid: string;
  codeBg: string;
  codeText: string;
}

export interface ThemeFonts {
  ui: string;
  display: string;
  mono: string;
}

export interface Theme {
  id: string;
  name: string;
  mode: ThemeMode;
  colors: ThemeColors;
  fonts: ThemeFonts;
}

const SANS = '"Avenir Next", "Segoe UI", "Helvetica Neue", Arial, sans-serif';
const DISPLAY = '"Bahnschrift", "DIN Alternate", "Avenir Next", "Segoe UI", sans-serif';
const MONO = '"JetBrains Mono", "SFMono-Regular", Menlo, Consolas, monospace';

const fonts = (ui = SANS, display = DISPLAY, mono = MONO): ThemeFonts => ({ ui, display, mono });

export const THEMES: Theme[] = [
  {
    id: 'default',
    name: 'Default (larptronic)',
    mode: 'light',
    colors: {
      bg: '#f3ecd8',
      panel: '#f6f0df',
      panelAlt: '#ebe3cc',
      surface: '#fbf7ea',
      border: '#191923',
      text: '#191923',
      muted: '#615e52',
      accent: '#ac1f25',
      accentAlt: '#24479e',
      ok: '#2e7d4f',
      warn: '#a66b00',
      danger: '#b3261e',
      canvas: '#f5efdd',
      grid: '#cbc0a2',
      codeBg: '#ede5cf',
      codeText: '#191923',
    },
    fonts: fonts(),
  },
  {
    id: 'default-dark',
    name: 'Default Dark (larptronic)',
    mode: 'dark',
    colors: {
      bg: '#12141c',
      panel: '#171a24',
      panelAlt: '#1f2331',
      surface: '#1c2030',
      border: '#424a63',
      text: '#ece5d3',
      muted: '#9d998d',
      accent: '#e45a60',
      accentAlt: '#7aa2f7',
      ok: '#5cc489',
      warn: '#e6b85c',
      danger: '#ff6b6b',
      canvas: '#0f1119',
      grid: '#2a3045',
      codeBg: '#0c0e15',
      codeText: '#e8e3d6',
    },
    fonts: fonts(),
  },
  {
    id: 'dracula',
    name: 'Dracula',
    mode: 'dark',
    colors: {
      bg: '#282a36',
      panel: '#21222c',
      panelAlt: '#2f313f',
      surface: '#343746',
      border: '#6272a4',
      text: '#f8f8f2',
      muted: '#a4add4',
      accent: '#bd93f9',
      accentAlt: '#ff79c6',
      ok: '#50fa7b',
      warn: '#f1fa8c',
      danger: '#ff5555',
      canvas: '#232530',
      grid: '#3d4152',
      codeBg: '#191a21',
      codeText: '#f8f8f2',
    },
    fonts: fonts(),
  },
  {
    id: 'nord',
    name: 'Nord',
    mode: 'dark',
    colors: {
      bg: '#2e3440',
      panel: '#292e39',
      panelAlt: '#353c4a',
      surface: '#3b4252',
      border: '#7b88a1',
      text: '#eceff4',
      muted: '#a3b0c7',
      accent: '#88c0d0',
      accentAlt: '#81a1c1',
      ok: '#a3be8c',
      warn: '#ebcb8b',
      danger: '#bf616a',
      canvas: '#272c36',
      grid: '#434c5e',
      codeBg: '#242933',
      codeText: '#eceff4',
    },
    fonts: fonts(),
  },
  {
    id: 'tokyo-night',
    name: 'Tokyo Night',
    mode: 'dark',
    colors: {
      bg: '#1a1b26',
      panel: '#16161e',
      panelAlt: '#1f2335',
      surface: '#24283b',
      border: '#414868',
      text: '#c0caf5',
      muted: '#8a93b8',
      accent: '#7aa2f7',
      accentAlt: '#bb9af7',
      ok: '#9ece6a',
      warn: '#e0af68',
      danger: '#f7768e',
      canvas: '#161720',
      grid: '#2b3048',
      codeBg: '#13141c',
      codeText: '#c0caf5',
    },
    fonts: fonts(),
  },
  {
    id: 'catppuccin-mocha',
    name: 'Catppuccin Mocha',
    mode: 'dark',
    colors: {
      bg: '#1e1e2e',
      panel: '#181825',
      panelAlt: '#262738',
      surface: '#313244',
      border: '#585b70',
      text: '#cdd6f4',
      muted: '#a6adce',
      accent: '#cba6f7',
      accentAlt: '#89b4fa',
      ok: '#a6e3a1',
      warn: '#f9e2af',
      danger: '#f38ba8',
      canvas: '#181825',
      grid: '#313244',
      codeBg: '#11111b',
      codeText: '#cdd6f4',
    },
    fonts: fonts(),
  },
  {
    id: 'gruvbox-dark',
    name: 'Gruvbox Dark',
    mode: 'dark',
    colors: {
      bg: '#282828',
      panel: '#1d2021',
      panelAlt: '#32302f',
      surface: '#3c3836',
      border: '#7c6f64',
      text: '#ebdbb2',
      muted: '#bdae93',
      accent: '#fe8019',
      accentAlt: '#fabd2f',
      ok: '#b8bb26',
      warn: '#fabd2f',
      danger: '#fb4934',
      canvas: '#222221',
      grid: '#3c3836',
      codeBg: '#1b1b1a',
      codeText: '#ebdbb2',
    },
    fonts: fonts(),
  },
  {
    id: 'one-dark',
    name: 'One Dark',
    mode: 'dark',
    colors: {
      bg: '#282c34',
      panel: '#21252b',
      panelAlt: '#2c313a',
      surface: '#333842',
      border: '#5c6370',
      text: '#abb2bf',
      muted: '#8b93a1',
      accent: '#61afef',
      accentAlt: '#c678dd',
      ok: '#98c379',
      warn: '#e5c07b',
      danger: '#e06c75',
      canvas: '#23272e',
      grid: '#3b4048',
      codeBg: '#1b1f24',
      codeText: '#abb2bf',
    },
    fonts: fonts(),
  },
  {
    id: 'monokai',
    name: 'Monokai',
    mode: 'dark',
    colors: {
      bg: '#272822',
      panel: '#1e1f1c',
      panelAlt: '#33342c',
      surface: '#3e3d32',
      border: '#75715e',
      text: '#f8f8f2',
      muted: '#b6b29c',
      accent: '#a6e22e',
      accentAlt: '#f92672',
      ok: '#a6e22e',
      warn: '#e6db74',
      danger: '#f92672',
      canvas: '#20211c',
      grid: '#3e3d32',
      codeBg: '#1a1b17',
      codeText: '#f8f8f2',
    },
    fonts: fonts(),
  },
  {
    id: 'rose-pine',
    name: 'Rosé Pine',
    mode: 'dark',
    colors: {
      bg: '#191724',
      panel: '#1f1d2e',
      panelAlt: '#26233a',
      surface: '#2a2740',
      border: '#6e6a86',
      text: '#e0def4',
      muted: '#a6a1c4',
      accent: '#c4a7e7',
      accentAlt: '#ebbcba',
      ok: '#9ccfd8',
      warn: '#f6c177',
      danger: '#eb6f92',
      canvas: '#151320',
      grid: '#2a2740',
      codeBg: '#13111c',
      codeText: '#e0def4',
    },
    fonts: fonts(),
  },
  {
    id: 'solarized-light',
    name: 'Solarized Light',
    mode: 'light',
    colors: {
      bg: '#fdf6e3',
      panel: '#f4edda',
      panelAlt: '#eee8d5',
      surface: '#fffbf0',
      border: '#586e75',
      text: '#33474d',
      muted: '#657b83',
      accent: '#268bd2',
      accentAlt: '#d33682',
      ok: '#859900',
      warn: '#b58900',
      danger: '#dc322f',
      canvas: '#faf3e0',
      grid: '#d8cfb8',
      codeBg: '#eee8d5',
      codeText: '#33474d',
    },
    fonts: fonts(),
  },
  {
    id: 'catppuccin-latte',
    name: 'Catppuccin Latte',
    mode: 'light',
    colors: {
      bg: '#eff1f5',
      panel: '#e6e9ef',
      panelAlt: '#dce0e8',
      surface: '#f7f8fb',
      border: '#6c6f85',
      text: '#4c4f69',
      muted: '#5c5f77',
      accent: '#8839ef',
      accentAlt: '#1e66f5',
      ok: '#40a02b',
      warn: '#df8e1d',
      danger: '#d20f39',
      canvas: '#e9ecf2',
      grid: '#c5cad8',
      codeBg: '#dce0e8',
      codeText: '#4c4f69',
    },
    fonts: fonts(),
  },
];

export const ACCENT_PRESETS: { name: string; value: string }[] = [
  { name: 'Crimson', value: '#c0392b' },
  { name: 'Amber', value: '#d98c1f' },
  { name: 'Forest', value: '#2e8b57' },
  { name: 'Cobalt', value: '#2f6fdf' },
  { name: 'Violet', value: '#8b5cf6' },
  { name: 'Magenta', value: '#d6409f' },
  { name: 'Teal', value: '#14a3a3' },
  { name: 'Coral', value: '#e86a5a' },
  { name: 'Lime', value: '#7cb518' },
];

export type ThemeChoice = 'auto' | 'custom' | string;

export interface ThemePref {
  choice: ThemeChoice;
  accent?: string;
}

const PREF_KEY = 'larptronic.theme';
const CUSTOM_KEY = 'larptronic.theme.custom';

const COLOR_KEYS: (keyof ThemeColors)[] = [
  'bg', 'panel', 'panelAlt', 'surface', 'border', 'text', 'muted', 'accent', 'accentAlt',
  'ok', 'warn', 'danger', 'canvas', 'grid', 'codeBg', 'codeText',
];

const builtin = (id: string) => THEMES.find((t) => t.id === id) ?? THEMES[0];

/** The theme that a choice resolves to; `auto` follows the operating system preference. */
export function resolveTheme(choice: ThemeChoice, custom: Theme | null, systemDark: boolean): Theme {
  if (choice === 'custom' && custom) return custom;
  if (choice === 'auto') return builtin(systemDark ? 'default-dark' : 'default');
  return THEMES.find((t) => t.id === choice) ?? builtin(systemDark ? 'default-dark' : 'default');
}

export function loadThemePref(): ThemePref {
  try {
    const raw = JSON.parse(localStorage.getItem(PREF_KEY) ?? '{}') as Partial<ThemePref>;
    return { choice: typeof raw.choice === 'string' ? raw.choice : 'auto', accent: typeof raw.accent === 'string' ? raw.accent : undefined };
  } catch {
    return { choice: 'auto' };
  }
}

export function saveThemePref(pref: ThemePref) {
  try {
    localStorage.setItem(PREF_KEY, JSON.stringify(pref));
  } catch {
    // storage unavailable: the choice still applies for this session
  }
}

export function loadCustomTheme(): Theme | null {
  try {
    const text = localStorage.getItem(CUSTOM_KEY);
    return text ? parseTheme(text) : null;
  } catch {
    return null;
  }
}

export function saveCustomTheme(theme: Theme) {
  try {
    localStorage.setItem(CUSTOM_KEY, JSON.stringify({ name: theme.name, mode: theme.mode, colors: theme.colors, fonts: theme.fonts }));
  } catch {
    // storage unavailable: the theme still applies for this session
  }
}

const unsafe = /[;{}<>]|url\s*\(|expression\s*\(|@import/i;

function safeColor(v: unknown): v is string {
  if (typeof v !== 'string') return false;
  const s = v.trim();
  if (!s || s.length > 120 || unsafe.test(s)) return false;
  return typeof CSS === 'undefined' || CSS.supports('color', s);
}

function safeFont(v: unknown): v is string {
  return typeof v === 'string' && v.trim().length > 0 && v.length <= 200 && !unsafe.test(v) && !/[\\]/.test(v);
}

/** Parses and validates a theme file, merging missing tokens with the default theme for its mode. */
export function parseTheme(text: string): Theme {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    throw new Error('Theme file is not valid JSON.');
  }
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Theme file must be a JSON object.');
  const obj = raw as Record<string, unknown>;
  const name = typeof obj.name === 'string' ? obj.name.trim() : '';
  if (!name) throw new Error('Theme needs a non-empty "name".');
  if (name.length > 80) throw new Error('Theme "name" is too long (80 characters max).');
  if (obj.mode !== undefined && obj.mode !== 'light' && obj.mode !== 'dark') throw new Error('Theme "mode" must be "light" or "dark".');
  const mode: ThemeMode = obj.mode === 'light' ? 'light' : 'dark';
  const base = builtin(mode === 'light' ? 'default' : 'default-dark');
  const colors: ThemeColors = { ...base.colors };
  let applied = 0;
  if (obj.colors !== undefined) {
    if (!obj.colors || typeof obj.colors !== 'object' || Array.isArray(obj.colors)) throw new Error('Theme "colors" must be an object.');
    for (const [key, value] of Object.entries(obj.colors as Record<string, unknown>)) {
      if (!COLOR_KEYS.includes(key as keyof ThemeColors)) continue;
      if (!safeColor(value)) throw new Error(`colors.${key} is not a valid CSS color.`);
      colors[key as keyof ThemeColors] = value.trim();
      applied++;
    }
  }
  const themeFonts: ThemeFonts = { ...base.fonts };
  if (obj.fonts !== undefined) {
    if (!obj.fonts || typeof obj.fonts !== 'object' || Array.isArray(obj.fonts)) throw new Error('Theme "fonts" must be an object.');
    for (const key of ['ui', 'display', 'mono'] as const) {
      const value = (obj.fonts as Record<string, unknown>)[key];
      if (value === undefined) continue;
      if (!safeFont(value)) throw new Error(`fonts.${key} is not a valid font family.`);
      themeFonts[key] = value.trim();
      applied++;
    }
  }
  if (!applied) throw new Error('Theme needs a "colors" and/or "fonts" object with at least one token.');
  return { id: 'custom', name, mode, colors, fonts: themeFonts };
}

function rgb(color: string): [number, number, number] {
  const ctx = document.createElement('canvas').getContext('2d')!;
  ctx.fillStyle = '#010203';
  ctx.fillStyle = color;
  const s = ctx.fillStyle;
  if (s.startsWith('#')) {
    const n = parseInt(s.slice(1), 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  const m = s.match(/rgba?\(([^)]+)\)/);
  const p = (m?.[1] ?? '0,0,0').split(/[,\s/]+/).map(Number);
  return [p[0] || 0, p[1] || 0, p[2] || 0];
}

function luminance(color: string): number {
  const [r, g, b] = rgb(color).map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** Dark or light ink that stays readable on top of `color`. */
export function onColor(color: string): string {
  return luminance(color) > 0.36 ? '#14141c' : '#fffdf6';
}

const CSS_VARS: Record<keyof ThemeColors, string> = {
  bg: '--bg',
  panel: '--panel',
  panelAlt: '--panel-alt',
  surface: '--surface',
  border: '--border',
  text: '--text',
  muted: '--muted',
  accent: '--accent',
  accentAlt: '--accent-alt',
  ok: '--ok',
  warn: '--warn',
  danger: '--danger',
  canvas: '--canvas',
  grid: '--grid-dot',
  codeBg: '--code-bg',
  codeText: '--code-text',
};

function setMeta(name: string) {
  let meta = document.querySelector<HTMLMetaElement>(`meta[name="${name}"]`);
  if (!meta) {
    meta = document.createElement('meta');
    meta.name = name;
    document.head.appendChild(meta);
  }
  return meta;
}

/** Applies a theme (and optional accent override) to the document. */
export function applyTheme(theme: Theme, accent?: string) {
  const root = document.documentElement;
  for (const key of COLOR_KEYS) root.style.setProperty(CSS_VARS[key], theme.colors[key]);
  root.style.setProperty('--font-ui', theme.fonts.ui);
  root.style.setProperty('--font-display', theme.fonts.display);
  root.style.setProperty('--font-mono', theme.fonts.mono);
  const acc = accent ?? theme.colors.accent;
  root.style.setProperty('--accent', acc);
  root.style.setProperty('--on-accent', onColor(acc));
  root.style.setProperty('--on-accent-alt', onColor(theme.colors.accentAlt));
  root.style.setProperty('--on-warn', onColor(theme.colors.warn));
  root.style.setProperty('--selection', theme.colors.accentAlt);
  const wires = [acc, theme.colors.accentAlt, theme.colors.ok, theme.colors.warn, theme.colors.danger, theme.colors.muted];
  wires.forEach((c, i) => root.style.setProperty(`--wire-${i + 1}`, c));
  root.style.colorScheme = theme.mode;
  root.dataset.theme = theme.id;
  root.dataset.mode = theme.mode;
  setMeta('theme-color').content = theme.colors.bg;
  setCanvasInk(theme.colors.text);
}

export const systemDarkQuery = () => window.matchMedia('(prefers-color-scheme: dark)');
