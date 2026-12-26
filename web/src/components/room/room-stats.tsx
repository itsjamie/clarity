import { Button } from '@/components/ui/button';

import type { StatRow } from './metric-rows';

/** One value to a line. Only measured numbers get the typeface that lines up digits. */
export function StatRows({ rows }: { rows: readonly StatRow[] }) {
  return (
    <dl className="stat-rows">
      {rows.map(([name, value]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd className={/^\d/u.test(value ?? '') ? 'stat-rows__number' : undefined}>{value ?? '—'}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Saves a report for whoever looks into a problem. Not even its name says which room it was. */
export function ExportReport({ report }: { report: () => string }) {
  const save = () => {
    const url = URL.createObjectURL(new Blob([report()], { type: 'application/json' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = 'clarity-diagnostics.json';
    link.click();
    URL.revokeObjectURL(url);
  };
  return (
    <div className="stat-section">
      <Button icon="download" onClick={save}>Export report</Button>
      <p className="stat-note">It holds no names, messages or links.</p>
    </div>
  );
}
