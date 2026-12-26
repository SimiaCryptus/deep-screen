import React, { useState } from 'react';
import {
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
import { api, type EnvironmentSnapshot, type PresetCommand } from '../api/client';

interface Props {
  env: EnvironmentSnapshot | null;
  presets: PresetCommand[];
  workspace: string;
  onRefresh: () => void;
  onInspectExec: (execId: string) => void;
  onInspectGraph: (graphId: string) => void;
}

export const EnvironmentView: React.FC<Props> = ({
  env,
  presets,
  workspace,
  onRefresh,
  onInspectExec,
  onInspectGraph,
}) => {
  const [cmdInput, setCmdInput] = useState('');
  const [intentInput, setIntentInput] = useState('');
  const [interactive, setInteractive] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const launchCommand = async (argv: string[], intent: string, isPty: boolean) => {
    if (argv.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      await api.submitOperation({
        command: argv,
        cwd: workspace,
        workspace,
        interactive: isPty,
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

      {/* Pending Operations & Approvals */}
      {env && (env.pending_operations.length > 0 || env.pending_approvals.length > 0) && (
        <section className="dscr-card p-4 border-amber-500/40 space-y-3">
          <h2 className="text-sm font-semibold flex items-center gap-2 text-amber-300">
            <Clock className="w-4 h-4" />
            Pending Operations &amp; Approvals ({env.pending_operations.length})
          </h2>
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
        </section>
      )}

      {/* Active Supervised Executions */}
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

      {/* Recent Failures & Completed */}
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

      {/* Externally Observed Processes */}
      <section className="dscr-card p-4">
        <details>
          <summary className="text-sm font-semibold cursor-pointer">
            Externally Observed OS Processes ({env?.external_observed.length ?? 0}) —{' '}
            <span className="text-xs font-normal dscr-muted">
              Unmanaged by Deep Screen (no agent provenance claimed)
            </span>
          </summary>
          <div className="mt-3 space-y-1.5">
            {env?.external_observed.map((p) => (
              <div
                key={p.pid}
                className="flex items-center justify-between text-xs p-2 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
              >
                <div className="font-mono truncate">
                  PID {p.pid}: {p.command.length > 0 ? p.command.join(' ') : p.name}
                </div>
                <span className="text-[10px] px-2 py-0.5 rounded bg-slate-500/20 dscr-muted shrink-0">
                  {p.attribution}
                </span>
              </div>
            ))}
          </div>
        </details>
      </section>
    </div>
  );
};
