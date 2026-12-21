// Editor for a project component (`user/<name>`): pins, params and its Rhai behavior.
// Validation and the compile check happen in the core on `defineComponent`; errors come back to the alert.
import type { PartDef } from './library';
import { Button, CodeEditor, TextArea, TextInput } from './widgets';

const TEMPLATE = `// Hooks: init(), on_pin_change(pin, high), on_timer(). State lives in \`this\`.
// API: read(pin) volts, is_high(pin), drive(pin, volts), release(pin), timer(ms), now_ms(), param(key), show(text), print(text)
fn init() {
    drive("OUT", 0.0);
}

fn on_pin_change(pin, high) {
    if pin == "IN" { drive("OUT", if high { param("v_out") } else { 0.0 }); }
}
`;

export const NEW_COMPONENT: PartDef = {
  schema: 1,
  id: 'user/',
  version: '1.0.0',
  name: '',
  category: ['user'],
  pins: ['IN', 'OUT', 'GND'].map((id) => ({ id, electrical: { kind: id === 'GND' ? 'ground' : 'io' } })),
  model: { kind: 'script', id: 'script', params: { v_out: 5 }, source: TEMPLATE },
  visual: { layout: 'user' },
};

const kindOf = (pin: string) => (/^(GND|VSS)$/i.test(pin) ? 'ground' : /^(VCC|VDD|VIN|[35]V3?)$/i.test(pin) ? 'power' : 'io');

export function ComponentEditor({ def, save, remove, close }: { def: PartDef; save: (d: PartDef) => void; remove?: () => void; close: () => void }) {
  const isNew = def.id === 'user/';
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const f = new FormData(e.currentTarget);
    const text = (k: string) => String(f.get(k) ?? '');
    const params: Record<string, number> = {};
    for (const line of text('params').split('\n')) {
      const [k, v] = line.split('=').map((x) => x.trim());
      if (k) params[k] = Number(v); // NaN is refused by the core as "not finite"
    }
    const pins = text('pins').split(',').map((p) => p.trim()).filter(Boolean);
    save({
      ...def,
      id: isNew ? `user/${text('slug').trim()}` : def.id,
      name: text('name').trim() || text('slug').trim(),
      pins: pins.map((id) => def.pins.find((p) => p.id === id) ?? { id, electrical: { kind: kindOf(id) } }),
      model: { ...def.model, params, source: text('source') },
      visual: { ...def.visual, art: text('art').trim() || undefined },
    });
  };
  return (
    <form className="component-editor" onSubmit={submit} aria-label="Component editor">
      <h3>{isNew ? 'New component' : `Edit ${def.id}`}</h3>
      {isNew && (
        <label className="field">
          Id <TextInput name="slug" required pattern="[a-z0-9-]+" placeholder="my-sensor" aria-label="Component id" />
        </label>
      )}
      <label className="field">
        Name <TextInput name="name" defaultValue={def.name} aria-label="Component name" />
      </label>
      <label className="field">
        Pins <TextInput name="pins" defaultValue={def.pins.map((p) => p.id).join(', ')} title="Comma separated; GND is ground, VCC/VIN/3V3/5V power, the rest io" aria-label="Component pins" />
      </label>
      <label className="field">
        Params
        <TextArea name="params" rows={2} defaultValue={Object.entries(def.model.params).map(([k, v]) => `${k} = ${v}`).join('\n')} aria-label="Component params" />
      </label>
      <label className="field">
        Artwork
        <TextArea
          name="art"
          rows={2}
          defaultValue={def.visual.art}
          placeholder={'<svg viewBox="0 0 W H"> … <circle id="pin-IN" cx cy r="3"/> …</svg>'}
          title="Optional SVG drawn instead of the generic box: size from the viewBox, one id=&quot;pin-<pin>&quot; per pin, {token} colours (docs/PART_STYLE.md)"
          aria-label="Component artwork"
        />
      </label>
      <CodeEditor language="rhai" name="source" defaultValue={def.model.source} aria-label="Component source" />
      <div className="row">
        <Button type="submit">Save component</Button>
        {remove && <Button type="button" onClick={remove}>Delete</Button>}
        <Button type="button" onClick={close}>Close</Button>
      </div>
    </form>
  );
}
