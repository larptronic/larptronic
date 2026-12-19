// GPU circuit canvas (ADR-009): three.js orthographic scene; per-frame state (LED glow,
// diagnostics outline) changes material uniforms only, never the DOM.
import * as THREE from 'three';
import type { Project, RunReport } from '../backend/types';
import type { Live } from '../parts';
import { modelOf, partDef } from '../library';
import { layoutOf } from '../parts';

export interface ViewCallbacks {
  select(id: string | null): void;
  moved(id: string, x: number, y: number): void;
  wire(a: string, b: string): void;
  press(id: string, down: boolean): void;
  isRunning(): boolean;
}

type Hit = { kind: 'pin'; ref: string } | { kind: 'part'; id: string } | null;

interface PartNode {
  group: THREE.Group;
  outline: THREE.LineLoop;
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
  private rubber = new THREE.Line(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xffffff }));
  private center = new THREE.Vector2(330, 140);
  private zoom = 1.2;
  private dirty = true;
  private drag: { mode: 'part' | 'pan' | 'wire' | 'press'; id?: string; ref?: string; sx: number; sy: number; ox: number; oy: number; moved: boolean } | null = null;
  private selected: string | null = null;
  private ro: ResizeObserver;
  private raf = 0;
  private frame: RunReport | null = null;
  private theme = { selection: '#5ac8fa', accent: '#5ac8fa', error: '#ff453a', warning: '#ffa500', wires: ['#ff9f0a', '#30d158', '#64d2ff'] };

  constructor(private canvas: HTMLCanvasElement, private cb: ViewCallbacks) {
    // Transparent canvas: the dotted bench grid behind it is themed with CSS.
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
    this.renderer.setPixelRatio(window.devicePixelRatio);
    this.readTheme();
    this.scene.add(this.wires, this.rubber);
    this.rubber.visible = false;
    this.ro = new ResizeObserver(() => this.invalidate());
    this.ro.observe(canvas);
    canvas.addEventListener('pointerdown', this.onDown);
    canvas.addEventListener('pointermove', this.onMove);
    canvas.addEventListener('pointerup', this.onUp);
    canvas.addEventListener('wheel', this.onWheel, { passive: false });
    const loop = () => {
      this.raf = requestAnimationFrame(loop);
      if (this.dirty) this.render();
    };
    loop();
  }

  dispose() {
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
      wires: [1, 2, 3, 4, 5, 6].map((i) => v(`--wire-${i}`, '#888888')),
    };
    (this.rubber.material as THREE.LineBasicMaterial).color.set(this.theme.selection);
  }

  /** Re-reads the CSS theme tokens; parts are rebuilt so their label ink follows the palette. */
  setTheme() {
    this.readTheme();
    if (this.project) this.setProject(this.project, this.selected);
    this.invalidate();
  }

  setProject(p: Project, selected: string | null) {
    this.project = p;
    this.selected = selected;
    for (const n of this.nodes.values()) this.scene.remove(n.group);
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
      (n.outline.material as THREE.LineBasicMaterial).color.set(0x000000);
      n.outline.visible = false;
    }
    for (const d of [...r.diagnostics].reverse()) {
      const n = this.nodes.get(d.entity.split('.')[0]);
      if (!n) continue;
      n.outline.visible = true;
      (n.outline.material as THREE.LineBasicMaterial).color.set(d.severity === 'error' ? this.theme.error : this.theme.warning);
    }
    this.markSelection();
    this.invalidate();
  }

  private markSelection() {
    const n = this.selected && this.nodes.get(this.selected);
    if (n && !n.outline.visible) {
      n.outline.visible = true;
      (n.outline.material as THREE.LineBasicMaterial).color.set(this.theme.selection);
    }
  }

  private buildPart(part: Part0): PartNode {
    const layout = layoutOf(part.kind)!;
    const group = new THREE.Group();
    group.position.set(part.x, -part.y, 0);
    const scale = 3; // rasterize above screen resolution so zoomed-in text stays crisp
    const c = document.createElement('canvas');
    c.width = layout.w * scale;
    c.height = layout.h * scale;
    const ctx = c.getContext('2d')!;
    ctx.scale(scale, scale);
    layout.draw(ctx, part);
    const tex = new THREE.CanvasTexture(c);
    tex.colorSpace = THREE.SRGBColorSpace;
    const body = new THREE.Mesh(new THREE.PlaneGeometry(layout.w, layout.h), new THREE.MeshBasicMaterial({ map: tex, transparent: true }));
    body.position.set(layout.w / 2, -layout.h / 2, 0);
    group.add(body);
    const glows = (layout.leds ?? []).map((l) => {
      const mat = new THREE.MeshBasicMaterial({ color: l.color ?? partDef(part.kind)?.visual.color ?? '#fff', transparent: true, opacity: 0, blending: THREE.AdditiveBlending });
      const m = new THREE.Mesh(new THREE.CircleGeometry(l.r * 1.6, 32), mat);
      m.position.set(l.at[0], -l.at[1], 0.1);
      group.add(m);
      return { key: l.key(part), mat };
    });
    const o = 3;
    const pts = [[-o, o], [layout.w + o, o], [layout.w + o, -layout.h - o], [-o, -layout.h - o]].map(([x, y]) => new THREE.Vector3(x, y, 0.2));
    const outline = new THREE.LineLoop(new THREE.BufferGeometry().setFromPoints(pts), new THREE.LineBasicMaterial({ color: 0 }));
    outline.visible = false;
    group.add(outline);
    let pressed: THREE.Mesh | undefined;
    if (modelOf(part.kind) === 'button') {
      pressed = new THREE.Mesh(new THREE.CircleGeometry(10, 24), new THREE.MeshBasicMaterial({ color: this.theme.accent, transparent: true, opacity: 0.6 }));
      pressed.position.set(22, -22, 0.1);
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
      const m = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ map: tex }));
      m.position.set(at[0] + w / 2, -at[1] - h / 2, 0.05);
      group.add(m);
      screen = { tex, paint: (d) => draw(sctx, d), last: '' };
    }
    return { group, outline, glows, pressed, screen };
  }

  private pinWorld(ref: string): [number, number] | null {
    const [id, pin] = ref.split('.');
    const part = this.project?.parts.find((p) => p.id === id);
    const at = part && layoutOf(part.kind)?.pins[pin];
    if (!part || !at) return null;
    const n = this.nodes.get(id)!;
    return [n.group.position.x + at[0], n.group.position.y - at[1]];
  }

  private rebuildWires() {
    this.wires.clear();
    const colors = this.theme.wires.map((c) => new THREE.Color(c));
    this.project?.wires.forEach((w, i) => {
      const a = this.pinWorld(w.a);
      const b = this.pinWorld(w.b);
      if (!a || !b) return;
      // Orthogonal route with one elbow.
      const pts = [new THREE.Vector3(a[0], a[1], 0.3), new THREE.Vector3(b[0], a[1], 0.3), new THREE.Vector3(b[0], b[1], 0.3)];
      this.wires.add(new THREE.Line(new THREE.BufferGeometry().setFromPoints(pts), new THREE.LineBasicMaterial({ color: colors[i % colors.length] })));
    });
  }

  private toWorld(ev: PointerEvent | WheelEvent): [number, number] {
    const r = this.canvas.getBoundingClientRect();
    return [this.center.x + (ev.clientX - r.left - r.width / 2) / this.zoom, -this.center.y - (ev.clientY - r.top - r.height / 2) / this.zoom];
  }

  private hit(wx: number, wy: number): Hit {
    if (!this.project) return null;
    for (const part of [...this.project.parts].reverse()) {
      for (const pin of Object.keys(layoutOf(part.kind)!.pins)) {
        const p = this.pinWorld(`${part.id}.${pin}`)!;
        if (Math.hypot(p[0] - wx, p[1] - wy) <= PIN_HIT / Math.min(this.zoom, 1.5)) return { kind: 'pin', ref: `${part.id}.${pin}` };
      }
    }
    for (const part of [...this.project.parts].reverse()) {
      const l = layoutOf(part.kind)!;
      if (wx >= part.x && wx <= part.x + l.w && -wy >= part.y && -wy <= part.y + l.h) return { kind: 'part', id: part.id };
    }
    return null;
  }

  private onDown = (ev: PointerEvent) => {
    this.canvas.setPointerCapture(ev.pointerId);
    const [wx, wy] = this.toWorld(ev);
    const h = this.hit(wx, wy);
    const base = { sx: ev.clientX, sy: ev.clientY, moved: false };
    if (h?.kind === 'pin') {
      this.drag = { mode: 'wire', ref: h.ref, ...base, ox: 0, oy: 0 };
    } else if (h?.kind === 'part') {
      const part = this.project!.parts.find((p) => p.id === h.id)!;
      this.selected = h.id;
      this.cb.select(h.id);
      if (['button', 'switch', 'spdt'].includes(modelOf(part.kind)!) && this.cb.isRunning()) {
        this.drag = { mode: 'press', id: h.id, ...base, ox: 0, oy: 0 };
        const pressed = this.nodes.get(h.id)!.pressed;
        if (pressed) pressed.visible = true;
        this.cb.press(h.id, true);
      } else {
        this.drag = { mode: 'part', id: h.id, ...base, ox: part.x, oy: part.y };
      }
    } else {
      this.selected = null;
      this.cb.select(null);
      this.drag = { mode: 'pan', ...base, ox: this.center.x, oy: this.center.y };
    }
    this.invalidate();
  };

  private onMove = (ev: PointerEvent) => {
    const d = this.drag;
    if (!d) {
      const h = this.hit(...this.toWorld(ev));
      this.canvas.style.cursor = h?.kind === 'pin' ? 'crosshair' : h ? 'pointer' : 'default';
      return;
    }
    const dx = (ev.clientX - d.sx) / this.zoom;
    const dy = (ev.clientY - d.sy) / this.zoom;
    d.moved ||= Math.hypot(dx, dy) > 2;
    if (d.mode === 'pan') {
      this.center.set(d.ox - dx, d.oy - dy);
    } else if (d.mode === 'part' && d.moved) {
      // Local preview only; one command is sent on release.
      this.nodes.get(d.id!)!.group.position.set(Math.round(d.ox + dx), -Math.round(d.oy + dy), 0);
      const part = this.project!.parts.find((p) => p.id === d.id)!;
      const saved = { x: part.x, y: part.y };
      Object.assign(part, { x: Math.round(d.ox + dx), y: Math.round(d.oy + dy) });
      this.rebuildWires();
      Object.assign(part, saved);
    } else if (d.mode === 'wire') {
      const a = this.pinWorld(d.ref!)!;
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
    if (!d) return;
    if (d.mode === 'part' && d.moved) {
      this.cb.moved(d.id!, Math.round(d.ox + (ev.clientX - d.sx) / this.zoom), Math.round(d.oy + (ev.clientY - d.sy) / this.zoom));
    } else if (d.mode === 'wire') {
      const h = this.hit(...this.toWorld(ev));
      if (h?.kind === 'pin' && h.ref !== d.ref) this.cb.wire(d.ref!, h.ref);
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
