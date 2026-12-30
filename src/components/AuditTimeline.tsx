import React, { useEffect, useState } from 'react';
import { Download, History } from 'lucide-react';
import { api, getApiBase, getConnectionMode, type EventRecord } from '../api/client';

interface Props {
  workspace: string;
  filter: string;
  onFilterChange: (q: string) => void;
}

export const AuditTimeline: React.FC<Props> = ({ workspace, filter, onFilterChange }) => {
  const [events, setEvents] = useState<EventRecord[]>([]);
  const [category, setCategory] = useState<'all' | 'operation' | 'execution' | 'policy' | 'pty'>('all');
  const setFilter = onFilterChange;

  useEffect(() => {
    void api.pollEvents(0, workspace).then((r) => setEvents([...r.events].reverse()));
  }, [workspace]);

  const filtered = events.filter((e) => {
    if (category !== 'all') {
      if (category === 'policy') {
        if (!e.kind.startsWith('policy.') && !e.kind.includes('approval') && !e.kind.includes('denied')) {
          return false;
        }
      } else if (!e.kind.startsWith(`${category}.`)) {
        return false;
      }
    }
    return (
      !filter.trim() ||
      e.kind.toLowerCase().includes(filter.toLowerCase()) ||
      e.actor.toLowerCase().includes(filter.toLowerCase()) ||
      JSON.stringify(e.payload).toLowerCase().includes(filter.toLowerCase())
    );
  });

  return (
    <div className="dscr-card p-4 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          <History className="w-4 h-4 text-[var(--accent)] mr-1" />
          {(
            [
              { id: 'all' as const, label: 'All Events' },
              { id: 'operation' as const, label: 'Operations' },
              { id: 'execution' as const, label: 'Executions' },
              { id: 'policy' as const, label: 'Policy & Approvals' },
              { id: 'pty' as const, label: 'PTY' },
            ] as const
          ).map((t) => (
            <button
              key={t.id}
              type="button"
              onClick={() => setCategory(t.id)}
              className={`text-xs px-2.5 py-1 rounded-md border cursor-pointer ${
                category === t.id
                  ? 'bg-[var(--accent)] text-slate-950 border-transparent font-semibold'
                  : 'border-[var(--border)] bg-[var(--surface-alt)] hover:border-[var(--accent)]'
              }`}
            >
              {t.label}
            </button>
          ))}
          <span className="text-[11px] dscr-muted ml-1">({filtered.length})</span>
        </div>
        <div className="flex items-center gap-2">
          <input
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder="Filter by event, actor, payload..."
            className="text-xs px-2.5 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
          />
          <button
            onClick={() => {
              if (getConnectionMode() === 'demo') {
                const blob = new Blob([JSON.stringify({ schema_version: 'dscr-audit/1', workspace, events }, null, 2)], {
                  type: 'application/json',
                });
                const url = URL.createObjectURL(blob);
                const a = document.createElement('a');
                a.href = url;
                a.download = 'deep-screen-demo-audit.dscr-audit.json';
                a.click();
                URL.revokeObjectURL(url);
              } else {
                window.open(`${getApiBase()}/api/v1/export?workspace=${encodeURIComponent(workspace)}`, '_blank');
              }
            }}
            className="inline-flex items-center gap-1 text-xs px-2.5 py-1.5 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
          >
            <Download className="w-3.5 h-3.5" /> Export JSON
          </button>
        </div>
      </div>

      <div className="space-y-1.5 max-h-[calc(100vh-14.5rem)] overflow-auto">
        {filtered.map((ev) => (
          <div
            key={ev.seq}
            className="p-2.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] text-xs space-y-1"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="font-mono text-[11px] dscr-muted">#{ev.seq}</span>
                <span className="font-mono font-semibold text-[var(--accent)]">{ev.kind}</span>
                <span className="text-[11px] dscr-muted">by {ev.actor}</span>
              </div>
              <span className="text-[11px] dscr-muted">
                {new Date(ev.ts_ms).toLocaleTimeString()}
              </span>
            </div>
            <pre className="text-[11px] font-mono dscr-muted overflow-x-auto">
              {JSON.stringify(ev.payload)}
            </pre>
          </div>
        ))}
        {filtered.length === 0 && (
          <p className="text-xs dscr-muted">No audit events recorded for this workspace yet.</p>
        )}
      </div>
    </div>
  );
};
