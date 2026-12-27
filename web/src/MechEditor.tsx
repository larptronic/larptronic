// Editor for the project's 3D bench (`mech`): its JSON, with buttons that append a body, a
// joint or a mount. The core builds the bench on `setMech` and refuses one that does not build.
// shortcut: JSON text, no per-field forms or picking in the 3D view; add those if hand-editing
// gets in the way.
import { useEffect, useRef, useState } from 'react';
import type { Mech, UrdfImport } from './backend/types';
import { Icon } from './icons';
import { Button, CodeEditor, FileButton } from './widgets';

export const NEW_MECH: Mech = {
  bodies: [{ id: 'ground', shape: { box: [1, 0.02, 1] }, pos: [0, -0.01, 0], fixed: true }],
};

/** Body `id` and every body joined to it: what moves together when it is placed. */
export function mechGroup(mech: Mech | undefined, id: string): string[] {
  const group = [id];
  for (let i = 0; i < group.length; i++)
    for (const j of mech?.joints ?? []) {
      const other = j.a === group[i] ? j.b : j.b === group[i] ? j.a : undefined;
      if (other !== undefined && !group.includes(other)) group.push(other);
    }
  return group;
}

/** `mech` with body `id`'s group, the anchors of its joints and its rotors moved by (dx, 0, dz) m. */
export function moveGroup(mech: Mech, id: string, dx: number, dz: number): Mech {
  const group = mechGroup(mech, id);
  const m: Mech = structuredClone(mech);
  const shift = (p: [number, number, number]) => ((p[0] += dx), (p[2] += dz));
  m.bodies.filter((b) => group.includes(b.id)).forEach((b) => shift(b.pos));
  m.joints?.filter((j) => group.includes(j.a)).forEach((j) => shift(j.anchor));
  m.drone?.rotors.filter((r) => group.includes(r.body)).forEach((r) => shift(r.pos));
  return m;
}

/** Indented JSON with number lists (positions, meshes) on one line. */
const pretty = (m: Mech) => JSON.stringify(m, null, 2).replace(/\[[\s\d.,eE+-]+\]/g, (l) => l.replace(/\s+/g, '').replace(/,/g, ', '));

/** First of `base`, `base2`, `base3`… not in `ids`. */
const fresh = (base: string, ids: string[]) => {
  let n = 1;
  while (ids.includes(n === 1 ? base : base + n)) n++;
  return n === 1 ? base : base + n;
};

const IMPORTED = 'Robot imported. Set a joint\'s "servo" or "motor" to a circuit part to drive it, then save.';

export function MechEditor({ mech, focus, importUrdf, exportUrdf, save, remove, close }: { mech: Mech; focus?: string; importUrdf: (files: File[]) => Promise<UrdfImport>; exportUrdf: (m: Mech) => Promise<string[]>; save: (m: Mech) => void; remove?: () => void; close: () => void }) {
  const [text, setText] = useState(pretty(mech));
  const area = useRef<HTMLTextAreaElement>(null);
  // Opened from a picked body: select its entry's id line.
  useEffect(() => {
    const at = focus === undefined ? -1 : text.indexOf(`"id": ${JSON.stringify(focus)}`);
    if (at < 0 || !area.current) return;
    area.current.focus();
    area.current.setSelectionRange(at, text.indexOf('\n', at));
  }, []);
  const [error, setError] = useState('');
  // What the last import or export did, then its notes.
  const [notes, setNotes] = useState<string[] | null>(null);
  const urdf = (files: File[]) =>
    files.length &&
    importUrdf(files).then(
      (r) => (setText(pretty(r.mech)), setNotes([IMPORTED, ...r.notes]), setError('')),
      (e: Error) => setError(e.message),
    );
  const parse = (): Mech | null => {
    try {
      return JSON.parse(text);
    } catch (e) {
      setError(`Invalid JSON: ${(e as Error).message}`);
      return null;
    }
  };
  const toUrdf = () => {
    const m = parse();
    if (m)
      exportUrdf(m).then(
        (n) => (setNotes(['Robot exported.', ...n]), setError('')),
        (e: Error) => (setNotes(null), setError(e.message)),
      );
  };
  const add = (f: (m: Mech) => void) => {
    const m = parse();
    if (!m) return;
    f(m);
    setError('');
    setText(pretty(m));
  };
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const m = parse();
    if (m) save(m);
  };
  const bodies = (m: Mech) => m.bodies.map((b) => b.id);
  return (
    <form className="component-editor" aria-label="Bench editor" onSubmit={submit}>
      <h3>3D bench</h3>
      <div className="row">
        <Button type="button" aria-label="+ Body" onClick={() => add((m) => m.bodies.push({ id: fresh('body', bodies(m)), shape: { box: [0.05, 0.05, 0.05] }, pos: [0, 0.1, 0], mass_kg: 0.1 }))}><Icon name="plus" />Body</Button>
        <Button
          type="button"
          aria-label="+ Joint"
          onClick={() =>
            add((m) => {
              const [a, b] = [bodies(m)[0] ?? 'a', bodies(m).at(-1) ?? 'b'];
              (m.joints ??= []).push({ id: fresh('joint', m.joints.map((j) => j.id)), a, b, anchor: [0, 0.1, 0], axis: [0, 0, 1] });
            })
          }
        >
          <Icon name="plus" />Joint
        </Button>
        <Button type="button" aria-label="+ Mount" onClick={() => add((m) => (m.mounts ??= []).push({ part: 'part-id', body: bodies(m).at(-1) }))}><Icon name="plus" />Mount</Button>
        <FileButton
          title="Replace this bench with a robot: pick its .urdf and STL meshes, or a zip of the package"
          input={{ className: 'file-overlay', accept: '.urdf,.stl,.zip', multiple: true, 'aria-label': 'Import URDF', onChange: (e) => (urdf([...(e.target.files ?? [])]), (e.target.value = '')) }}
        >
          Import URDF…
        </FileButton>
        <Button type="button" title="Download this bench's robot as a URDF with its STL meshes, in a zip" onClick={toUrdf}>Export URDF</Button>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
      {notes && (
        <div className="muted" role="status">
          {notes.map((n) => <p key={n}>{n}</p>)}
        </div>
      )}
      <CodeEditor ref={area} language="json" value={text} onChange={(e) => setText(e.target.value)} aria-label="Bench JSON" />
      <div className="row">
        <Button type="submit">Save bench</Button>
        {remove && <Button type="button" onClick={remove}>Remove bench</Button>}
        <Button type="button" onClick={close}>Close</Button>
      </div>
    </form>
  );
}
