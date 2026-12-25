// GPU circuit canvas (ADR-009): three.js orthographic scene; per-frame state (LED glow,
// diagnostics outline) changes material uniforms only, never the DOM.
import * as THREE from 'three';
import type { Project, RunReport, Wire } from '../backend/types';
import type { Live } from '../parts';
import { modelOf, partDef } from '../library';
import { layoutOf, placement, placePt, type PartLayout } from '../parts';
import { busWires, carried, isBreadboard } from '../breadboard';
import { discGeometry, distToPath, netsOf, ribbon, route, type NetKind, type Pt } from './wires';

export interface ViewCallbacks {
  /** The selected parts (several with Shift+click or a Shift+drag rectangle). */
  select(ids: string[]): void;
  /** Parts dragged to new places: one undoable command. */
  moved(moves: { id: string; x: number; y: number }[]): void;
  wire(a: string, b: string): void;
  selectWire(id: string | null): void;
  /** Endpoints, bend points or colour changed: one undoable command. */
  updateWire(w: Wire): void;
  press(id: string, down: boolean): void;
  isRunning(): boolean;
}

type Hit =
  | { kind: 'pin'; ref: string }
  | { kind: 'part'; id: string }
  | { kind: 'wire'; id: string }
  /** Handles of the selected wire: an end, a bend point, or a segment midpoint (adds a bend). */
  | { kind: 'end'; end: 'a' | 'b' }
  | { kind: 'bend'; i: number }
  | { kind: 'mid'; i: number }
  | null;

type Drag = { mode: 'part' | 'pan' | 'wire' | 'press' | 'bend' | 'end' | 'rect'; id?: string; group?: { id: string; x: number; y: number }[]; ref?: string; sx: number; sy: number; ox: number; oy: number; moved: boolean; i?: number; pts?: Pt[]; end?: 'a' | 'b' };

const WIRE = 3.5; // ribbon width, world units
const WIRE_HIT = 6; // screen px
const GRID = 5;

interface PartNode {
  part: Part0;
  /** The plane that carries the part's artwork texture. */
  body: THREE.Mesh;
  group: THREE.Group;
  /** Rounded frame around the part: diagnostics colour it; selection also shows its corner handles. */
  outline: THREE.Group;
  ring: THREE.MeshBasicMaterial;
  handles: THREE.Group;
  glows: { key: string; mat: THREE.MeshBasicMaterial }[];
  pressed?: THREE.Mesh;
  /** Live screen texture, repainted only when the part's display content changes. */
  screen?: { tex: THREE.CanvasTexture; paint(d: Live | undefined): void; last: string };
}

const PIN_HIT = 7;

export class CircuitView {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.OrthographicCamera(0, 1, 0, -1, -10, 10);
  private project: Project | null = null;
  private nodes = new Map<string, PartNode>();
  private wires = new THREE.Group();
  private overlay = new THREE.Group();
  private selWire: string | null = null;
  private hoverNet: number | null = null;
  private nets: ReturnType<typeof netsOf> = { net: new Map(), kind: [] };
  private rubber = new THREE.Line(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xffffff }));
  private center = new THREE.Vector2(330, 140);
  private zoom = 1.2;
  /** Texture pixels per world unit: 3, or 6 once the view is zoomed past 3 screen pixels per unit. */
  private rasterLevel = 3;
  private rasterTimer = 0;
  /** Bumped by every rebuild; an off-screen redraw for an older generation is dropped. */
  private rasterGen = 0;
  private dirty = true;
  private drag: Drag | null = null;
  private selected = new Set<string>();
  /** Shift+drag selection rectangle. */
  private band = new THREE.LineLoop(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xffffff }));
  private ro: ResizeObserver;
  private raf = 0;
  private frame: RunReport | null = null;
  private theme = { selection: '#5ac8fa', accent: '#5ac8fa', error: '#ff453a', warning: '#ffa500', canvas: '#1c1c1e', ground: '#8e8e93', supply: '#ff453a', wires: ['#ff9f0a', '#30d158', '#64d2ff'] };

  constructor(private canvas: HTMLCanvasElement, private cb: ViewCallbacks) {
    // Transparent canvas: the dotted bench grid behind it is themed with CSS.
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
    this.renderer.setPixelRatio(window.devicePixelRatio);
    this.readTheme();
    this.scene.add(this.wires, this.overlay, this.rubber, this.band);
    this.rubber.visible = false;
    this.band.visible = false;
    this.ro = new ResizeObserver(() => this.invalidate());
    this.ro.observe(canvas);
    canvas.addEventListener('pointerdown', this.onDown);
    canvas.addEventListener('pointermove', this.onMove);
    canvas.addEventListener('pointerup', this.onUp);
    canvas.addEventListener('wheel', this.onWheel, { passive: false });
    canvas.addEventListener('dblclick', this.onDouble);
    const loop = () => {
      this.raf = requestAnimationFrame(loop);
      if (this.dirty) this.render();
    };
    loop();
  }

  dispose() {
    clearTimeout(this.rasterTimer);
    this.rasterGen++;
    cancelAnimationFrame(this.raf);
    this.ro.disconnect();
    this.renderer.dispose();
  }

  /** World point at the middle of the view: where new parts go. */
  viewCenter(): [number, number] {
    return [this.center.x, this.center.y];
  }

  /** Project coordinates (x right, y down) under a client point, for drag and drop. */
  screenToWorld(clientX: number, clientY: number): [number, number] {
    const r = this.canvas.getBoundingClientRect();
    return [this.center.x + (clientX - r.left - r.width / 2) / this.zoom, this.center.y + (clientY - r.top - r.height / 2) / this.zoom];
  }

  private readTheme() {
    const css = getComputedStyle(document.documentElement);
    const v = (name: string, fallback: string) => css.getPropertyValue(name).trim() || fallback;
    this.theme = {
      selection: v('--selection', '#5ac8fa'),
      accent: v('--accent', '#5ac8fa'),
      error: v('--danger', '#ff453a'),
      warning: v('--warn', '#ffa500'),
      canvas: v('--canvas', '#1c1c1e'),
      // Ground and supply keep their colours on every theme; signals take the theme's others.
      ground: v('--wire-6', '#8e8e93'),
      supply: v('--wire-5', '#ff453a'),
      // Not the accent: on themes with a red accent it would read as a supply.
      wires: [v('--wire-2', '#0090ff'), v('--wire-3', '#30a46c'), v('--wire-4', '#f76b15'), '#8e4ec6'],
    };
    (this.rubber.material as THREE.LineBasicMaterial).color.set(this.theme.selection);
    (this.band.material as THREE.LineBasicMaterial).color.set(this.theme.selection);
  }

  /** Re-reads the CSS theme tokens; parts are rebuilt so their label ink follows the palette. */
  setTheme() {
    this.readTheme();
    if (this.project) this.setProject(this.project, [...this.selected], this.selWire);
    this.invalidate();
  }

  setProject(p: Project, selected: string[], selWire: string | null = null) {
    this.rasterGen++;
    this.project = p;
    this.selected = new Set(selected);
    this.selWire = selWire;
    for (const n of this.nodes.values()) {
      this.scene.remove(n.group);
      n.group.traverse((o) => {
        if (!(o instanceof THREE.Mesh || o instanceof THREE.Line)) return;
        o.geometry.dispose();
        (o.material as THREE.MeshBasicMaterial).map?.dispose(); // part textures are large; free them with the part
        (o.material as THREE.Material).dispose();
      });
    }
    this.nodes.clear();
    for (const part of p.parts) {
      const node = this.buildPart(part);
      this.nodes.set(part.id, node);
      this.scene.add(node.group);
    }
    this.rebuildWires();
    if (this.frame) this.setFrame(this.frame); // rebuilt parts keep showing the last frame
    this.invalidate();
  }

  setFrame(r: RunReport) {
    this.frame = r;
    for (const [id, n] of this.nodes) {
      for (const g of n.glows) g.mat.opacity = Math.min(1, (r.leds_ma[g.key] ?? 0) / 12);
      const d = r.displays?.[id] ?? r.actuators?.[id];
      const key = JSON.stringify(d ?? null);
      if (n.screen && n.screen.last !== key) {
        n.screen.last = key;
        n.screen.paint(d);
        n.screen.tex.needsUpdate = true;
      }
      n.outline.visible = false;
      n.handles.visible = false;
    }
    for (const d of [...r.diagnostics].reverse()) {
      const n = this.nodes.get(d.entity.split('.')[0]);
      if (!n) continue;
      n.outline.visible = true;
      n.ring.color.set(d.severity === 'error' ? this.theme.error : this.theme.warning);
    }
    this.markSelection();
    this.invalidate();
  }

  private markSelection() {
    for (const id of this.selected) {
      const n = this.nodes.get(id);
      if (!n) continue;
      if (!n.outline.visible) n.ring.color.set(this.theme.selection); // a diagnostic keeps its colour
      n.outline.visible = n.handles.visible = true;
    }
  }

  private buildPart(part: Part0): PartNode {
    const layout = layoutOf(part.kind)!;
    const outer = new THREE.Group();
    // Breadboards lie under the parts seated in them.
    outer.position.set(part.x, -part.y, isBreadboard(part) ? -1 : 0);
    // Artwork is drawn in its own frame; the turn and mirror map it onto the bench (world y is up).
    // SVG labels and live screens are drawn counter-turned (`uprightText`), so they read after this transform.
    const group = new THREE.Group();
    const [ma, mb, mc, md, tx, ty] = placement(part).m;
    group.matrixAutoUpdate = false;
    group.matrix.set(ma, -mb, 0, tx, -mc, md, 0, -ty, 0, 0, 1, 0, 0, 0, 0, 1);
    outer.add(group);
    const { tex, ready } = this.raster(part, layout, this.rasterLevel);
    ready.then(() => this.invalidate());
    const body = new THREE.Mesh(new THREE.PlaneGeometry(layout.w, layout.h), new THREE.MeshBasicMaterial({ map: tex, transparent: true, side: THREE.DoubleSide }));
    body.position.set(layout.w / 2, -layout.h / 2, 0);
    group.add(body);
    const glows = (layout.leds ?? []).map((l) => {
      const mat = new THREE.MeshBasicMaterial({ color: l.color ?? partDef(part.kind)?.visual.color ?? '#fff', transparent: true, opacity: 0, blending: THREE.AdditiveBlending, side: THREE.DoubleSide });
      const m = new THREE.Mesh(new THREE.CircleGeometry(l.r * 1.6, 32), mat);
      m.position.set(l.at[0], -l.at[1], 0.1);
      group.add(m);
      return { key: l.key(part), mat };
    });
    const { outline, ring, handles } = this.selectionFrame(layout.w, layout.h);
    group.add(outline);
    let pressed: THREE.Mesh | undefined;
    if (modelOf(part.kind) === 'button') {
      pressed = new THREE.Mesh(new THREE.CircleGeometry(10, 24), new THREE.MeshBasicMaterial({ color: this.theme.accent, transparent: true, opacity: 0.6, side: THREE.DoubleSide }));
      pressed.position.set(22, -38, 0.1); // the cap of the button artwork
      pressed.visible = false;
      group.add(pressed);
    }
    let screen: PartNode['screen'];
    if (layout.screen) {
      const { at, w, h, px, draw } = layout.screen;
      const sc = document.createElement('canvas');
      [sc.width, sc.height] = px;
      const sctx = sc.getContext('2d')!;
      const tex = new THREE.CanvasTexture(sc);
      tex.colorSpace = THREE.SRGBColorSpace;
      tex.magFilter = THREE.NearestFilter; // OLED pixels stay square when zoomed in
      const m = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ map: tex, transparent: true, side: THREE.DoubleSide }));
      m.position.set(at[0] + w / 2, -at[1] - h / 2, 0.05);
      const upsideDown = ((((part.rot ?? 0) % 360) + 360) % 360) === 180;
      if (part.flip && upsideDown) m.scale.y = -1;
      else if (part.flip) m.scale.x = -1;
      else if (upsideDown) m.rotation.z = Math.PI;
      group.add(m);
      screen = { tex, paint: (d) => draw(sctx, d), last: '' };
    }
    return { part, body, group: outer, outline, ring, handles, glows, pressed, screen };
  }

  /** A rounded frame 4 units outside a w × h part, 2.2 units thick, with square handles on its corners. */
  private selectionFrame(w: number, h: number) {
    const [o, t, r] = [4, 2.2, 5];
    const rounded = (path: THREE.Path, x: number, y: number, rw: number, rh: number, rr: number) => {
      path.moveTo(x + rr, y);
      path.lineTo(x + rw - rr, y);
      path.quadraticCurveTo(x + rw, y, x + rw, y + rr);
      path.lineTo(x + rw, y + rh - rr);
      path.quadraticCurveTo(x + rw, y + rh, x + rw - rr, y + rh);
      path.lineTo(x + rr, y + rh);
      path.quadraticCurveTo(x, y + rh, x, y + rh - rr);
      path.lineTo(x, y + rr);
      path.quadraticCurveTo(x, y, x + rr, y);
      return path;
    };
    // World y is up: the part spans y 0 … −h.
    const shape = rounded(new THREE.Shape(), -o - t / 2, -h - o - t / 2, w + 2 * o + t, h + 2 * o + t, r + t / 2) as THREE.Shape;
    shape.holes.push(rounded(new THREE.Path(), -o + t / 2, -h - o + t / 2, w + 2 * o - t, h + 2 * o - t, r - t / 2));
    const ring = new THREE.MeshBasicMaterial({ color: this.theme.selection, side: THREE.DoubleSide });
    const outline = new THREE.Group();
    outline.add(new THREE.Mesh(new THREE.ShapeGeometry(shape, 6), ring));
    outline.position.z = 0.2;
    const handles = new THREE.Group();
    const fill = new THREE.MeshBasicMaterial({ color: this.theme.selection, side: THREE.DoubleSide });
    const hole = new THREE.MeshBasicMaterial({ color: this.theme.canvas, side: THREE.DoubleSide });
    for (const [x, y] of [[-o, o], [w + o, o], [w + o, -h - o], [-o, -h - o]]) {
      const a = new THREE.Mesh(new THREE.PlaneGeometry(7, 7), fill);
      const b = new THREE.Mesh(new THREE.PlaneGeometry(3.6, 3.6), hole);
      a.position.set(x, y, 0.01);
      b.position.set(x, y, 0.02);
      handles.add(a, b);
    }
    outline.add(handles);
    outline.visible = handles.visible = false;
    return { outline, ring, handles };
  }

  /** Draws a part's artwork at `level` texture pixels per unit; `ready` settles once its SVG is drawn. */
  private raster(part: Part0, layout: PartLayout, level: number) {
    // Rasterize above screen resolution so zoomed-in text stays crisp; big parts are capped so a texture stays ≤ 4096 px.
    const scale = Math.min(level, 4096 / Math.max(layout.w, layout.h));
    const c = document.createElement('canvas');
    c.width = layout.w * scale;
    c.height = layout.h * scale;
    const ctx = c.getContext('2d')!;
    ctx.scale(scale, scale);
    layout.draw(ctx, part);
    const tex = new THREE.CanvasTexture(c);
    tex.colorSpace = THREE.SRGBColorSpace;
    let ready = Promise.resolve();
    if (layout.svg) {
      const img = new Image();
      img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(layout.svg(part))}`;
      ready = img.decode().then(
        () => {
          ctx.drawImage(img, 0, 0, layout.w, layout.h);
          tex.needsUpdate = true;
        },
        () => {}, // an SVG that does not decode leaves the part blank, as before
      );
    }
    return { tex, ready };
  }

  /**
   * Redraws every part at a new texture resolution off screen, one part per frame so zooming stays smooth,
   * then swaps all textures in one frame: the view keeps the current sharpness until the sharper one is ready.
   */
  private async resharpen(level: number) {
    const gen = ++this.rasterGen;
    this.rasterLevel = level;
    const swaps: [THREE.MeshBasicMaterial, THREE.Texture][] = [];
    const drop = () => swaps.forEach(([, t]) => t.dispose());
    for (const n of [...this.nodes.values()]) {
      await new Promise(requestAnimationFrame);
      if (gen !== this.rasterGen) return drop();
      const { tex, ready } = this.raster(n.part, layoutOf(n.part.kind)!, level);
      await ready;
      if (gen !== this.rasterGen) {
        tex.dispose();
        return drop();
      }
      this.renderer.initTexture(tex); // upload now, not in the swap frame
      swaps.push([n.body.material as THREE.MeshBasicMaterial, tex]);
    }
    for (const [mat, tex] of swaps) {
      mat.map?.dispose();
      mat.map = tex;
    }
    this.renderer.domElement.dataset.raster = String(level); // for tests: the swap has happened
    this.invalidate();
  }

  private pinWorld(ref: string): [number, number] | null {
    const [id, pin] = ref.split('.');
    const part = this.project?.parts.find((p) => p.id === id);
    const at = part && layoutOf(part.kind)?.pins[pin];
    if (!part || !at) return null;
    const [x, y] = placePt(part, at);
    return [x, -y];
  }

  /** Colour of a wire: the user's choice, else ground/supply/signal by net. */
  wireColor(w: Wire): string {
    if (w.color) return w.color;
    const n = this.nets.net.get(w.a) ?? 0;
    const kind: NetKind = this.nets.kind[n] ?? 'signal';
    return kind === 'ground' ? this.theme.ground : kind === 'supply' ? this.theme.supply : this.theme.wires[n % this.theme.wires.length];
  }

  /** World control points a → bends → b; `pts` overrides the bends (project coordinates) while dragging. */
  private ctrl(w: Wire, pts = w.points ?? []): Pt[] | null {
    const a = this.pinWorld(w.a);
    const b = this.pinWorld(w.b);
    if (!a || !b) return null;
    return [a, ...pts.map(([x, y]): Pt => [x, -y]), b];
  }

  /** The wire's drawn path; it leaves `a` vertically when that pin sits on a top or bottom edge. */
  private path(w: Wire, ctrl: Pt[]): Pt[] {
    const [id, pin] = w.a.split('.');
    const part = this.project?.parts.find((p) => p.id === id);
    const at = part && layoutOf(part.kind)?.pins[pin];
    const l = part && placement(part);
    const q = at && placePt(part, at, l);
    const [px, py] = q ? [q[0] - part!.x, q[1] - part!.y] : [0, 0];
    const vertical = !!q && Math.min(py, l!.h - py) < Math.min(px, l!.w - px);
    return route(ctrl, vertical);
  }

  /**
   * The wire as drawn, in world coordinates: a free wire's straight segments through its
   * points, else elbows through them. `pts` (a drag preview) is always a free route.
   */
  private poly(w: Wire, pts?: Pt[]): Pt[] | null {
    const ctrl = this.ctrl(w, pts);
    return ctrl && (pts || w.free ? ctrl : this.path(w, ctrl));
  }

  /** Every corner of the drawn route, automatic elbows included, in project coordinates. */
  private corners(w: Wire): Pt[] {
    const pts = this.poly(w)!.slice(1, -1).map(([x, y]): Pt => [x, -y]);
    return pts.filter((p, i) => i === 0 || p[0] !== pts[i - 1][0] || p[1] !== pts[i - 1][1]);
  }

  /** The wire's corners with a new one at `at` (project coordinates) on the segment nearest it. */
  private withBend(w: Wire, at: Pt): { pts: Pt[]; i: number } {
    const poly = this.poly(w)!;
    const pts = this.corners(w);
    let i = 0;
    let bd = Infinity;
    for (let k = 0; k + 1 < poly.length; k++) {
      const d = distToPath(poly.slice(k, k + 2), [at[0], -at[1]]);
      if (d < bd) [i, bd] = [k, d];
    }
    i = Math.min(i, pts.length); // a duplicate corner dropped by `corners` shortens the list
    pts.splice(i, 0, at);
    return { pts, i };
  }

  private rebuildWires(drag?: { id: string; pts: Pt[] }) {
    this.wires.clear();
    this.overlay.clear();
    const all = this.project?.wires ?? [];
    const wires = all.filter((w) => !w.contact); // seated pins are shown by the part sitting in its hole
    this.nets = netsOf([...all, ...busWires(this.project?.parts ?? [])]);
    const mesh = (g: THREE.BufferGeometry, color: string, opacity = 1) => new THREE.Mesh(g, new THREE.MeshBasicMaterial({ color, transparent: opacity < 1, opacity, side: THREE.DoubleSide }));
    const lit = (ref: string) => this.hoverNet !== null && this.nets.net.get(ref) === this.hoverNet;
    for (const w of wires) {
      const path = this.poly(w, drag?.id === w.id ? drag.pts : undefined);
      if (!path) continue;
      const on = w.id === this.selWire || lit(w.a);
      // Dim the other nets while one is highlighted, so it reads at a glance.
      const dim = this.hoverNet !== null && !lit(w.a) && w.id !== this.selWire;
      if (on) this.wires.add(mesh(ribbon(path, WIRE + 6, 0.28), this.theme.selection, 0.45));
      this.wires.add(mesh(ribbon(path, WIRE + 2, 0.29), this.theme.canvas, dim ? 0.4 : 1));
      this.wires.add(mesh(ribbon(path, WIRE, 0.3), this.wireColor(w), dim ? 0.4 : 1));
    }
    // A dot on every wired pin; a bigger one where several wires meet.
    const count = new Map<string, number>();
    for (const w of wires) for (const p of [w.a, w.b]) count.set(p, (count.get(p) ?? 0) + 1);
    for (const [ref, n] of count) {
      const at = this.pinWorld(ref);
      const w = wires.find((x) => x.a === ref || x.b === ref)!;
      if (!at) continue;
      const r = n > 1 ? 4.5 : 3;
      if (lit(ref)) this.overlay.add(mesh(discGeometry(at[0], at[1], r + 3.5, 0.31), this.theme.selection, 0.6));
      this.overlay.add(mesh(discGeometry(at[0], at[1], r + 1, 0.32), this.theme.canvas));
      this.overlay.add(mesh(discGeometry(at[0], at[1], r, 0.33), this.wireColor(w)));
    }
    // Handles on the selected wire: its ends, its bends, and a midpoint on each leg to add a bend.
    const sel = wires.find((w) => w.id === this.selWire);
    const ctrl = sel && this.poly(sel, drag?.id === sel.id ? drag.pts : undefined);
    if (ctrl) {
      const ring = (p: Pt, r: number, color: string) => {
        this.overlay.add(mesh(discGeometry(p[0], p[1], r + 1.5, 0.5), this.theme.canvas));
        this.overlay.add(mesh(discGeometry(p[0], p[1], r, 0.51), color));
      };
      ring(ctrl[0], 5, this.theme.selection);
      ring(ctrl[ctrl.length - 1], 5, this.theme.selection);
      ctrl.slice(1, -1).forEach((p) => ring(p, 4, this.theme.accent));
      this.mids(ctrl).forEach((p) => ring(p, 2.5, this.theme.selection));
    }
  }

  /** Midpoints of the drawn segments, where dragging inserts a bend. */
  private mids(ctrl: Pt[]): Pt[] {
    return ctrl.slice(1).map((q, i): Pt => [(ctrl[i][0] + q[0]) / 2, (ctrl[i][1] + q[1]) / 2]);
  }

  private toWorld(ev: PointerEvent | WheelEvent): [number, number] {
    const r = this.canvas.getBoundingClientRect();
    return [this.center.x + (ev.clientX - r.left - r.width / 2) / this.zoom, -this.center.y - (ev.clientY - r.top - r.height / 2) / this.zoom];
  }

  private hit(wx: number, wy: number): Hit {
    if (!this.project) return null;
    const tol = WIRE_HIT / this.zoom;
    const sel = this.project.wires.find((w) => w.id === this.selWire);
    const ctrl = sel && this.poly(sel);
    if (ctrl) {
      const near = (p: Pt) => Math.hypot(p[0] - wx, p[1] - wy) <= tol;
      if (near(ctrl[0])) return { kind: 'end', end: 'a' };
      if (near(ctrl[ctrl.length - 1])) return { kind: 'end', end: 'b' };
      const bend = ctrl.slice(1, -1).findIndex(near);
      if (bend >= 0) return { kind: 'bend', i: bend };
      const mid = this.mids(ctrl).findIndex(near);
      if (mid >= 0) return { kind: 'mid', i: mid };
    }
    // Topmost first, breadboards under everything: a part's pin or body beats the holes beneath it.
    const parts = [...this.project.parts].reverse();
    for (const part of [...parts.filter((p) => !isBreadboard(p)), ...parts.filter(isBreadboard)]) {
      const l = layoutOf(part.kind)!;
      const pl = placement(part);
      for (const [pin, at] of Object.entries(l.pins)) {
        const [px, py] = placePt(part, at, pl);
        if (Math.hypot(px - wx, -py - wy) <= PIN_HIT / Math.min(this.zoom, 1.5)) return { kind: 'pin', ref: `${part.id}.${pin}` };
      }
      if (wx >= part.x && wx <= part.x + pl.w && -wy >= part.y && -wy <= part.y + pl.h) return { kind: 'part', id: part.id };
    }
    // Inside a part the part wins (buttons stay pressable where a wire crosses them);
    // wires are picked along their legs outside parts. The last drawn wins.
    for (const w of [...this.project.wires].reverse()) {
      if (w.contact) continue;
      const c = this.poly(w);
      if (c && distToPath(c, [wx, wy]) <= tol) return { kind: 'wire', id: w.id };
    }
    return null;
  }

  private setSelection(ids: string[]) {
    this.selected = new Set(ids);
    this.cb.select(ids);
  }

  private selectWire(id: string | null) {
    if (id !== this.selWire) {
      this.selWire = id;
      this.cb.selectWire(id);
      this.rebuildWires();
    }
  }

  private onDown = (ev: PointerEvent) => {
    this.canvas.setPointerCapture(ev.pointerId);
    const [wx, wy] = this.toWorld(ev);
    const h = this.hit(wx, wy);
    const base = { sx: ev.clientX, sy: ev.clientY, moved: false, ox: 0, oy: 0 };
    const sel = this.project?.wires.find((w) => w.id === this.selWire);
    if (h?.kind === 'end') {
      this.drag = { mode: 'end', end: h.end, ...base };
    } else if (h?.kind === 'bend' || h?.kind === 'mid') {
      const pts = this.corners(sel!); // automatic elbows become real corners once touched
      if (h.kind === 'mid') pts.splice(h.i, 0, [wx, -wy]); // the new bend starts under the pointer
      this.drag = { mode: 'bend', i: h.i, pts, ...base, ox: pts[h.i][0], oy: pts[h.i][1] };
    } else if (h?.kind === 'pin') {
      this.drag = { mode: 'wire', ref: h.ref, ...base };
    } else if (h?.kind === 'wire') {
      this.setSelection([]);
      this.selectWire(h.id);
      // Pressing anywhere on a wire and dragging pulls a new bend out of it; a plain click only selects.
      const { pts, i } = this.withBend(this.project!.wires.find((w) => w.id === h.id)!, [wx, -wy]);
      this.drag = { mode: 'bend', i, pts, ...base, ox: wx, oy: -wy };
    } else if (h?.kind === 'part' && ev.shiftKey) {
      this.selectWire(null);
      const ids = new Set(this.selected);
      if (!ids.delete(h.id)) ids.add(h.id);
      this.setSelection([...ids]);
    } else if (h?.kind === 'part') {
      const part = this.project!.parts.find((p) => p.id === h.id)!;
      this.selectWire(null);
      if (!this.selected.has(h.id)) this.setSelection([h.id]);
      if (['button', 'switch', 'spdt'].includes(modelOf(part.kind)!) && this.cb.isRunning()) {
        this.drag = { mode: 'press', id: h.id, ...base };
        const pressed = this.nodes.get(h.id)!.pressed;
        if (pressed) pressed.visible = true;
        this.cb.press(h.id, true);
      } else {
        // The whole selection moves together, with the parts seated in any breadboard among it.
        const ids = carried(this.project!, [...this.selected]);
        const group = this.project!.parts.filter((p) => ids.has(p.id)).map((p) => ({ id: p.id, x: p.x, y: p.y }));
        this.drag = { mode: 'part', id: h.id, group, ...base, ox: part.x, oy: part.y };
      }
    } else if (ev.shiftKey) {
      this.selectWire(null);
      this.drag = { mode: 'rect', ...base, ox: wx, oy: wy };
    } else {
      this.setSelection([]);
      this.selectWire(null);
      this.drag = { mode: 'pan', ...base, ox: this.center.x, oy: this.center.y };
    }
    this.invalidate();
  };

  /** Double-clicking a corner removes it: its neighbours are then joined by one straight segment. */
  private onDouble = (ev: MouseEvent) => {
    const h = this.hit(...this.toWorld(ev as PointerEvent));
    const sel = this.project?.wires.find((w) => w.id === this.selWire);
    if (h?.kind === 'bend' && sel) this.cb.updateWire({ ...sel, points: this.corners(sel).filter((_, i) => i !== h.i), free: true });
    // Double-clicking a wire (or a leg's midpoint dot) puts a bend right there.
    const [wx, wy] = this.toWorld(ev as PointerEvent);
    const w = h?.kind === 'wire' ? this.project?.wires.find((x) => x.id === h.id) : h?.kind === 'mid' ? sel : undefined;
    if (w) this.cb.updateWire({ ...w, points: this.withBend(w, [Math.round(wx / GRID) * GRID, Math.round(-wy / GRID) * GRID]).pts, free: true });
  };

  private onMove = (ev: PointerEvent) => {
    const d = this.drag;
    if (!d) {
      const h = this.hit(...this.toWorld(ev));
      this.canvas.style.cursor = h?.kind === 'pin' ? 'crosshair' : h?.kind === 'bend' || h?.kind === 'mid' || h?.kind === 'end' ? 'move' : h ? 'pointer' : 'default';
      const w = h?.kind === 'wire' ? this.project!.wires.find((x) => x.id === h.id) : undefined;
      const net = h?.kind === 'pin' ? this.nets.net.get(h.ref) : w ? this.nets.net.get(w.a) : undefined;
      if ((net ?? null) !== this.hoverNet) {
        this.hoverNet = net ?? null;
        this.rebuildWires();
        this.invalidate();
      }
      return;
    }
    const dx = (ev.clientX - d.sx) / this.zoom;
    const dy = (ev.clientY - d.sy) / this.zoom;
    d.moved ||= Math.hypot(dx, dy) > 2;
    if (d.mode === 'pan') {
      this.center.set(d.ox - dx, d.oy - dy);
    } else if (d.mode === 'part' && d.moved) {
      // Local preview only; one command is sent on release.
      const parts = this.project!.parts;
      const saved = parts.map((p) => ({ x: p.x, y: p.y }));
      for (const g of d.group!) {
        const part = parts.find((p) => p.id === g.id)!;
        Object.assign(part, { x: Math.round(g.x + dx), y: Math.round(g.y + dy) });
        const n = this.nodes.get(g.id)!.group.position;
        n.set(part.x, -part.y, n.z);
      }
      this.rebuildWires();
      parts.forEach((p, i) => Object.assign(p, saved[i]));
    } else if (d.mode === 'rect') {
      const [wx, wy] = this.toWorld(ev);
      const pts = [[d.ox, d.oy], [wx, d.oy], [wx, wy], [d.ox, wy]].map(([x, y]) => new THREE.Vector3(x, y, 0.6));
      this.band.geometry.setFromPoints(pts);
      this.band.visible = true;
    } else if (d.mode === 'bend') {
      // A corner snaps level with its neighbours (so segments run straight), else to the grid.
      const ctrl = this.ctrl(this.project!.wires.find((w) => w.id === this.selWire)!, d.pts)!;
      const near = [ctrl[d.i!], ctrl[d.i! + 2]].map(([x, y]): Pt => [x, -y]);
      const snap = (v: number, axis: 0 | 1) => near.find((n) => Math.abs(n[axis] - v) < GRID)?.[axis] ?? Math.round(v / GRID) * GRID;
      d.pts![d.i!] = [snap(d.ox + dx, 0), snap(d.oy + dy, 1)];
      this.rebuildWires({ id: this.selWire!, pts: d.pts! });
    } else if (d.mode === 'wire' || d.mode === 'end') {
      const sel = this.project!.wires.find((w) => w.id === this.selWire);
      const from = d.mode === 'wire' ? d.ref! : d.end === 'a' ? sel!.b : sel!.a;
      const a = this.pinWorld(from)!;
      const [wx, wy] = this.toWorld(ev);
      this.rubber.geometry.setFromPoints([new THREE.Vector3(a[0], a[1], 0.4), new THREE.Vector3(wx, wy, 0.4)]);
      this.rubber.visible = true;
    }
    this.invalidate();
  };

  private onUp = (ev: PointerEvent) => {
    const d = this.drag;
    this.drag = null;
    this.rubber.visible = false;
    this.band.visible = false;
    if (!d) return;
    const sel = this.project?.wires.find((w) => w.id === this.selWire);
    if (d.mode === 'part' && d.moved) {
      const [dx, dy] = [(ev.clientX - d.sx) / this.zoom, (ev.clientY - d.sy) / this.zoom];
      this.cb.moved(d.group!.map((g) => ({ id: g.id, x: Math.round(g.x + dx), y: Math.round(g.y + dy) })));
    } else if (d.mode === 'rect') {
      // Every part the rectangle touches joins the selection.
      const [wx, wy] = this.toWorld(ev);
      const [x0, x1, y0, y1] = [Math.min(d.ox, wx), Math.max(d.ox, wx), -Math.max(d.oy, wy), -Math.min(d.oy, wy)];
      const hit = this.project!.parts.filter((p) => {
        const l = placement(p);
        return p.x <= x1 && p.x + l.w >= x0 && p.y <= y1 && p.y + l.h >= y0;
      });
      this.setSelection([...new Set([...this.selected, ...hit.map((p) => p.id)])]);
    } else if (d.mode === 'part' && d.group!.length > 1) {
      this.setSelection([d.id!]); // a click (no drag) on one of several selected parts picks it alone
    } else if (d.mode === 'wire') {
      const h = this.hit(...this.toWorld(ev));
      if (h?.kind === 'pin' && h.ref !== d.ref) this.cb.wire(d.ref!, h.ref);
    } else if (d.mode === 'end' && sel) {
      const h = this.hit(...this.toWorld(ev));
      const other = d.end === 'a' ? sel.b : sel.a;
      if (h?.kind === 'pin' && h.ref !== other && h.ref !== sel[d.end!]) this.cb.updateWire({ ...sel, [d.end!]: h.ref });
    } else if (d.mode === 'bend' && sel) {
      if (d.moved) this.cb.updateWire({ ...sel, points: d.pts!, free: true });
      else this.rebuildWires(); // a click on a midpoint adds nothing
    } else if (d.mode === 'press') {
      const pressed = this.nodes.get(d.id!)!.pressed;
      if (pressed) pressed.visible = false;
      this.cb.press(d.id!, false);
    }
    this.invalidate();
  };

  private onWheel = (ev: WheelEvent) => {
    ev.preventDefault();
    this.zoom = Math.min(6, Math.max(0.3, this.zoom * Math.exp(-ev.deltaY * 0.001)));
    this.invalidate();
    // Once the zoom settles, redraw the parts at a texture resolution that matches it.
    clearTimeout(this.rasterTimer);
    this.rasterTimer = window.setTimeout(() => {
      const level = this.zoom * window.devicePixelRatio > 3 ? 6 : 3;
      if (level !== this.rasterLevel) void this.resharpen(level);
    }, 250);
  };

  private invalidate() {
    this.dirty = true;
  }

  private render() {
    this.dirty = false;
    const w = this.canvas.clientWidth;
    const h = this.canvas.clientHeight;
    const dpr = window.devicePixelRatio;
    if (this.canvas.width !== Math.floor(w * dpr) || this.canvas.height !== Math.floor(h * dpr)) this.renderer.setSize(w, h, false);
    const hw = w / 2 / this.zoom;
    const hh = h / 2 / this.zoom;
    Object.assign(this.camera, { left: this.center.x - hw, right: this.center.x + hw, top: -this.center.y + hh, bottom: -this.center.y - hh });
    this.camera.updateProjectionMatrix();
    this.renderer.render(this.scene, this.camera);
  }
}

type Part0 = Project['parts'][number];
