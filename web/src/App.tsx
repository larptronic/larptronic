import { useEffect, useRef, useState } from 'react';
import { createBackend, type SimBackend } from './backend/api';
import type { Command, Project, RunReport } from './backend/types';
import { ADDABLE, LAYOUTS } from './parts';
import { CircuitView } from './render/CircuitView';

const BASE = import.meta.env.BASE_URL;
const PARAM_LABELS: Record<string, string> = { ohms: 'Resistance (Ω)', watts: 'Power rating (W)', vf: 'Forward voltage (V)', if_ref: 'Reference current (A)', n: 'Ideality', rs: 'Series R (Ω)', if_max: 'Max current (A)', pos: 'Position (0–1)' };
const DEFAULTS: Record<string, Record<string, number>> = { resistor: { ohms: 220, watts: 0.25 }, led: { vf: 2, if_ref: 0.02, n: 2, rs: 5, if_max: 0.03 }, pot: { ohms: 10000, pos: 0.5 } };

async function fetchOk(url: string) {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: ${r.status}`);
  return r;
}

export function App() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const viewRef = useRef<CircuitView | null>(null);
  const [backend, setBackend] = useState<SimBackend | null>(null);
  const [examples, setExamples] = useState<string[]>([]);
  const [example, setExample] = useState('button');
  const [project, setProject] = useState<Project | null>(null);
  const [report, setReport] = useState<RunReport | null>(null);
  const [sketch, setSketch] = useState('');
  const [running, setRunning] = useState(false);
  const [speed, setSpeed] = useState(1);
  const [selected, setSelected] = useState<string | null>(null);
  const [tab, setTab] = useState<'serial' | 'sketch'>('serial');
  const [error, setError] = useState('');
  const runningRef = useRef(running);
  runningRef.current = running;

  useEffect(() => {
    createBackend().then((b) => {
      b.onFrame(setReport);
      b.onError(setError);
      if ('onCompilerProgress' in b) (b as { onCompilerProgress: (f: number) => void }).onCompilerProgress = setProgress;
      setBackend(b);
    });
    fetchOk(`${BASE}examples/index.json`).then((r) => r.json()).then(setExamples, (e) => setError(String(e)));
  }, []);

  const apply = (p: Promise<Project>) => p.then(setProject, (e: Error) => setError(e.message));
  const exec = (cmd: Command) => backend && apply(backend.execute(cmd));

  useEffect(() => {
    if (!backend) return;
    (async () => {
      const dir = `${BASE}examples/${example}/`;
      const p: Project = await (await fetchOk(`${dir}project.json`)).json();
      const firmware: Record<string, Uint8Array> = {};
      let src = '';
      for (const part of p.parts.filter((x) => x.kind === 'uno')) {
        const r = await fetch(`${dir}${part.id}.wasm`);
        if (r.ok) firmware[part.id] = new Uint8Array(await r.arrayBuffer());
        const s = await fetch(`${dir}${part.id}.ino`);
        if (s.ok) src += await s.text();
      }
      setSketch(src);
      setSelected(null);
      setError('');
      await apply(backend.load(p, firmware));
    })().catch((e) => setError(String(e)));
  }, [backend, example]);

  useEffect(() => {
    if (!canvasRef.current || !backend) return;
    const view = new CircuitView(canvasRef.current, {
      select: setSelected,
      moved: (id, x, y) => exec({ cmd: 'movePart', id, x, y }),
      wire: (a, b) => exec({ cmd: 'addWire', wire: { id: `w${Date.now().toString(36)}`, a, b } }),
      press: (id, down) => backend.inject(id, { action: down ? 'press' : 'release' }),
      isRunning: () => runningRef.current,
    });
    viewRef.current = view;
    return () => view.dispose();
  }, [backend]);

  useEffect(() => {
    if (project) viewRef.current?.setProject(structuredClone(project), selected);
  }, [project, selected]);
  useEffect(() => {
    if (report) viewRef.current?.setFrame(report);
  }, [report]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!backend || (e.target as HTMLElement).tagName === 'INPUT') return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') apply(e.shiftKey ? backend.redo() : backend.undo());
      if ((e.key === 'Delete' || e.key === 'Backspace') && selected) {
        exec({ cmd: 'removePart', id: selected });
        setSelected(null);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  const toggleRun = () => {
    if (!backend) return;
    if (running) backend.pause();
    else backend.play();
    setRunning(!running);
  };

  const addPart = (kind: string) => {
    if (!project) return;
    let n = 1;
    while (project.parts.some((p) => p.id === `${kind}${n}`)) n++;
    exec({ cmd: 'addPart', part: { id: `${kind}${n}`, kind, x: 380 + n * 10, y: 60 + n * 10 } });
  };

  const [building, setBuilding] = useState(false);
  const [progress, setProgress] = useState(1);
  const build = async () => {
    const board = project?.parts.find((p) => p.kind === 'uno');
    if (!backend?.compile || !board) return;
    setBuilding(true);
    try {
      backend.setFirmware(board.id, await backend.compile(sketch));
      setError('');
      setTab('serial');
    } catch (e) {
      setError(String(e));
    } finally {
      setBuilding(false);
    }
  };

  const sel = project?.parts.find((p) => p.id === selected);
  const serial = report ? Object.entries(report.serial).map(([b, t]) => (Object.keys(report.serial).length > 1 ? `[${b}] ` : '') + t).join('') : '';

  return (
    <div className="app">
      <header>
        <strong>Workbench</strong>
        <select value={example} onChange={(e) => setExample(e.target.value)} aria-label="Example">
          {examples.map((x) => (
            <option key={x}>{x}</option>
          ))}
        </select>
        <button onClick={toggleRun} aria-label={running ? 'Pause' : 'Run'}>{running ? '⏸ Pause' : '▶ Run'}</button>
        <button onClick={() => backend?.reset()}>⟲ Reset</button>
        <label>
          Speed
          <select value={speed} onChange={(e) => (setSpeed(+e.target.value), backend?.setSpeed(+e.target.value))}>
            {[0.1, 0.5, 1, 2, 10].map((s) => (
              <option key={s} value={s}>{s}×</option>
            ))}
          </select>
        </label>
        <span className="sep" />
        <button onClick={() => backend && apply(backend.undo())} title="Undo (Ctrl+Z)">↶</button>
        <button onClick={() => backend && apply(backend.redo())} title="Redo (Ctrl+Shift+Z)">↷</button>
        <span className="sep" />
        {ADDABLE.map((k) => (
          <button key={k} onClick={() => addPart(k)}>+ {k}</button>
        ))}
      </header>
      <main>
        <canvas ref={canvasRef} className="viewport" data-testid="circuit" />
        <aside>
          {error && <div className="error" role="alert" onClick={() => setError('')}>{error}</div>}
          <section>
            <h3>Diagnostics</h3>
            {!report?.diagnostics.length && <p className="muted">No problems found.</p>}
            <ul className="diags" data-testid="diagnostics">
              {report?.diagnostics.map((d) => (
                <li key={d.code + d.entity} className={d.severity} onClick={() => setSelected(d.entity.split('.')[0])}>
                  <b>{d.code}</b> <code>{d.entity}</code>
                  <div>{d.message}</div>
                </li>
              ))}
            </ul>
          </section>
          {sel && (
            <section>
              <h3>{sel.id} <span className="muted">({sel.kind})</span></h3>
              {Object.entries({ ...DEFAULTS[sel.kind], ...sel.params }).map(([k, v]) => (
                <label key={k} className="field">
                  {PARAM_LABELS[k] ?? k}
                  <input
                    type="number"
                    step="any"
                    defaultValue={v}
                    key={`${sel.id}.${k}.${v}`}
                    onBlur={(e) => +e.target.value !== v && exec({ cmd: 'setParam', part: sel.id, key: k, value: +e.target.value })}
                  />
                </label>
              ))}
              {sel.kind === 'pot' && (
                <label className="field">
                  Turn knob (live)
                  <input type="range" min={0} max={1} step={0.01} defaultValue={sel.params?.pos ?? 0.5} onChange={(e) => backend?.inject(sel.id, { action: 'set', key: 'pos', value: +e.target.value })} />
                </label>
              )}
              {LAYOUTS[sel.kind] && <p className="muted">Drag a pin onto another pin to wire it. Delete removes the part.</p>}
            </section>
          )}
          <section className="grow">
            <div className="tabs">
              <button className={tab === 'serial' ? 'on' : ''} onClick={() => setTab('serial')}>Serial monitor</button>
              <button className={tab === 'sketch' ? 'on' : ''} onClick={() => setTab('sketch')}>Sketch</button>
            </div>
            {tab === 'sketch' && backend?.compile ? (
              <>
                <textarea className="code" spellCheck={false} value={sketch} onChange={(e) => setSketch(e.target.value)} aria-label="Sketch source" />
                <button onClick={build} disabled={building}>{building ? 'Building…' : 'Build & run'}</button>
              </>
            ) : (
              <pre data-testid={tab}>{tab === 'serial' ? serial : sketch || '(no sketch)'}</pre>
            )}
            {tab === 'sketch' && building && progress < 1 && <p className="muted">Downloading compiler… {Math.round(progress * 100)}% (first build only)</p>}
          </section>
        </aside>
      </main>
      <footer>
        t = {((report?.t_ms ?? 0) / 1000).toFixed(3)} s · {report?.events ?? 0} events · trace {report?.trace_hash ?? '-'} · {running ? 'running' : 'paused'}
      </footer>
    </div>
  );
}
