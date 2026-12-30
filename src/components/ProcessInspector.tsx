import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  ArrowDown,
  ArrowUp,
  Cpu,
  FileText,
  FolderOpen,
  GitBranch,
  Globe,
  HardDrive,
  KeyRound,
  Layers,
  ListTree,
  RefreshCw,
  Search,
  Square,
  Terminal,
  X,
} from 'lucide-react';
import {
  api,
  type LsofEntry,
  type PidAttribution,
  type ProcSnapshot,
  type PsEntry,
  type SystemSummary,
  type TrackedPidRecord,
} from '../api/client';
import type { ProcessInspectorSubTab } from '../urlState';

interface Props {
  workspace: string;
  subTab: ProcessInspectorSubTab;
  selectedPid: number | null;
  filterExecId: string | null;
  onSubTabChange: (sub: ProcessInspectorSubTab) => void;
  onSelectPid: (pid: number | null, openProcTab?: boolean) => void;
  onClearExecFilter: () => void;
  onInspectExec: (execId: string, stream?: 'live' | 'trace') => void;
  onInspectGraph: (graphId: string) => void;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / Math.pow(1024, exp);
  return `${val >= 100 || exp === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[exp]}`;
}

function formatUptime(secs: number): string {
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  if (d > 0) return `${d}d ${h}h ${m}m`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m ${secs % 60}s`;
}

function stateBadgeClass(state: string): string {
  const s = state.toLowerCase();
  if (s.startsWith('run') || s === 'r') {
    return 'bg-emerald-500/20 text-emerald-300 border-emerald-500/35';
  }
  if (s.startsWith('sleep') || s === 's' || s === 'idle') {
    return 'bg-sky-500/15 text-sky-300 border-sky-500/30';
  }
  if (s.startsWith('zombie') || s === 'z' || s.startsWith('stop')) {
    return 'bg-rose-500/20 text-rose-300 border-rose-500/35';
  }
  return 'bg-slate-500/20 dscr-muted border-[var(--border)]';
}

function kindBadgeClass(kind: string): string {
  switch (kind) {
    case 'socket':
      return 'bg-sky-500/15 text-sky-300 border-sky-500/30';
    case 'file':
      return 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30';
    case 'pipe':
      return 'bg-amber-500/15 text-amber-300 border-amber-500/30';
    case 'device':
      return 'bg-violet-500/15 text-violet-300 border-violet-500/30';
    default:
      return 'bg-slate-500/15 dscr-muted border-[var(--border)]';
  }
}

export const ProcessInspector: React.FC<Props> = ({
  workspace,
  subTab,
  selectedPid,
  filterExecId,
  onSubTabChange,
  onSelectPid,
  onClearExecFilter,
  onInspectExec,
  onInspectGraph,
}) => {
  // Global scope & refresh controls
  const [supervisedOnly, setSupervisedOnly] = useState(false);
  const [workspaceOnly, setWorkspaceOnly] = useState(false);
  const [autoRefreshMs, setAutoRefreshMs] = useState<number>(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Top state
  const [topSort, setTopSort] = useState<'cpu' | 'memory' | 'io' | 'fds' | 'threads'>('cpu');
  const [systemSummary, setSystemSummary] = useState<SystemSummary | null>(null);
  const [topProcesses, setTopProcesses] = useState<PsEntry[]>([]);

  // PS state
  const [psProcesses, setPsProcesses] = useState<PsEntry[]>([]);
  const [psTotal, setPsTotal] = useState(0);
  const [psSearch, setPsSearch] = useState('');
  const [psStateFilter, setPsStateFilter] = useState('');
  const [psSort, setPsSort] = useState<string>('cpu');
  const [psOrder, setPsOrder] = useState<'asc' | 'desc'>('desc');

  // LSOF state
  const [lsofEntries, setLsofEntries] = useState<LsofEntry[]>([]);
  const [lsofTotal, setLsofTotal] = useState(0);
  const [lsofKind, setLsofKind] = useState('');
  const [lsofPath, setLsofPath] = useState('');
  const [lsofListeningOnly, setLsofListeningOnly] = useState(false);
  const [lsofPidInput, setLsofPidInput] = useState('');

  // /proc deep inspector state
  const [pidJumpInput, setPidJumpInput] = useState(selectedPid ? String(selectedPid) : '');
  const [procSnap, setProcSnap] = useState<ProcSnapshot | null>(null);
  const [procDetailTab, setProcDetailTab] = useState<'overview' | 'fds' | 'status' | 'environ'>('overview');
  const [procIncludeEnv, setProcIncludeEnv] = useState(false);
  const [procStatusSearch, setProcStatusSearch] = useState('');
  const [procLsof, setProcLsof] = useState<LsofEntry[]>([]);
  const [execTrackedPids, setExecTrackedPids] = useState<TrackedPidRecord[]>([]);
  const [procError, setProcError] = useState<string | null>(null);
  const [signalBusy, setSignalBusy] = useState(false);

  const hasSystemSummaryRef = useRef(false);
  const onSelectPidRef = useRef(onSelectPid);
  onSelectPidRef.current = onSelectPid;

  useEffect(() => {
    if (selectedPid !== null) {
      setPidJumpInput(String(selectedPid));
    }
  }, [selectedPid]);

  const effectiveWorkspace = workspaceOnly && workspace ? workspace : undefined;

  const fetchActiveView = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      // Always refresh system summary via top when on top or if we don't have one yet
      if (subTab === 'top' || !hasSystemSummaryRef.current) {
        const topRes = await api.top({
          sort_by: topSort,
          limit: 50,
          workspace: effectiveWorkspace,
          exec_id: filterExecId ?? undefined,
          supervised_only: supervisedOnly,
          sample_ms: subTab === 'top' ? 120 : 0,
        });
        hasSystemSummaryRef.current = true;
        setSystemSummary(topRes.system);
        if (subTab === 'top') {
          setTopProcesses(topRes.processes);
        }
      }

      if (subTab === 'ps') {
        const psRes = await api.ps({
          workspace: effectiveWorkspace,
          exec_id: filterExecId ?? undefined,
          search: psSearch.trim() || undefined,
          state: psStateFilter || undefined,
          supervised_only: supervisedOnly,
          sort: psSort,
          order: psOrder,
          limit: 300,
        });
        setPsProcesses(psRes.processes);
        setPsTotal(psRes.total);
      } else if (subTab === 'lsof') {
        const parsedPid = /^\d+$/.test(lsofPidInput.trim()) ? Number(lsofPidInput.trim()) : undefined;
        const lsofRes = await api.lsof({
          pid: parsedPid,
          exec_id: filterExecId ?? undefined,
          workspace: effectiveWorkspace,
          kind: lsofKind || undefined,
          path_contains: lsofPath.trim() || undefined,
          listening_only: lsofListeningOnly,
          supervised_only: supervisedOnly,
          limit: 500,
        });
        setLsofEntries(lsofRes.entries);
        setLsofTotal(lsofRes.total);
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [
    subTab,
    topSort,
    effectiveWorkspace,
    filterExecId,
    supervisedOnly,
    psSearch,
    psStateFilter,
    psSort,
    psOrder,
    lsofPidInput,
    lsofKind,
    lsofPath,
    lsofListeningOnly,
  ]);

  const fetchProcDetail = useCallback(async () => {
    if (selectedPid === null) {
      setProcSnap(null);
      setProcLsof([]);
      setProcError(null);
      if (filterExecId) {
        try {
          const res = await api.getExecutionPids(filterExecId);
          setExecTrackedPids(res.pids);
          const alive = res.pids.find((p) => p.alive) ?? res.pids[0];
          if (alive && subTab === 'proc') {
            onSelectPidRef.current(alive.pid, false);
          }
        } catch {
          setExecTrackedPids([]);
        }
      }
      return;
    }

    setProcError(null);
    try {
      const [snap, fds] = await Promise.all([
        api.getProc(selectedPid, procIncludeEnv),
        api.lsof({ pid: selectedPid, limit: 200 }).catch(() => ({ entries: [] as LsofEntry[], total: 0, captured_at_ms: Date.now() })),
      ]);
      setProcSnap(snap);
      setProcLsof(fds.entries);

      const correlatedExec = snap.attribution.exec_id ?? filterExecId;
      if (correlatedExec) {
        try {
          const tracked = await api.getExecutionPids(correlatedExec);
          setExecTrackedPids(tracked.pids);
        } catch {
          setExecTrackedPids([]);
        }
      } else {
        setExecTrackedPids([]);
      }
    } catch (e) {
      setProcSnap(null);
      setProcLsof([]);
      setProcError(e instanceof Error ? e.message : String(e));
    }
  }, [selectedPid, procIncludeEnv, filterExecId, subTab]);

  useEffect(() => {
    void fetchActiveView();
  }, [fetchActiveView]);

  useEffect(() => {
    if (subTab === 'proc' || selectedPid !== null) {
      void fetchProcDetail();
    }
  }, [subTab, selectedPid, fetchProcDetail]);

  useEffect(() => {
    if (!autoRefreshMs) return;
    const timer = window.setInterval(() => {
      void fetchActiveView();
      if (selectedPid !== null) {
        void fetchProcDetail();
      }
    }, autoRefreshMs);
    return () => window.clearInterval(timer);
  }, [autoRefreshMs, fetchActiveView, fetchProcDetail, selectedPid]);

  const togglePsSort = (col: string) => {
    if (psSort === col) {
      setPsOrder((o) => (o === 'desc' ? 'asc' : 'desc'));
    } else {
      setPsSort(col);
      setPsOrder(col === 'pid' || col === 'name' ? 'asc' : 'desc');
    }
  };

  const handleSendSignal = async (execId: string, signal: string) => {
    setSignalBusy(true);
    try {
      await api.signalExecution(execId, signal);
      setTimeout(() => {
        void fetchActiveView();
        void fetchProcDetail();
      }, 250);
    } catch (e) {
      setProcError(e instanceof Error ? e.message : String(e));
    } finally {
      setSignalBusy(false);
    }
  };

  const filteredStatusEntries = useMemo(() => {
    if (!procSnap) return [];
    const entries = Object.entries(procSnap.status);
    const q = procStatusSearch.trim().toLowerCase();
    if (!q) return entries;
    return entries.filter(
      ([k, v]) => k.toLowerCase().includes(q) || v.toLowerCase().includes(q)
    );
  }, [procSnap, procStatusSearch]);

  const renderAttribution = (attr: PidAttribution) => {
    if (!attr.managed) {
      return (
        <span className="text-[10px] px-1.5 py-0.5 rounded bg-slate-500/15 dscr-muted border border-[var(--border)]">
          unmanaged
        </span>
      );
    }
    return (
      <div className="flex flex-wrap items-center gap-1">
        <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-300 border border-emerald-500/30">
          {attr.role}
        </span>
        {attr.exec_id && (
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onInspectExec(attr.exec_id!, 'live');
            }}
            title={`Open Terminal & Logs for ${attr.exec_id}`}
            className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] text-[var(--accent)] cursor-pointer"
          >
            {attr.exec_id.slice(0, 12)}
          </button>
        )}
        {attr.wrapper_id && attr.exec_id && (
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onInspectExec(attr.exec_id!, 'trace');
            }}
            title={`View ${attr.wrapper_id} trace`}
            className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-violet-500/15 text-violet-300 border border-violet-500/30 hover:bg-violet-500/25 cursor-pointer"
          >
            trace:{attr.wrapper_id}
          </button>
        )}
      </div>
    );
  };

  const memPct = systemSummary
    ? Math.min(100, (systemSummary.used_memory_bytes / Math.max(1, systemSummary.total_memory_bytes)) * 100)
    : 0;
  const cpuPct = systemSummary ? Math.min(100, systemSummary.cpu_usage_percent) : 0;

  return (
    <div className="space-y-4">
      {/* System Telemetry Summary Banner */}
      <section className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
        <div className="dscr-card p-3 space-y-1.5">
          <div className="flex items-center justify-between text-xs">
            <span className="dscr-muted flex items-center gap-1.5">
              <Cpu className="w-3.5 h-3.5 text-[var(--accent)]" /> CPU Usage
            </span>
            <span className="font-mono font-semibold">
              {systemSummary ? `${systemSummary.cpu_usage_percent.toFixed(1)}%` : '—'}
            </span>
          </div>
          <div className="h-1.5 w-full rounded-full bg-[var(--surface-alt)] overflow-hidden">
            <div
              className="h-full rounded-full bg-[var(--accent)] transition-all"
              style={{ width: `${cpuPct}%` }}
            />
          </div>
          <div className="text-[11px] dscr-muted flex justify-between">
            <span>{systemSummary ? `${systemSummary.cpu_count} cores` : 'Sampling...'}</span>
            <span>
              Load:{' '}
              {systemSummary
                ? systemSummary.load_avg.map((v) => v.toFixed(2)).join(' / ')
                : '—'}
            </span>
          </div>
        </div>

        <div className="dscr-card p-3 space-y-1.5">
          <div className="flex items-center justify-between text-xs">
            <span className="dscr-muted flex items-center gap-1.5">
              <HardDrive className="w-3.5 h-3.5 text-sky-400" /> Memory
            </span>
            <span className="font-mono font-semibold">
              {systemSummary ? `${memPct.toFixed(1)}%` : '—'}
            </span>
          </div>
          <div className="h-1.5 w-full rounded-full bg-[var(--surface-alt)] overflow-hidden">
            <div
              className="h-full rounded-full bg-sky-400 transition-all"
              style={{ width: `${memPct}%` }}
            />
          </div>
          <div className="text-[11px] dscr-muted flex justify-between">
            <span>
              {systemSummary
                ? `${formatBytes(systemSummary.used_memory_bytes)} / ${formatBytes(systemSummary.total_memory_bytes)}`
                : '—'}
            </span>
            <span>
              Swap: {systemSummary ? formatBytes(systemSummary.used_swap_bytes) : '—'}
            </span>
          </div>
        </div>

        <div className="dscr-card p-3 space-y-1.5">
          <div className="flex items-center justify-between text-xs">
            <span className="dscr-muted flex items-center gap-1.5">
              <Layers className="w-3.5 h-3.5 text-emerald-400" /> Processes
            </span>
            <span className="font-mono font-semibold">
              {systemSummary ? systemSummary.process_count : '—'}
            </span>
          </div>
          <div className="text-[11px] dscr-muted flex justify-between pt-1">
            <span className="text-emerald-300 font-medium">
              {systemSummary ? `${systemSummary.supervised_process_count} supervised` : '—'}
            </span>
            <span>
              {systemSummary
                ? `${Math.max(0, systemSummary.process_count - systemSummary.supervised_process_count)} external`
                : '—'}
            </span>
          </div>
          <div className="text-[11px] dscr-muted">
            Host uptime: {systemSummary ? formatUptime(systemSummary.uptime_secs) : '—'}
          </div>
        </div>

        <div className="dscr-card p-3 flex flex-col justify-between gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs dscr-muted flex items-center gap-1.5">
              <Activity className="w-3.5 h-3.5 text-[var(--accent)]" /> Live Polling
            </span>
            <select
              aria-label="Auto-refresh interval"
              value={autoRefreshMs}
              onChange={(e) => setAutoRefreshMs(Number(e.target.value))}
              className="text-xs px-2 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
            >
              <option value={0}>Manual</option>
              <option value={2000}>Every 2s</option>
              <option value={5000}>Every 5s</option>
            </select>
          </div>
          <button
            type="button"
            onClick={() => {
              void fetchActiveView();
              if (selectedPid !== null) void fetchProcDetail();
            }}
            disabled={loading}
            className="w-full inline-flex items-center justify-center gap-1.5 text-xs px-2.5 py-1.5 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            {loading ? 'Sampling…' : 'Refresh Snapshot'}
          </button>
        </div>
      </section>

      {/* Sub-navigation & Scope Bar */}
      <section className="dscr-card p-3 flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              { id: 'top', label: 'Top', icon: <Activity className="w-3.5 h-3.5" /> },
              { id: 'ps', label: 'PS Table', icon: <ListTree className="w-3.5 h-3.5" /> },
              { id: 'lsof', label: 'LSOF (Files & Sockets)', icon: <FolderOpen className="w-3.5 h-3.5" /> },
              { id: 'proc', label: '/proc Inspector', icon: <FileText className="w-3.5 h-3.5" /> },
            ] as const
          ).map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => onSubTabChange(item.id)}
              className={`inline-flex items-center gap-1.5 text-xs px-3 py-1.5 rounded-md border cursor-pointer ${
                subTab === item.id
                  ? 'bg-[var(--accent)] text-slate-950 border-transparent font-semibold'
                  : 'border-[var(--border)] hover:bg-[var(--surface-alt)]'
              }`}
            >
              {item.icon}
              {item.label}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-3 text-xs">
          {filterExecId && (
            <span className="inline-flex items-center gap-1.5 px-2 py-1 rounded-full bg-violet-500/15 text-violet-300 border border-violet-500/35 font-mono text-[11px]">
              exec: {filterExecId}
              <button
                type="button"
                onClick={onClearExecFilter}
                className="hover:text-white cursor-pointer"
                title="Clear execution filter"
              >
                <X className="w-3 h-3" />
              </button>
            </span>
          )}
          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
            <input
              type="checkbox"
              checked={supervisedOnly}
              onChange={(e) => setSupervisedOnly(e.target.checked)}
            />
            Supervised only
          </label>
          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
            <input
              type="checkbox"
              checked={workspaceOnly}
              onChange={(e) => setWorkspaceOnly(e.target.checked)}
            />
            Workspace only
          </label>
        </div>
      </section>

      {error && (
        <div className="dscr-card p-3 border-rose-500/40 bg-rose-500/10 text-xs text-rose-300">
          {error}
        </div>
      )}

      {/* TOP VIEW */}
      {subTab === 'top' && (
        <section className="dscr-card p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-xs dscr-muted mr-1">Sort by:</span>
              {(['cpu', 'memory', 'io', 'fds', 'threads'] as const).map((key) => (
                <button
                  key={key}
                  type="button"
                  onClick={() => setTopSort(key)}
                  className={`text-xs px-2.5 py-1 rounded border uppercase cursor-pointer ${
                    topSort === key
                      ? 'bg-[var(--surface-alt)] text-[var(--accent)] border-[var(--accent)] font-semibold'
                      : 'border-[var(--border)] dscr-muted hover:text-[var(--text)]'
                  }`}
                >
                  {key}
                </button>
              ))}
            </div>
            <span className="text-[11px] dscr-muted">
              Showing top {topProcesses.length} process{topProcesses.length === 1 ? '' : 'es'}
            </span>
          </div>

          <div className="overflow-auto max-h-[calc(100vh-22rem)]">
            <table className="w-full text-left border-collapse text-xs">
              <thead className="sticky top-0 bg-[var(--surface)] z-10">
                <tr className="border-b border-[var(--border)] text-[11px] uppercase dscr-muted">
                  <th className="py-2 pr-3 font-medium">PID</th>
                  <th className="py-2 pr-3 font-medium">Process</th>
                  <th className="py-2 pr-3 font-medium">State</th>
                  <th className="py-2 pr-3 font-medium w-28">CPU %</th>
                  <th className="py-2 pr-3 font-medium w-32">Memory (RSS)</th>
                  <th className="py-2 pr-3 font-medium">I/O (R / W)</th>
                  <th className="py-2 pr-3 font-medium">Thr / FDs</th>
                  <th className="py-2 pr-3 font-medium">Attribution</th>
                  <th className="py-2 font-medium text-right">Inspect</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--border)]/60">
                {topProcesses.length === 0 ? (
                  <tr>
                    <td colSpan={9} className="py-6 text-center dscr-muted">
                      No matching processes found.
                    </td>
                  </tr>
                ) : (
                  topProcesses.map((p) => (
                    <tr
                      key={p.pid}
                      onClick={() => onSelectPid(p.pid, true)}
                      className={`hover:bg-[var(--surface-alt)]/70 cursor-pointer ${
                        selectedPid === p.pid ? 'bg-[var(--surface-alt)]' : ''
                      }`}
                    >
                      <td className="py-2 pr-3 font-mono font-semibold whitespace-nowrap">
                        {p.pid}
                        {p.ppid ? (
                          <span className="block text-[10px] dscr-muted font-normal">
                            ppid {p.ppid}
                          </span>
                        ) : null}
                      </td>
                      <td className="py-2 pr-3 max-w-[280px]">
                        <div className="font-mono font-medium truncate">{p.name}</div>
                        <div className="text-[11px] dscr-muted font-mono truncate">
                          {p.command.join(' ') || p.exe || '—'}
                        </div>
                        {p.listening_ports.length > 0 && (
                          <div className="flex flex-wrap gap-1 mt-1">
                            {p.listening_ports.map((lp) => (
                              <span
                                key={`${lp.protocol}-${lp.port}`}
                                className="inline-flex items-center gap-0.5 text-[10px] px-1.5 py-0.2 rounded bg-sky-500/15 text-sky-300 border border-sky-500/30"
                              >
                                <Globe className="w-2.5 h-2.5" /> :{lp.port}
                              </span>
                            ))}
                          </div>
                        )}
                      </td>
                      <td className="py-2 pr-3 whitespace-nowrap">
                        <span
                          className={`text-[10px] px-1.5 py-0.5 rounded border ${stateBadgeClass(p.state)}`}
                        >
                          {p.state}
                        </span>
                      </td>
                      <td className="py-2 pr-3 font-mono">
                        <div>{p.cpu_percent.toFixed(1)}%</div>
                        <div className="h-1 w-20 rounded bg-[var(--surface-alt)] mt-1 overflow-hidden">
                          <div
                            className="h-full bg-[var(--accent)]"
                            style={{ width: `${Math.min(100, p.cpu_percent)}%` }}
                          />
                        </div>
                      </td>
                      <td className="py-2 pr-3 font-mono whitespace-nowrap">
                        <div>{formatBytes(p.rss_bytes)}</div>
                        <div className="text-[10px] dscr-muted">{p.mem_percent.toFixed(2)}%</div>
                      </td>
                      <td className="py-2 pr-3 font-mono text-[11px] whitespace-nowrap dscr-muted">
                        {formatBytes(p.read_bytes)} / {formatBytes(p.written_bytes)}
                      </td>
                      <td className="py-2 pr-3 font-mono whitespace-nowrap">
                        {p.threads} / {p.fd_count}
                      </td>
                      <td className="py-2 pr-3">{renderAttribution(p.attribution)}</td>
                      <td className="py-2 text-right whitespace-nowrap">
                        <div className="inline-flex items-center gap-1">
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              onSelectPid(p.pid, true);
                            }}
                            className="text-[11px] px-2 py-0.5 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                          >
                            /proc
                          </button>
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              setLsofPidInput(String(p.pid));
                              onSubTabChange('lsof');
                            }}
                            className="text-[11px] px-2 py-0.5 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                          >
                            lsof
                          </button>
                        </div>
                      </td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </section>
      )}

      {/* PS VIEW */}
      {subTab === 'ps' && (
        <section className="dscr-card p-4 space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <div className="relative flex-1 min-w-[200px]">
              <Search className="w-3.5 h-3.5 dscr-muted absolute left-2.5 top-2.5" />
              <input
                type="text"
                placeholder="Search by process name, command, or PID..."
                value={psSearch}
                onChange={(e) => setPsSearch(e.target.value)}
                className="w-full text-xs pl-8 pr-3 py-1.5 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
              />
            </div>
            <select
              aria-label="Filter by process state"
              value={psStateFilter}
              onChange={(e) => setPsStateFilter(e.target.value)}
              className="text-xs px-2.5 py-1.5 rounded-md bg-[var(--surface-alt)] border border-[var(--border)]"
            >
              <option value="">All states</option>
              <option value="Run">Running</option>
              <option value="Sleep">Sleeping</option>
              <option value="Idle">Idle</option>
              <option value="Zombie">Zombie</option>
            </select>
            <span className="text-[11px] dscr-muted">
              {psProcesses.length} of {psTotal} processes
            </span>
          </div>

          <div className="overflow-auto max-h-[calc(100vh-22rem)]">
            <table className="w-full text-left border-collapse text-xs">
              <thead className="sticky top-0 bg-[var(--surface)] z-10">
                <tr className="border-b border-[var(--border)] text-[11px] uppercase dscr-muted">
                  {(
                    [
                      ['pid', 'PID'],
                      ['name', 'Command'],
                      ['cpu', 'CPU %'],
                      ['rss', 'RSS'],
                      ['vsz', 'VSZ'],
                      ['threads', 'Thr'],
                      ['fds', 'FDs'],
                    ] as const
                  ).map(([col, label]) => (
                    <th key={col} className="py-2 pr-3 font-medium">
                      <button
                        type="button"
                        onClick={() => togglePsSort(col)}
                        className="inline-flex items-center gap-1 hover:text-[var(--text)] cursor-pointer uppercase"
                      >
                        {label}
                        {psSort === col &&
                          (psOrder === 'desc' ? (
                            <ArrowDown className="w-3 h-3 text-[var(--accent)]" />
                          ) : (
                            <ArrowUp className="w-3 h-3 text-[var(--accent)]" />
                          ))}
                      </button>
                    </th>
                  ))}
                  <th className="py-2 pr-3 font-medium">State</th>
                  <th className="py-2 pr-3 font-medium">Attribution</th>
                  <th className="py-2 font-medium text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--border)]/60">
                {psProcesses.length === 0 ? (
                  <tr>
                    <td colSpan={10} className="py-6 text-center dscr-muted">
                      No processes match the current filter.
                    </td>
                  </tr>
                ) : (
                  psProcesses.map((p) => (
                    <tr
                      key={p.pid}
                      onClick={() => onSelectPid(p.pid, true)}
                      className="hover:bg-[var(--surface-alt)]/70 cursor-pointer"
                    >
                      <td className="py-2 pr-3 font-mono font-semibold whitespace-nowrap">
                        {p.pid}
                      </td>
                      <td className="py-2 pr-3 max-w-[320px]">
                        <div className="font-mono font-medium truncate">{p.name}</div>
                        <div className="text-[11px] dscr-muted font-mono truncate">
                          {p.command.join(' ') || p.exe || '—'}
                        </div>
                      </td>
                      <td className="py-2 pr-3 font-mono">{p.cpu_percent.toFixed(1)}%</td>
                      <td className="py-2 pr-3 font-mono whitespace-nowrap">
                        {formatBytes(p.rss_bytes)}
                      </td>
                      <td className="py-2 pr-3 font-mono whitespace-nowrap dscr-muted">
                        {formatBytes(p.vsz_bytes)}
                      </td>
                      <td className="py-2 pr-3 font-mono">{p.threads}</td>
                      <td className="py-2 pr-3 font-mono">{p.fd_count}</td>
                      <td className="py-2 pr-3">
                        <span
                          className={`text-[10px] px-1.5 py-0.5 rounded border ${stateBadgeClass(p.state)}`}
                        >
                          {p.state}
                        </span>
                      </td>
                      <td className="py-2 pr-3">{renderAttribution(p.attribution)}</td>
                      <td className="py-2 text-right whitespace-nowrap">
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onSelectPid(p.pid, true);
                          }}
                          className="text-[11px] px-2 py-0.5 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                        >
                          /proc
                        </button>
                      </td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </section>
      )}

      {/* LSOF VIEW */}
      {subTab === 'lsof' && (
        <section className="dscr-card p-4 space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <div className="flex flex-wrap items-center gap-1">
              {(['', 'socket', 'file', 'pipe', 'anon_inode', 'device'] as const).map((k) => (
                <button
                  key={k || 'all'}
                  type="button"
                  onClick={() => setLsofKind(k)}
                  className={`text-xs px-2.5 py-1 rounded border cursor-pointer ${
                    lsofKind === k
                      ? 'bg-[var(--surface-alt)] text-[var(--accent)] border-[var(--accent)] font-semibold'
                      : 'border-[var(--border)] dscr-muted hover:text-[var(--text)]'
                  }`}
                >
                  {k || 'all'}
                </button>
              ))}
            </div>
            <input
              type="text"
              placeholder="PID"
              value={lsofPidInput}
              onChange={(e) => setLsofPidInput(e.target.value)}
              className="w-24 text-xs px-2.5 py-1.5 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
            />
            <div className="relative flex-1 min-w-[180px]">
              <Search className="w-3.5 h-3.5 dscr-muted absolute left-2.5 top-2.5" />
              <input
                type="text"
                placeholder="Filter by path, IP, or port..."
                value={lsofPath}
                onChange={(e) => setLsofPath(e.target.value)}
                className="w-full text-xs pl-8 pr-3 py-1.5 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
              />
            </div>
            <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer select-none">
              <input
                type="checkbox"
                checked={lsofListeningOnly}
                onChange={(e) => setLsofListeningOnly(e.target.checked)}
              />
              Listening only
            </label>
            <span className="text-[11px] dscr-muted">{lsofTotal} descriptors</span>
          </div>

          <div className="overflow-auto max-h-[calc(100vh-22rem)]">
            <table className="w-full text-left border-collapse text-xs">
              <thead className="sticky top-0 bg-[var(--surface)] z-10">
                <tr className="border-b border-[var(--border)] text-[11px] uppercase dscr-muted">
                  <th className="py-2 pr-3 font-medium">PID</th>
                  <th className="py-2 pr-3 font-medium">Process</th>
                  <th className="py-2 pr-3 font-medium">FD</th>
                  <th className="py-2 pr-3 font-medium">Kind</th>
                  <th className="py-2 pr-3 font-medium">Target / Socket Endpoint</th>
                  <th className="py-2 pr-3 font-medium">Pos / Flags</th>
                  <th className="py-2 font-medium">Attribution</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--border)]/60">
                {lsofEntries.length === 0 ? (
                  <tr>
                    <td colSpan={7} className="py-6 text-center dscr-muted">
                      No open file descriptors match the current filter.
                    </td>
                  </tr>
                ) : (
                  lsofEntries.map((entry, idx) => (
                    <tr
                      key={`${entry.pid}-${entry.fd}-${idx}`}
                      onClick={() => onSelectPid(entry.pid, true)}
                      className="hover:bg-[var(--surface-alt)]/70 cursor-pointer"
                    >
                      <td className="py-1.5 pr-3 font-mono font-semibold">{entry.pid}</td>
                      <td className="py-1.5 pr-3 font-mono">{entry.comm}</td>
                      <td className="py-1.5 pr-3 font-mono dscr-muted">{entry.fd}</td>
                      <td className="py-1.5 pr-3">
                        <span
                          className={`text-[10px] px-1.5 py-0.5 rounded border ${kindBadgeClass(entry.kind)}`}
                        >
                          {entry.kind}
                        </span>
                      </td>
                      <td className="py-1.5 pr-3 font-mono max-w-[420px]">
                        {entry.socket ? (
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-[10px] uppercase px-1.5 py-0.2 rounded bg-sky-500/20 text-sky-300">
                              {entry.socket.protocol}
                            </span>
                            <span>
                              {entry.socket.local_addr}
                              {entry.socket.remote_addr ? ` → ${entry.socket.remote_addr}` : ''}
                            </span>
                            <span className="text-[10px] px-1.5 py-0.2 rounded bg-[var(--surface-alt)] border border-[var(--border)]">
                              {entry.socket.state}
                            </span>
                          </div>
                        ) : (
                          <span className="break-all">{entry.target}</span>
                        )}
                      </td>
                      <td className="py-1.5 pr-3 font-mono text-[11px] dscr-muted whitespace-nowrap">
                        {entry.pos !== undefined && entry.pos !== null ? `pos:${entry.pos}` : '—'}
                        {entry.flags ? ` · ${entry.flags}` : ''}
                      </td>
                      <td className="py-1.5">{renderAttribution(entry.attribution)}</td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </section>
      )}

      {/* /proc DEEP INSPECTOR VIEW */}
      {subTab === 'proc' && (
        <div className="space-y-4">
          <section className="dscr-card p-3 flex flex-wrap items-center justify-between gap-2">
            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (/^\d+$/.test(pidJumpInput.trim())) {
                  onSelectPid(Number(pidJumpInput.trim()), false);
                }
              }}
              className="flex items-center gap-2"
            >
              <span className="text-xs font-mono dscr-muted">/proc/</span>
              <input
                type="text"
                placeholder="Enter PID..."
                value={pidJumpInput}
                onChange={(e) => setPidJumpInput(e.target.value)}
                className="w-28 text-xs px-2.5 py-1.5 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
              />
              <button
                type="submit"
                className="text-xs px-3 py-1.5 rounded-md bg-[var(--accent)] text-slate-950 font-semibold cursor-pointer"
              >
                Inspect PID
              </button>
            </form>

            <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer select-none">
              <input
                type="checkbox"
                checked={procIncludeEnv}
                onChange={(e) => setProcIncludeEnv(e.target.checked)}
              />
              <KeyRound className="w-3.5 h-3.5 text-amber-300" />
              Include redacted /proc/environ
            </label>
          </section>

          {execTrackedPids.length > 0 && (
            <section className="dscr-card p-3 space-y-2">
              <div className="text-xs font-semibold flex items-center gap-1.5">
                <ListTree className="w-3.5 h-3.5 text-[var(--accent)]" />
                Tracked Execution PID Tree ({execTrackedPids.length})
              </div>
              <div className="flex flex-wrap gap-1.5">
                {execTrackedPids.map((rec) => (
                  <button
                    key={`${rec.exec_id}-${rec.pid}`}
                    type="button"
                    onClick={() => onSelectPid(rec.pid, false)}
                    className={`inline-flex items-center gap-1.5 text-xs font-mono px-2.5 py-1 rounded-md border cursor-pointer ${
                      selectedPid === rec.pid
                        ? 'bg-[var(--accent)] text-slate-950 border-transparent font-semibold'
                        : 'bg-[var(--surface-alt)] border-[var(--border)] hover:border-[var(--accent)]'
                    }`}
                  >
                    <span>PID {rec.pid}</span>
                    <span className="text-[10px] opacity-80">
                      {rec.role}
                      {rec.comm ? ` · ${rec.comm}` : ''}
                    </span>
                    <span
                      className={`w-1.5 h-1.5 rounded-full ${
                        rec.alive ? 'bg-emerald-400' : 'bg-slate-500'
                      }`}
                      title={rec.alive ? 'Alive' : 'Exited'}
                    />
                  </button>
                ))}
              </div>
            </section>
          )}

          {procError && (
            <div className="dscr-card p-4 border-rose-500/40 bg-rose-500/10 text-xs text-rose-300">
              {procError}
            </div>
          )}

          {!procSnap && !procError && (
            <div className="dscr-card p-6 text-xs dscr-muted">
              Enter a PID above or click any process from the <strong>Top</strong>, <strong>PS</strong>, or{' '}
              <strong>LSOF</strong> tabs to inspect its live <code>/proc</code> state, I/O counters, limits,
              open descriptors, and redacted environment.
            </div>
          )}

          {procSnap && (
            <div className="space-y-4">
              {/* Header & Attribution Card */}
              <section className="dscr-card p-4 space-y-3">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="space-y-1 min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <h2 className="text-base font-semibold font-mono">
                        {procSnap.comm || '(unknown)'}
                      </h2>
                      <span className="text-xs font-mono px-2 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]">
                        PID {procSnap.pid}
                      </span>
                      {procSnap.stat?.ppid !== undefined && procSnap.stat.ppid !== null && (
                        <button
                          type="button"
                          onClick={() => onSelectPid(procSnap.stat!.ppid!, false)}
                          className="text-xs font-mono px-2 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                        >
                          PPID {procSnap.stat.ppid}
                        </button>
                      )}
                      {procSnap.stat?.state && (
                        <span
                          className={`text-[11px] px-2 py-0.5 rounded border ${stateBadgeClass(procSnap.stat.state)}`}
                        >
                          State {procSnap.stat.state}
                        </span>
                      )}
                    </div>
                    <div className="text-xs font-mono dscr-muted break-all">
                      {procSnap.command.join(' ') || '—'}
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                    {procSnap.attribution.exec_id && (
                      <>
                        <button
                          type="button"
                          onClick={() => onInspectExec(procSnap.attribution.exec_id!, 'live')}
                          className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                        >
                          <Terminal className="w-3.5 h-3.5" /> Terminal &amp; Logs
                        </button>
                        {procSnap.attribution.wrapper_id && (
                          <button
                            type="button"
                            onClick={() => onInspectExec(procSnap.attribution.exec_id!, 'trace')}
                            className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-violet-500/15 text-violet-300 border border-violet-500/35 cursor-pointer"
                          >
                            Trace ({procSnap.attribution.wrapper_id})
                          </button>
                        )}
                      </>
                    )}
                    {procSnap.attribution.graph_id && (
                      <button
                        type="button"
                        onClick={() => onInspectGraph(procSnap.attribution.graph_id!)}
                        className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                      >
                        <GitBranch className="w-3.5 h-3.5" /> Graph
                      </button>
                    )}
                    {procSnap.attribution.managed && procSnap.attribution.exec_id && (
                      <>
                        <button
                          type="button"
                          disabled={signalBusy}
                          onClick={() =>
                            void handleSendSignal(procSnap.attribution.exec_id!, 'SIGTERM')
                          }
                          className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-amber-500/15 text-amber-300 border border-amber-500/35 cursor-pointer disabled:opacity-50"
                        >
                          <Square className="w-3 h-3" /> SIGTERM
                        </button>
                        <button
                          type="button"
                          disabled={signalBusy}
                          onClick={() =>
                            void handleSendSignal(procSnap.attribution.exec_id!, 'SIGKILL')
                          }
                          className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-rose-500/15 text-rose-300 border border-rose-500/35 cursor-pointer disabled:opacity-50"
                        >
                          SIGKILL
                        </button>
                      </>
                    )}
                  </div>
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-2 text-xs pt-2 border-t border-[var(--border)]">
                  <div>
                    <span className="dscr-muted block text-[11px]">Executable</span>
                    <span className="font-mono break-all">{procSnap.exe ?? '—'}</span>
                  </div>
                  <div>
                    <span className="dscr-muted block text-[11px]">Working Directory</span>
                    <span className="font-mono break-all">{procSnap.cwd ?? '—'}</span>
                  </div>
                  <div>
                    <span className="dscr-muted block text-[11px]">Descriptors / Threads</span>
                    <span className="font-mono">
                      {procSnap.fd_count} fds · {procSnap.thread_ids.length || procSnap.stat?.num_threads || 1} threads
                    </span>
                  </div>
                  <div>
                    <span className="dscr-muted block text-[11px]">OOM Score / Attribution</span>
                    <span className="font-mono">
                      oom:{procSnap.oom_score ?? '—'} (adj {procSnap.oom_score_adj ?? '—'}) ·{' '}
                      {procSnap.attribution.managed
                        ? `${procSnap.attribution.role} (${procSnap.attribution.created_by ?? 'supervised'})`
                        : 'unmanaged'}
                    </span>
                  </div>
                </div>
              </section>

              {/* Above-the-fold /proc Detail Tabs */}
              <div className="flex flex-wrap items-center gap-1.5 border-b border-[var(--border)] pb-2">
                {(
                  [
                    { id: 'overview' as const, label: 'Overview & I/O', badge: null },
                    { id: 'fds' as const, label: 'Open Files (LSOF)', badge: procLsof.length },
                    { id: 'status' as const, label: 'Status & Limits', badge: procSnap.limits.length || null },
                    { id: 'environ' as const, label: 'Environment (Redacted)', badge: null },
                  ] as const
                ).map((t) => (
                  <button
                    key={t.id}
                    type="button"
                    onClick={() => {
                      setProcDetailTab(t.id);
                      if (t.id === 'environ' && !procIncludeEnv) {
                        setProcIncludeEnv(true);
                      }
                    }}
                    className={`inline-flex items-center gap-1.5 text-xs px-3 py-1.5 rounded-md border cursor-pointer ${
                      procDetailTab === t.id
                        ? 'bg-[var(--accent)] text-slate-950 border-transparent font-semibold'
                        : 'border-[var(--border)] bg-[var(--surface)] hover:bg-[var(--surface-alt)]'
                    }`}
                  >
                    <span>{t.label}</span>
                    {t.badge !== null && (
                      <span
                        className={`text-[10px] px-1.5 py-0.2 rounded-full font-mono ${
                          procDetailTab === t.id
                            ? 'bg-slate-950/20 text-slate-950'
                            : 'bg-[var(--surface-alt)] dscr-muted'
                        }`}
                      >
                        {t.badge}
                      </span>
                    )}
                  </button>
                ))}
              </div>

              {/* I/O Stats + Cgroup + Threads */}
              {procDetailTab === 'overview' && (
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                <section className="dscr-card p-4 space-y-2">
                  <h3 className="text-xs font-semibold uppercase tracking-wider dscr-muted">
                    /proc/{procSnap.pid}/io
                  </h3>
                  {procSnap.io ? (
                    <div className="grid grid-cols-2 sm:grid-cols-3 gap-2 text-xs">
                      {[
                        ['Read Chars (rchar)', formatBytes(procSnap.io.rchar)],
                        ['Write Chars (wchar)', formatBytes(procSnap.io.wchar)],
                        ['Storage Read', formatBytes(procSnap.io.read_bytes)],
                        ['Storage Write', formatBytes(procSnap.io.write_bytes)],
                        ['Read Syscalls', String(procSnap.io.syscr)],
                        ['Write Syscalls', String(procSnap.io.syscw)],
                      ].map(([label, val]) => (
                        <div
                          key={label}
                          className="p-2 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
                        >
                          <div className="text-[10px] dscr-muted">{label}</div>
                          <div className="font-mono font-semibold mt-0.5">{val}</div>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <p className="text-xs dscr-muted">I/O counters unavailable (permission or OS restriction).</p>
                  )}
                </section>

                <section className="dscr-card p-4 space-y-2">
                  <h3 className="text-xs font-semibold uppercase tracking-wider dscr-muted">
                    Threads &amp; Cgroups
                  </h3>
                  <div className="space-y-2 text-xs">
                    <div>
                      <div className="text-[11px] dscr-muted mb-1">
                        Thread IDs ({procSnap.thread_ids.length})
                      </div>
                      <div className="flex flex-wrap gap-1 max-h-20 overflow-auto">
                        {procSnap.thread_ids.slice(0, 40).map((tid) => (
                          <span
                            key={tid}
                            className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
                          >
                            {tid}
                          </span>
                        ))}
                        {procSnap.thread_ids.length > 40 && (
                          <span className="text-[11px] dscr-muted">
                            +{procSnap.thread_ids.length - 40} more
                          </span>
                        )}
                      </div>
                    </div>
                    <div>
                      <div className="text-[11px] dscr-muted mb-1">Cgroup</div>
                      <div className="font-mono text-[11px] p-2 rounded bg-[var(--surface-alt)] border border-[var(--border)] max-h-24 overflow-auto space-y-0.5">
                        {procSnap.cgroup.length > 0 ? (
                          procSnap.cgroup.map((line, i) => <div key={i}>{line}</div>)
                        ) : (
                          <span className="dscr-muted">—</span>
                        )}
                      </div>
                    </div>
                  </div>
                </section>
              </div>
              )}

              {/* Embedded LSOF for this PID */}
              {procDetailTab === 'fds' && (
              <section className="dscr-card p-4 space-y-2">
                <div className="flex items-center justify-between">
                  <h3 className="text-xs font-semibold uppercase tracking-wider dscr-muted">
                    Open File Descriptors &amp; Sockets ({procLsof.length})
                  </h3>
                  <button
                    type="button"
                    onClick={() => {
                      setLsofPidInput(String(procSnap.pid));
                      onSubTabChange('lsof');
                    }}
                    className="text-[11px] text-[var(--accent)] hover:underline cursor-pointer"
                  >
                    Open in full LSOF view →
                  </button>
                </div>
                {procLsof.length === 0 ? (
                  <p className="text-xs dscr-muted">No readable file descriptors.</p>
                ) : (
                  <div className="overflow-x-auto max-h-64 overflow-y-auto">
                    <table className="w-full text-left border-collapse text-xs">
                      <thead>
                        <tr className="border-b border-[var(--border)] text-[10px] uppercase dscr-muted">
                          <th className="py-1.5 pr-3">FD</th>
                          <th className="py-1.5 pr-3">Kind</th>
                          <th className="py-1.5 pr-3">Target / Socket</th>
                          <th className="py-1.5">Pos / Flags</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-[var(--border)]/50">
                        {procLsof.map((fd, i) => (
                          <tr key={`${fd.fd}-${i}`}>
                            <td className="py-1 pr-3 font-mono">{fd.fd}</td>
                            <td className="py-1 pr-3">
                              <span
                                className={`text-[10px] px-1.5 py-0.2 rounded border ${kindBadgeClass(fd.kind)}`}
                              >
                                {fd.kind}
                              </span>
                            </td>
                            <td className="py-1 pr-3 font-mono break-all">
                              {fd.socket
                                ? `${fd.socket.protocol.toUpperCase()} ${fd.socket.local_addr}${
                                    fd.socket.remote_addr ? ` → ${fd.socket.remote_addr}` : ''
                                  } [${fd.socket.state}]`
                                : fd.target}
                            </td>
                            <td className="py-1 font-mono text-[11px] dscr-muted whitespace-nowrap">
                              {fd.pos ?? '—'} {fd.flags ? `(${fd.flags})` : ''}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}
              </section>
              )}

              {/* /proc/<pid>/status & /proc/<pid>/limits */}
              {procDetailTab === 'status' && (
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                <section className="dscr-card p-4 space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <h3 className="text-xs font-semibold uppercase tracking-wider dscr-muted">
                      /proc/{procSnap.pid}/status
                    </h3>
                    <input
                      type="text"
                      placeholder="Filter keys..."
                      value={procStatusSearch}
                      onChange={(e) => setProcStatusSearch(e.target.value)}
                      className="text-[11px] px-2 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono w-40"
                    />
                  </div>
                  <div className="max-h-72 overflow-y-auto divide-y divide-[var(--border)]/50 text-xs font-mono">
                    {filteredStatusEntries.map(([k, v]) => (
                      <div key={k} className="py-1 flex justify-between gap-3">
                        <span className="dscr-muted shrink-0">{k}</span>
                        <span className="text-right break-all">{v}</span>
                      </div>
                    ))}
                  </div>
                </section>

                <section className="dscr-card p-4 space-y-2">
                  <h3 className="text-xs font-semibold uppercase tracking-wider dscr-muted">
                    /proc/{procSnap.pid}/limits
                  </h3>
                  {procSnap.limits.length === 0 ? (
                    <p className="text-xs dscr-muted">Resource limits unavailable.</p>
                  ) : (
                    <div className="max-h-72 overflow-y-auto">
                      <table className="w-full text-left border-collapse text-xs">
                        <thead>
                          <tr className="border-b border-[var(--border)] text-[10px] uppercase dscr-muted">
                            <th className="py-1 pr-2">Resource</th>
                            <th className="py-1 pr-2">Soft</th>
                            <th className="py-1 pr-2">Hard</th>
                            <th className="py-1">Units</th>
                          </tr>
                        </thead>
                        <tbody className="divide-y divide-[var(--border)]/50 font-mono text-[11px]">
                          {procSnap.limits.map((lim) => (
                            <tr key={lim.resource}>
                              <td className="py-1 pr-2 font-sans">{lim.resource}</td>
                              <td className="py-1 pr-2">{lim.soft}</td>
                              <td className="py-1 pr-2">{lim.hard}</td>
                              <td className="py-1 dscr-muted">{lim.units ?? ''}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                </section>
              </div>
              )}

              {/* Redacted Environment */}
              {procDetailTab === 'environ' && (
                <section className="dscr-card p-4 space-y-2">
                  <h3 className="text-xs font-semibold uppercase tracking-wider dscr-muted flex items-center gap-1.5">
                    <KeyRound className="w-3.5 h-3.5 text-amber-300" />
                    /proc/{procSnap.pid}/environ (Policy-Redacted)
                  </h3>
                  {procSnap.environ && Object.keys(procSnap.environ).length > 0 ? (
                    <div className="max-h-64 overflow-y-auto divide-y divide-[var(--border)]/50 text-xs font-mono">
                      {Object.entries(procSnap.environ).map(([k, v]) => (
                        <div key={k} className="py-1 flex justify-between gap-4">
                          <span className="text-[var(--accent)] shrink-0">{k}</span>
                          <span
                            className={`break-all text-right ${
                              v.startsWith('[REDACTED:') ? 'text-amber-300' : ''
                            }`}
                          >
                            {v}
                          </span>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <p className="text-xs dscr-muted">
                      Environment unavailable or empty (may require same-user permissions).
                    </p>
                  )}
                </section>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
