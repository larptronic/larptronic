// 3D bench (§6.6): the project's rigid bodies at the poses the core reports, or the bodies of
// a regenerated CAD timeline. Perspective camera with orbit controls; renders on demand
// (camera moves, new poses), y up, metres.
import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import type { CadResult, Mech, MechReport } from '../backend/types';

const COLORS = [0x3b82f6, 0xf59e0b, 0x10b981, 0xef4444, 0x8b5cf6, 0x14b8a6];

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

  /** `pick` gets the id of a body clicked (not dragged to orbit), or null for empty space. */
  constructor(
    private canvas: HTMLCanvasElement,
    pick: (id: string | null) => void = () => {},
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
    canvas.addEventListener('pointerdown', (e) => (this.down = [e.clientX, e.clientY]));
    canvas.addEventListener('pointerup', (e) => {
      const d = this.down;
      this.down = null;
      if (!d || Math.hypot(e.clientX - d[0], e.clientY - d[1]) > 4) return;
      const r = canvas.getBoundingClientRect();
      const ray = new THREE.Raycaster();
      ray.setFromCamera(new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1), this.camera);
      const hit = ray.intersectObjects([...this.bodies.values()])[0]?.object;
      pick([...this.bodies].find(([, m]) => m === hit)?.[0] ?? null);
    });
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
    this.frameAll(0.1);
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
      m.geometry.dispose();
      (m.material as THREE.Material).dispose();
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
      this.renderer.render(this.scene, this.camera);
    });
  }

  dispose() {
    cancelAnimationFrame(this.frame);
    this.ro.disconnect();
    this.controls.dispose();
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
