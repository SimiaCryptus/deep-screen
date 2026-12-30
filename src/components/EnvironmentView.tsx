import React, { useEffect, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  Check,
  Clock,
  Cpu,
  GitBranch,
  Globe,
  Play,
  RefreshCw,
  Square,
  Terminal,
  X,
} from 'lucide-react';
import {
  api,
  type EnvironmentSnapshot,
  type PresetCommand,
  type WrapperStatusView,
} from '../api/client';

interface Props {
  env: EnvironmentSnapshot | null;
  presets: PresetCommand[];
  workspace: string;
  onRefresh: () => void;
  onInspectExec: (execId: string) => void;
  onInspectGraph: (graphId: string) => void;
  onInspectProcess?: (pid: number | null, execId?: string | null) => void;
}

export const EnvironmentView: React.FC<Props> = ({
  env,
  presets,
  workspace,
  onRefresh,
  onInspectExec,
  onInspectGraph,
  onInspectProcess,
}) => {
  const [cmdInput, setCmdInput] = useState('');
  const [intentInput, setIntentInput] = useState('');
  const [interactive, setInteractive] = useState(false);
  const [selectedWrapperIds, setSelectedWrapperIds] = useState<string[]>([]);
  const [wrappers, setWrappers] = useState<WrapperStatusView[]>([]);
  const [envTab, setEnvTab] = useState<'active' | 'pending' | 'history' | 'external'>('active');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void api
      .listWrappers()
      .then((res) => setWrappers(res.wrappers ?? []))
      .catch(() => setWrappers([]));
  }, []);

  const toggleWrapper = (id: string) => {
    setSelectedWrapperIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]
    );
  };

  const launchCommand = async (argv: string[], intent: string, isPty: boolean) => {
    if (argv.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      const wrapperReqs = selectedWrapperIds.map((id) => ({ id }));
      await api.submitOperation({
        command: argv,
        cwd: workspace,
        workspace,
        interactive: isPty,
        wrappers: wrapperReqs.length > 0 ? wrapperReqs : undefined,
        intent: { summary: intent || `Launched from Web UI: ${argv.join(' ')}` },
      });
      setCmdInput('');
      setIntentInput('');
      onRefresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleQuickSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const parts = cmdInput.trim().match(/(?:[^\s"']+|"[^"]*"|'[^']*')+/g) ?? [];
    const argv = parts.map((p) => p.replace(/^["']|["']$/g, ''));
    void launchCommand(argv, intentInput.trim(), interactive);
  };

  const stopExec = async (execId: string) => {
    try {
      await api.signalExecution(execId, 'SIGTERM');
      onRefresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  return (
    <div className="space-y-5">
      {/* Human-First Quick Launcher */}
      <section className="dscr-card p-4">
        <div className="flex items-center justify-between mb-3">
          <h2 className="text-sm font-semibold flex items-center gap-2">
            <Play className="w-4 h-4 text-[var(--accent)]" />
            Quick Launch (Human Runner)
          </h2>
          <button
            onClick={onRefresh}
            className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded-md border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
          >
            <RefreshCw className="w-3.5 h-3.5" /> Refresh
          </button>
        </div>

        <form onSubmit={handleQuickSubmit} className="grid grid-cols-1 md:grid-cols-12 gap-2">
          <input
            type="text"
            placeholder="Command (e.g. cargo test, npm run dev, python3 -i)"
            value={cmdInput}
            onChange={(e) => setCmdInput(e.target.value)}
            className="md:col-span-5 text-xs px-3 py-2 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
          />
          <input
            type="text"
            placeholder="Operational intent (why are you running this?)"
            value={intentInput}
            onChange={(e) => setIntentInput(e.target.value)}
            className="md:col-span-4 text-xs px-3 py-2 rounded-md bg-[var(--surface-alt)] border border-[var(--border)]"
          />
          <label className="md:col-span-1 flex items-center justify-center gap-1.5 text-xs cursor-pointer select-none">
            <input
              type="checkbox"
              checked={interactive}
              onChange={(e) => setInteractive(e.target.checked)}
            />
            PTY
          </label>
          <button
            type="submit"
            disabled={busy || !cmdInput.trim()}
            className="md:col-span-2 text-xs font-medium px-3 py-2 rounded-md bg-[var(--accent)] text-slate-950 disabled:opacity-50 cursor-pointer"
          >
            {busy ? 'Starting...' : 'Run'}
          </button>
        </form>

        {wrappers.some((w) => w.enabled) && (
          <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
            <span className="text-[11px] dscr-muted mr-1">Wrappers (composable):</span>
            {wrappers
              .filter((w) => w.enabled)
              .map((w) => {
                const active = selectedWrapperIds.includes(w.id);
                return (
                  <button
                    key={w.id}
                    type="button"
                    onClick={() => toggleWrapper(w.id)}
                    title={w.description}
                    className={`text-[11px] font-mono px-2 py-0.5 rounded-full border cursor-pointer ${
                      active
                        ? 'bg-violet-500/25 text-violet-200 border-violet-400 font-semibold'
                        : 'bg-[var(--surface-alt)] border-[var(--border)] dscr-muted hover:text-[var(--text)]'
                    }`}
                  >
                    {active ? '✓ ' : '+ '}
                    {w.name}
                    {w.available ? '' : ' (missing)'}
                  </button>
                );
              })}
          </div>
        )}

        {presets.length > 0 && (
          <div className="mt-3 flex flex-wrap gap-1.5">
            {presets.map((p) => (
              <button
                key={`${p.source}-${p.label}`}
                onClick={() => void launchCommand(p.command, p.description || p.label, false)}
                className="text-xs px-2.5 py-1 rounded-full bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                title={`${p.source}: ${p.description}`}
              >
                {p.label}
              </button>
            ))}
          </div>
        )}

        {error && <p className="mt-2 text-xs text-[var(--danger)]">{error}</p>}
      </section>

      {/* Above-the-fold Environment Section Tabs */}
      <div className="flex flex-wrap items-center gap-1.5 border-b border-[var(--border)] pb-2">
        {(
          [
            {
              id: 'active' as const,
              label: 'Active Executions',
              count: env?.active_executions.length ?? 0,
              warn: false,
            },
            {
              id: 'pending' as const,
              label: 'Pending & Approvals',
              count: env?.pending_operations.length ?? 0,
              warn: (env?.pending_approvals.length ?? 0) > 0,
            },
            {
              id: 'history' as const,
              label: 'Recent History',
              count: (env?.recent_failures.length ?? 0) + (env?.recent_completed.length ?? 0),
              warn: (env?.recent_failures.length ?? 0) > 0,
            },
            {
              id: 'external' as const,
              label: 'External Processes',
              count: env?.external_observed.length ?? 0,
              warn: false,
            },
          ] as const
        ).map((t) => (
          <button
            key={t.id}
            type="button"
            onClick={() => setEnvTab(t.id)}
            className={`inline-flex items-center gap-1.5 text-xs px-3 py-1.5 rounded-md border cursor-pointer ${
              envTab === t.id
                ? 'bg-[var(--accent)] text-slate-950 border-transparent font-semibold'
                : 'border-[var(--border)] bg-[var(--surface)] hover:bg-[var(--surface-alt)]'
            }`}
          >
            <span>{t.label}</span>
            <span
              className={`text-[10px] px-1.5 py-0.2 rounded-full font-mono ${
                envTab === t.id
                  ? 'bg-slate-950/20 text-slate-950'
                  : t.warn
                  ? 'bg-amber-500/20 text-amber-300'
                  : 'bg-[var(--surface-alt)] dscr-muted'
              }`}
            >
              {t.count}
            </span>
          </button>
        ))}
      </div>

      {/* Pending Operations & Approvals */}
      {envTab === 'pending' && (
        <section className="dscr-card p-4 border-amber-500/40 space-y-3">
          <h2 className="text-sm font-semibold flex items-center gap-2 text-amber-300">
            <Clock className="w-4 h-4" />
            Pending Operations &amp; Approvals ({env?.pending_operations.length ?? 0})
          </h2>
          {!env || env.pending_operations.length === 0 ? (
            <p className="text-xs dscr-muted">No pending operations or approvals in this workspace.</p>
          ) : (
          <div className="space-y-2">
            {env.pending_operations.map((op) => {
              const apr = env.pending_approvals.find((a) => a.op_id === op.id);
              return (
                <div
                  key={op.id}
                  className="p-3 rounded-lg bg-[var(--surface-alt)] border border-amber-500/30 flex flex-wrap items-center justify-between gap-3"
                >
                  <div className="min-w-0">
                    <div className="font-mono text-xs font-semibold truncate">
                      {op.spec.command.join(' ')}
                    </div>
                    <div className="text-[11px] dscr-muted">
                      {op.state} · by <strong>{op.created_by}</strong> ·{' '}
                      {op.intent.summary || 'No intent summary'}
                      {apr && <> · rule: <code>{apr.matched_rule}</code></>}
                    </div>
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                    {apr && (
                      <>
                        <button
                          onClick={async () => {
                            await api.decideApproval(apr.id, true, 'Approved from Environment', false);
                            onRefresh();
                          }}
                          className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                        >
                          <Check className="w-3.5 h-3.5" /> Approve Once
                        </button>
                        <button
                          onClick={async () => {
                            await api.decideApproval(apr.id, true, 'Approved & saved rule', true);
                            onRefresh();
                          }}
                          className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-sky-500/20 text-sky-300 border border-sky-500/40 cursor-pointer"
                        >
                          <Check className="w-3.5 h-3.5" /> Save Rule
                        </button>
                        <button
                          onClick={async () => {
                            await api.decideApproval(apr.id, false, 'Denied from Environment', false);
                            onRefresh();
                          }}
                          className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
                        >
                          <X className="w-3.5 h-3.5" /> Deny
                        </button>
                      </>
                    )}
                    <button
                      onClick={() => onInspectGraph(op.graph_id)}
                      className="inline-flex items-center gap-1 text-xs px-2 py-1 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                    >
                      <GitBranch className="w-3.5 h-3.5" /> Graph
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
          )}
        </section>
      )}

      {/* Active Supervised Executions */}
      {envTab === 'active' && (
      <section className="dscr-card p-4">
        <h2 className="text-sm font-semibold mb-3">
          Active Supervised Executions ({env?.active_executions.length ?? 0})
        </h2>
        {!env || env.active_executions.length === 0 ? (
          <p className="text-xs dscr-muted">No active supervised processes in this workspace.</p>
        ) : (
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
            {env.active_executions.map((item) => (
              <div
                key={item.execution.id}
                className="p-3.5 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)] space-y-2"
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="font-mono text-xs font-semibold truncate">
                      {item.operation.spec.command.join(' ')}
                    </div>
                    <div className="text-xs dscr-muted truncate">
                      {item.operation.intent.summary || 'No intent summary'}
                    </div>
                  </div>
                  <span className="text-[10px] uppercase font-semibold px-2 py-0.5 rounded-full bg-emerald-500/20 text-emerald-300 border border-emerald-500/30">
                    {item.execution.state}
                  </span>
                </div>

                <div className="flex flex-wrap items-center gap-3 text-[11px] dscr-muted">
                  <span>By: {item.operation.created_by}</span>
                  <span>PID: {item.execution.pid ?? '—'}</span>
                  {item.child_pids.length > 0 && <span>+{item.child_pids.length} children</span>}
                  <span className="inline-flex items-center gap-1">
                    <Cpu className="w-3 h-3" /> {(item.memory_bytes / 1048576).toFixed(1)} MiB
                  </span>
                  {(item.execution.wrapper_ids?.length
                    ? item.execution.wrapper_ids
                    : item.execution.wrapper_id
                    ? [item.execution.wrapper_id]
                    : []
                  ).map((wid) => (
                    <span
                      key={wid}
                      className="font-mono px-1.5 py-0.5 rounded bg-violet-500/15 text-violet-300 border border-violet-500/30"
                    >
                      {wid.startsWith('jai') ? 'sandbox:' : 'trace:'}
                      {wid}
                      {!wid.startsWith('jai') && item.execution.trace_bytes
                        ? ` (${item.execution.trace_bytes} B)`
                        : ''}
                    </span>
                  ))}
                  {item.controlled_by && (
                    <span className="text-amber-300">Controlled by {item.controlled_by}</span>
                  )}
                </div>

                {item.listening_ports.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {item.listening_ports.map((lp) => (
                      <a
                        key={`${lp.protocol}-${lp.port}-${lp.pid}`}
                        href={`http://127.0.0.1:${lp.port}`}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded bg-sky-500/15 text-sky-300 border border-sky-500/30 hover:underline"
                      >
                        <Globe className="w-3 h-3" /> :{lp.port} ({lp.protocol})
                      </a>
                    ))}
                  </div>
                )}

                <div className="flex items-center gap-2 pt-1">
                  <button
                    onClick={() => onInspectExec(item.execution.id)}
                    className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-[var(--surface)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                  >
                    <Terminal className="w-3.5 h-3.5" /> Attach / Logs
                  </button>
                  <button
                    onClick={() => onInspectGraph(item.operation.graph_id)}
                    className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-[var(--surface)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                  >
                    <GitBranch className="w-3.5 h-3.5" /> Graph
                  </button>
                  {onInspectProcess && (
                    <button
                      onClick={() =>
                        onInspectProcess(item.execution.pid ?? null, item.execution.id)
                      }
                      className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-[var(--surface)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                    >
                      <Activity className="w-3.5 h-3.5" /> /proc
                    </button>
                  )}
                  <button
                    onClick={() => void stopExec(item.execution.id)}
                    className="ml-auto inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-rose-500/15 text-rose-300 border border-rose-500/30 hover:bg-rose-500/25 cursor-pointer"
                  >
                    <Square className="w-3 h-3" /> Stop
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
      )}

      {/* Recent Failures & Completed */}
      {envTab === 'history' && (
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <section className="dscr-card p-4">
          <h3 className="text-sm font-semibold mb-2 flex items-center gap-1.5">
            <AlertTriangle className="w-4 h-4 text-[var(--warn)]" />
            Recent Failures ({env?.recent_failures.length ?? 0})
          </h3>
          {!env || env.recent_failures.length === 0 ? (
            <p className="text-xs dscr-muted">No recent failures.</p>
          ) : (
            <ul className="space-y-2">
              {env.recent_failures.slice(0, 8).map((f) => (
                <li
                  key={f.exec_id}
                  className="flex items-center justify-between gap-2 text-xs p-2 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
                >
                  <div className="min-w-0">
                    <div className="font-mono truncate">{f.command.join(' ')}</div>
                    <div className="text-[11px] dscr-muted">
                      exit {f.exit_code ?? '?'} · {f.created_by}
                    </div>
                  </div>
                  <button
                    onClick={() => onInspectExec(f.exec_id)}
                    className="shrink-0 text-xs px-2 py-1 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                  >
                    Logs
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="dscr-card p-4">
          <h3 className="text-sm font-semibold mb-2">
            Recent Completed ({env?.recent_completed.length ?? 0})
          </h3>
          {!env || env.recent_completed.length === 0 ? (
            <p className="text-xs dscr-muted">No completed executions yet.</p>
          ) : (
            <ul className="space-y-2">
              {env.recent_completed.slice(0, 8).map((c) => (
                <li
                  key={c.exec_id}
                  className="flex items-center justify-between gap-2 text-xs p-2 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
                >
                  <div className="min-w-0">
                    <div className="font-mono truncate">{c.command.join(' ')}</div>
                    <div className="text-[11px] dscr-muted">
                      {c.state} (exit {c.exit_code ?? '—'}) · {c.created_by}
                      {c.wrapper_id && (
                        <span className="ml-1.5 font-mono text-violet-300">
                          [{c.wrapper_id}
                          {c.trace_bytes ? ` · ${c.trace_bytes} B` : ''}]
                        </span>
                      )}
                    </div>
                  </div>
                  <div className="flex gap-1.5 shrink-0">
                    <button
                      onClick={() => onInspectGraph(c.graph_id)}
                      className="text-xs px-2 py-1 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                    >
                      Graph
                    </button>
                    <button
                      onClick={() => onInspectExec(c.exec_id)}
                      className="text-xs px-2 py-1 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                    >
                      Logs
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
      )}

      {/* Externally Observed Processes */}
      {envTab === 'external' && (
      <section className="dscr-card p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-sm font-semibold">
            Externally Observed OS Processes ({env?.external_observed.length ?? 0})
          </h2>
          <span className="text-xs dscr-muted">
            Unmanaged by Deep Screen (no agent provenance claimed)
          </span>
        </div>
        {!env || env.external_observed.length === 0 ? (
          <p className="text-xs dscr-muted">No unmanaged OS processes observed in this workspace.</p>
        ) : (
          <div className="space-y-1.5 max-h-[calc(100vh-21rem)] overflow-auto">
            {env.external_observed.map((p) => (
              <div
                key={p.pid}
                className="flex items-center justify-between text-xs p-2 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
              >
                <div className="font-mono truncate">
                  PID {p.pid}: {p.command.length > 0 ? p.command.join(' ') : p.name}
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  {onInspectProcess && (
                    <button
                      onClick={() => onInspectProcess(p.pid, null)}
                      className="text-[11px] px-2 py-0.5 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                    >
                      /proc
                    </button>
                  )}
                  <span className="text-[10px] px-2 py-0.5 rounded bg-slate-500/20 dscr-muted">
                    {p.attribution}
                  </span>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
      )}
    </div>
  );
};
