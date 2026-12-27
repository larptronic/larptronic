// 3D bench (§6.6): the project's rigid bodies at the poses the core reports, or the bodies of
// a regenerated CAD timeline. Perspective camera with orbit controls; renders on demand
// (camera moves, new poses), y up, metres. The flat layout is the same scene seen from above
// through an orthographic camera: drag a body to place it, shift+click two points to measure.
import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import type { CadResult, Mech, MechReport } from '../backend/types';

const COLORS = [0x3b82f6, 0xf59e0b, 0x10b981, 0xef4444, 0x8b5cf6, 0x14b8a6];
/** Flat layout: half the view's height at zoom 1, in m. */
const TOP_HALF = 0.15;
const mm = (m: number) => (m * 1000).toFixed(1);

export class BenchView {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(40, 1, 0.005, 20);
  private controls: OrbitControls;
  private bodies = new Map<string, THREE.Mesh>();
  private ro: ResizeObserver;
  private frame = 0;
  private selected: string | null = null;
  private down: [number, number] | null = null;
  private grid: THREE.GridHelper | null = null;
  // Flat layout: camera and pan/zoom controls looking down y, screen up = −z.
  private ortho = new THREE.OrthographicCamera(-1, 1, 1, -1, 0.001, 20);
  private topControls: OrbitControls;
  private top = false;
  private drag: { id: string; group: string[]; from: THREE.Vector3; plane: THREE.Plane; starts: THREE.Vector3[]; d: [number, number] } | null = null;
  private marks: THREE.Vector3[] = [];
  private ruler: THREE.Line | null = null;

  /** `pick` gets the id of a body clicked (not dragged to orbit), or null for empty space. In
   *  the flat layout, `group(id)` names the bodies that move with `id`, `moved` gets a drag's
   *  snapped offset (m, along x and z) and `info` a readout (position while dragging, a
   *  measured distance; null clears it). */
  constructor(
    private canvas: HTMLCanvasElement,
    pick: (id: string | null) => void = () => {},
    private layout: { group: (id: string) => string[]; moved: (id: string, dx: number, dz: number) => void; info: (text: string | null) => void } = {
      group: (id) => [id],
      moved: () => {},
      info: () => {},
    },
  ) {
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true });
    this.renderer.setPixelRatio(window.devicePixelRatio);
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0x30343a, 1.6));
    const sun = new THREE.DirectionalLight(0xffffff, 1.4);
    sun.position.set(0.4, 0.8, 0.5);
    this.scene.add(sun);
    this.setTheme();
    this.camera.position.set(0.22, 0.2, 0.38);
    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.target.set(0.06, 0.07, 0);
    this.controls.addEventListener('change', () => this.invalidate());
    this.ro = new ResizeObserver(() => this.invalidate());
    this.ro.observe(canvas);
    this.controls.update();
    this.ortho.up.set(0, 0, -1);
    this.ortho.position.set(0, 5, 0);
    this.topControls = new OrbitControls(this.ortho, canvas);
    this.topControls.enableRotate = false;
    this.topControls.enabled = false;
    this.topControls.addEventListener('change', () => this.invalidate());
    canvas.addEventListener('pointerdown', (e) => {
      this.down = [e.clientX, e.clientY];
      if (!this.top || e.shiftKey) return;
      const hit = this.cast(e).intersectObjects([...this.bodies.values()])[0];
      const id = hit && [...this.bodies].find(([, m]) => m === hit.object)?.[0];
      if (!hit || !id) return;
      const group = this.layout.group(id).filter((g) => this.bodies.has(g));
      const plane = new THREE.Plane(new THREE.Vector3(0, 1, 0), -hit.point.y);
      this.drag = { id, group, from: hit.point.clone(), plane, starts: group.map((g) => this.bodies.get(g)!.position.clone()), d: [0, 0] };
      this.topControls.enabled = false;
      canvas.setPointerCapture(e.pointerId);
    });
    canvas.addEventListener('pointermove', (e) => {
      const g = this.drag;
      const p = g && this.cast(e).ray.intersectPlane(g.plane, new THREE.Vector3());
      if (!g || !p) return;
      // Snapped to 1 mm.
      g.d = [Math.round((p.x - g.from.x) * 1000) / 1000, Math.round((p.z - g.from.z) * 1000) / 1000];
      g.group.forEach((id, i) => this.bodies.get(id)!.position.copy(g.starts[i]).add(new THREE.Vector3(g.d[0], 0, g.d[1])));
      const at = this.bodies.get(g.id)!.position;
      this.layout.info(`${g.id}: x ${mm(at.x)}, z ${mm(at.z)} mm`);
      this.invalidate();
    });
    canvas.addEventListener('pointerup', (e) => {
      const d = this.down;
      this.down = null;
      const g = this.drag;
      if (g) {
        this.drag = null;
        this.topControls.enabled = this.top;
        if (g.d[0] || g.d[1]) return this.layout.moved(g.id, g.d[0], g.d[1]);
      }
      if (!d || Math.hypot(e.clientX - d[0], e.clientY - d[1]) > 4) return;
      const ray = this.cast(e);
      const hit = ray.intersectObjects([...this.bodies.values()])[0];
      if (this.top && e.shiftKey) {
        const p = hit?.point ?? ray.ray.intersectPlane(new THREE.Plane(new THREE.Vector3(0, 1, 0), 0), new THREE.Vector3());
        if (p) this.measure(p);
        return;
      }
      pick([...this.bodies].find(([, m]) => m === hit?.object)?.[0] ?? null);
    });
  }

  private cast(e: PointerEvent) {
    const r = this.canvas.getBoundingClientRect();
    const ray = new THREE.Raycaster();
    ray.setFromCamera(new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1), this.top ? this.ortho : this.camera);
    return ray;
  }

  /** Two marks make a ruler and a distance; a third starts over. */
  private measure(p: THREE.Vector3) {
    if (this.marks.length === 2) this.clearRuler();
    this.marks.push(p.clone());
    if (this.marks.length === 2) {
      const [a, b] = this.marks;
      // Drawn over the bodies (no depth test), as a plan's dimension line.
      const geo = new THREE.BufferGeometry().setFromPoints([a, b]);
      this.ruler = new THREE.Line(geo, new THREE.LineBasicMaterial({ color: 0xef4444, depthTest: false }));
      this.ruler.renderOrder = 1;
      this.scene.add(this.ruler);
      const dx = b.x - a.x, dz = b.z - a.z;
      this.layout.info(`${mm(Math.hypot(dx, dz))} mm (Δx ${mm(dx)}, Δz ${mm(dz)})`);
    } else this.layout.info('shift+click the second point');
    this.invalidate();
  }

  private clearRuler() {
    this.marks = [];
    if (!this.ruler) return;
    this.scene.remove(this.ruler);
    this.ruler.geometry.dispose();
    (this.ruler.material as THREE.Material).dispose();
    this.ruler = null;
  }

  /** Switches between the 3D view and the flat layout seen from above. */
  setTop(on: boolean) {
    this.top = on;
    this.controls.enabled = !on;
    this.topControls.enabled = on;
    this.clearRuler();
    this.layout.info(null);
    if (on) {
      const box = new THREE.Box3();
      this.bodies.forEach((m) => box.expandByObject(m));
      const c = box.isEmpty() ? this.controls.target.clone() : box.getCenter(new THREE.Vector3());
      const size = box.isEmpty() ? new THREE.Vector3(0.2, 0, 0.2) : box.getSize(new THREE.Vector3());
      this.topControls.target.set(c.x, 0, c.z);
      this.ortho.position.set(c.x, 5, c.z);
      this.ortho.zoom = TOP_HALF / (Math.max(size.x, size.z, 0.04) * 0.75);
      this.ortho.updateProjectionMatrix();
      this.topControls.update();
    }
    this.invalidate();
  }

  /** Follows the active CSS theme for background and grid colors. */
  setTheme() {
    const css = getComputedStyle(document.documentElement);
    const v = (name: string, fallback: string) => css.getPropertyValue(name).trim() || fallback;
    this.scene.background = new THREE.Color(v('--canvas', '#14171c'));
    if (this.grid) {
      this.scene.remove(this.grid);
      this.grid.geometry.dispose();
      (Array.isArray(this.grid.material) ? this.grid.material : [this.grid.material]).forEach((m) => m.dispose());
    }
    this.grid = new THREE.GridHelper(0.6, 60, v('--muted', '#4a5260'), v('--grid-dot', '#262b33')); // 1 cm squares
    this.scene.add(this.grid);
    this.invalidate();
  }

  /** Highlights body `id` (none for null). */
  select(id: string | null) {
    this.selected = id;
    for (const [b, m] of this.bodies) (m.material as THREE.MeshStandardMaterial).emissive.setHex(b === id ? 0x555555 : 0);
    this.invalidate();
  }

  /** Rebuilds the bodies from the project's definitions, at their start poses. */
  setMech(mech: Mech | undefined) {
    const ids = [...this.bodies.keys()].join();
    this.clear();
    mech?.bodies.forEach((b, i) => {
      const s = b.shape;
      const geo =
        'box' in s
          ? new THREE.BoxGeometry(...s.box)
          : 'cylinder' in s
            ? cylinder(s.cylinder.radius, s.cylinder.height, s.cylinder.axis ?? 'y')
            : 'mesh' in s
              ? meshGeometry(s.mesh.positions, s.mesh.indices)
              : new THREE.SphereGeometry(s.ball.radius, 24, 16);
      // A body with a set reflectance shows it as a grey level (a black line on white card).
      const grey = b.reflectance === undefined ? undefined : new THREE.Color().setScalar(b.reflectance);
      const mat = new THREE.MeshStandardMaterial({ color: grey ?? (b.fixed ? 0x6b7280 : COLORS[i % COLORS.length]), roughness: 0.6 });
      const mesh = new THREE.Mesh(geo, mat);
      mesh.position.set(...b.pos);
      if (b.rot_deg) mesh.rotation.set(...(b.rot_deg.map(THREE.MathUtils.degToRad) as [number, number, number]));
      this.scene.add(mesh);
      this.bodies.set(b.id, mesh);
    });
    // The discs a drone's propellers sweep, riding on their bodies; clicks pass through.
    mech?.drone?.rotors.forEach((r) => {
      const body = this.bodies.get(r.body);
      if (!body) return;
      const disc = new THREE.Mesh(
        new THREE.CylinderGeometry(r.prop_m / 2, r.prop_m / 2, 0.001, 48),
        new THREE.MeshStandardMaterial({ color: r.cw ? 0x3b82f6 : 0xf59e0b, transparent: true, opacity: 0.35, depthWrite: false }),
      );
      disc.raycast = () => {};
      disc.position.set(...r.pos);
      this.scene.add(disc);
      body.attach(disc);
    });
    // A placement edit keeps the view where it is; a new bench is framed.
    if (ids !== mech?.bodies.map((b) => b.id).join()) this.frameAll(0.1);
    else this.select(this.selected);
  }

  /** Shows a CAD result's bodies, from mm with z up to the bench's metres with y up. */
  setCad(cad: CadResult | undefined) {
    this.clear();
    cad?.bodies.forEach((b, i) => {
      const geo = new THREE.BufferGeometry();
      geo.setAttribute('position', new THREE.Float32BufferAttribute(b.positions, 3));
      geo.setIndex(b.indices);
      geo.scale(0.001, 0.001, 0.001).rotateX(-Math.PI / 2);
      geo.computeVertexNormals();
      const mesh = new THREE.Mesh(geo, new THREE.MeshStandardMaterial({ color: COLORS[i % COLORS.length], roughness: 0.5 }));
      this.scene.add(mesh);
      this.bodies.set(b.name, mesh);
    });
    this.frameAll(0.01);
  }

  private clear() {
    for (const m of this.bodies.values()) {
      this.scene.remove(m);
      // With a rotor's disc, if it carries one.
      m.traverse((o) => {
        (o as THREE.Mesh).geometry.dispose();
        ((o as THREE.Mesh).material as THREE.Material).dispose();
      });
    }
    this.bodies.clear();
  }

  /** Frames every body, as if at least `minRadius` m across. */
  private frameAll(minRadius: number) {
    this.select(this.selected);
    // Frame the start poses, looking from the same side as before.
    const box = new THREE.Box3();
    this.bodies.forEach((m) => box.expandByObject(m));
    if (!box.isEmpty()) {
      const c = box.getCenter(new THREE.Vector3());
      const r = Math.max(box.getSize(new THREE.Vector3()).length() / 2, minRadius);
      this.controls.target.copy(c);
      this.camera.position.copy(c).add(new THREE.Vector3(0.16, 0.13, 0.38).setLength(r * 3.5));
      this.controls.update();
    }
    this.invalidate();
  }

  setPoses(r: MechReport | undefined) {
    if (!r) return;
    for (const [id, p] of Object.entries(r.bodies)) {
      const m = this.bodies.get(id);
      m?.position.set(...p.pos);
      m?.quaternion.set(...p.quat);
    }
    this.invalidate();
  }

  private invalidate() {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      const { clientWidth: w, clientHeight: h } = this.canvas;
      if (!w || !h) return;
      this.renderer.setSize(w, h, false);
      this.camera.aspect = w / h;
      this.camera.updateProjectionMatrix();
      Object.assign(this.ortho, { left: (-TOP_HALF * w) / h, right: (TOP_HALF * w) / h, top: TOP_HALF, bottom: -TOP_HALF });
      this.ortho.updateProjectionMatrix();
      this.renderer.render(this.scene, this.top ? this.ortho : this.camera);
    });
  }

  dispose() {
    cancelAnimationFrame(this.frame);
    this.ro.disconnect();
    this.controls.dispose();
    this.topControls.dispose();
    this.clearRuler();
    this.clear();
    this.grid?.geometry.dispose();
    this.renderer.dispose();
  }
}

/** A triangle mesh (a CAD part's), in m. */
function meshGeometry(positions: number[], indices: number[]) {
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
  geo.setIndex(indices);
  geo.computeVertexNormals();
  return geo;
}

/** A cylinder along `axis` (three.js builds them along y). */
function cylinder(radius: number, height: number, axis: 'x' | 'y' | 'z') {
  const g = new THREE.CylinderGeometry(radius, radius, height, 32);
  if (axis === 'x') g.rotateZ(Math.PI / 2);
  if (axis === 'z') g.rotateX(Math.PI / 2);
  return g;
}
