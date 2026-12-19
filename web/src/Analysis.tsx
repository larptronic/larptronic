// Analysis tab (§5.5): probes, supplies with battery life, and the operating point.
import type { Command, Project, RunReport } from './backend/types';
import { Icon } from './icons';

const csv = (rows: (string | number | undefined)[][]) => rows.map((r) => r.map((c) => (typeof c === 'string' && /[",\n]/.test(c) ? `"${c.replace(/"/g, '""')}"` : (c ?? ''))).join(',')).join('\n') + '\n';

function download(name: string, text: string) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([text], { type: 'text/csv' }));
  a.download = name;
  a.click();
  URL.revokeObjectURL(a.href);
}

export function Analysis({ project, report, exec }: { project: Project; report: RunReport | null; exec: (c: Command) => void }) {
  if (!report?.op) return <p className="muted">Run or edit the circuit to see its operating point.</p>;
  const probes = project.probes ?? [];
  const probed = new Set(probes.map((p) => p.a));
  const ambient = project.ambient_c ?? 25;
  const addProbe = (a: string) => {
    let n = 1;
    while (probes.some((p) => p.id === `v${n}`)) n++;
    exec({ cmd: 'addProbe', probe: { id: `v${n}`, a } });
  };
  const exportCsv = () =>
    download(
      `${project.name}-operating-point.csv`,
      csv([
        ['kind', 'id', 'v', 'i_ma', 'p_mw', 'tj_c'],
        ...report.op.nets.map((n) => ['net', n.pins.join(' '), n.v]),
        ...report.op.parts.map((p) => ['part', p.id, undefined, p.i_ma, p.p_mw, p.tj_c]),
        ...report.supplies.map((s) => ['supply', s.id, s.v, s.i_ma]),
      ]),
    );
  return (
    <div className="analysis" data-testid="analysis">
      <h4>Probes</h4>
      {!probes.length && <p className="muted">Pin a net below (+) to watch its voltage.</p>}
      <table>
        <tbody>
          {probes.map((p) => (
            <tr key={p.id}>
              <td>{p.id}</td>
              <td><code>{p.a}{p.b ? ` − ${p.b}` : ''}</code></td>
              <td className="num">{report.probes[p.id]?.toFixed(3)} V</td>
              <td><button title="Remove probe" aria-label="Remove probe" onClick={() => exec({ cmd: 'removeProbe', id: p.id })}><Icon name="x" /></button></td>
            </tr>
          ))}
        </tbody>
      </table>
      <h4>Supplies</h4>
      <table>
        <thead><tr><th>Supply</th><th className="num">V</th><th className="num">mA (max)</th><th className="num">Avg mA</th><th className="num">Life</th></tr></thead>
        <tbody>
          {report.supplies.map((s) => (
            <tr key={s.id} className={s.i_ma > s.i_max_ma ? 'warning' : ''}>
              <td>{s.id}</td>
              <td className="num">{s.v.toFixed(2)}</td>
              <td className="num">{s.i_ma.toFixed(1)} ({s.i_max_ma})</td>
              <td className="num">{s.avg_ma?.toFixed(2) ?? ''}</td>
              <td className="num">{s.life_h === undefined ? '' : s.life_h >= 48 ? `${(s.life_h / 24).toFixed(1)} d` : `${s.life_h.toFixed(1)} h`}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <h4>Operating point <button onClick={exportCsv}><Icon name="download" />Export CSV</button></h4>
      <table>
        <thead><tr><th>Net</th><th className="num">V</th><th /></tr></thead>
        <tbody>
          {report.op.nets.map((n) => (
            <tr key={n.pins[0]}>
              <td><code>{n.pins.slice(0, 3).join(' ')}{n.pins.length > 3 ? ` +${n.pins.length - 3}` : ''}</code></td>
              <td className="num">{n.v.toFixed(3)}</td>
              <td>{!n.pins.some((p) => probed.has(p)) && <button title="Add probe" aria-label="Add probe" onClick={() => addProbe(n.pins[0])}><Icon name="plus" /></button>}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <label className="field">
        Ambient °C
        <input
          type="number"
          step="any"
          defaultValue={ambient}
          key={ambient}
          onBlur={(e) => +e.target.value !== ambient && exec({ cmd: 'setAmbient', value: +e.target.value })}
        />
      </label>
      <table>
        <thead><tr><th>Part</th><th className="num">mA</th><th className="num">mW</th><th className="num">Tj °C</th></tr></thead>
        <tbody>
          {report.op.parts.map((p) => (
            <tr key={p.id}>
              <td>{p.id}</td>
              <td className="num">{p.i_ma.toFixed(2)}</td>
              <td className="num">{p.p_mw.toFixed(1)}</td>
              <td className="num">{p.tj_c?.toFixed(0) ?? ''}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
