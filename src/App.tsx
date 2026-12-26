import React, { useCallback, useEffect, useState } from 'react';
import { Bot, Check, GitBranch, History, KeyRound, Layers, Lock, ShieldAlert, Terminal, X } from 'lucide-react';
import {
  api,
  ensureConnectionMode,
  getApiBase,
  resetDemoData,
  type ConnectionMode,
  type EnvironmentSnapshot,
  type HealthResponse,
  type PresetCommand,
  type ProviderStatus,
} from './api/client';
import { themes } from './themes.js';
import { TopBar } from './components/TopBar';
import { EnvironmentView } from './components/EnvironmentView';
import { GraphView } from './components/GraphView';
import { TerminalView } from './components/TerminalView';
import { ApprovalQueue } from './components/ApprovalQueue';
import { AuditTimeline } from './components/AuditTimeline';
import { ChatPanel } from './components/ChatPanel';

type Tab = 'environment' | 'graph' | 'terminal' | 'approvals' | 'audit' | 'chat';

export const App: React.FC = () => {
  const [themeId, setThemeId] = useState<string>(() => {
    const saved =
      localStorage.getItem('dscr:theme') || localStorage.getItem('cognotik:theme');
    if (saved && themes.some((t) => t.id === saved)) return saved;
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  });
  const [tab, setTab] = useState<Tab>('environment');
  const [mode, setMode] = useState<ConnectionMode>('demo');
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [workspaces, setWorkspaces] = useState<string[]>([]);
  const [workspace, setWorkspace] = useState<string>('');
  const [env, setEnv] = useState<EnvironmentSnapshot | null>(null);
  const [presets, setPresets] = useState<PresetCommand[]>([]);
  const [providers, setProviders] = useState<ProviderStatus[]>([]);
  const [chatAvailable, setChatAvailable] = useState(false);
  const [selectedExecId, setSelectedExecId] = useState<string | null>(null);
  const [selectedGraphId, setSelectedGraphId] = useState<string | null>(null);
  const [dismissedApprovalIds, setDismissedApprovalIds] = useState<string[]>([]);
  const [loginInput, setLoginInput] = useState('');
  const [loginError, setLoginError] = useState<string | null>(() => {
    if (typeof window === 'undefined') return null;
    const params = new URLSearchParams(window.location.search);
    if (params.get('auth_error') === 'invalid_otp') {
      return 'That one-time login link is invalid or has already been used.';
    }
    return null;
  });
  const [loginBusy, setLoginBusy] = useState(false);

  useEffect(() => {
    const spec = themes.find((t) => t.id === themeId) ?? themes[0];
    document.documentElement.dataset.theme = spec.id;
    document.documentElement.style.colorScheme = spec.colorScheme;
    localStorage.setItem('dscr:theme', spec.id);
    localStorage.setItem('cognotik:theme', spec.id);
  }, [themeId]);

  const refreshAll = useCallback(async (wsOverride?: string) => {
    try {
      const connMode = await ensureConnectionMode();
      setMode(connMode);
      const h = await api.health();
      setHealth(h);
      if (connMode !== 'demo' && !h.authenticated) {
        return;
      }
      const [wsRes, chatRes] = await Promise.all([
        api.workspaces(),
        api.chatProviders(),
      ]);
      setWorkspaces(wsRes.workspaces);
      setProviders(chatRes.providers);
      setChatAvailable(chatRes.available);
      const activeWs = wsOverride ?? (workspace || h.default_workspace || wsRes.workspaces[0] || '.');
      if (!workspace) setWorkspace(activeWs);

      const [envSnap, presetRes] = await Promise.all([
        api.inspectEnvironment(activeWs, true),
        api.presets(activeWs),
      ]);
      setEnv(envSnap);
      setPresets(presetRes.presets);
    } catch {
      // daemon may be restarting
    }
  }, [workspace]);

  const handleLogin = async (e: React.FormEvent) => {
    e.preventDefault();
    const raw = loginInput.trim();
    if (!raw) return;
    setLoginBusy(true);
    setLoginError(null);
    try {
      const body = raw.startsWith('dscr_human_') ? { token: raw } : { otp: raw };
      await api.login(body);
      setLoginInput('');
      if (window.location.search.includes('auth_error=')) {
        window.history.replaceState({}, '', '/');
      }
      await refreshAll();
    } catch (err) {
      setLoginError(err instanceof Error ? err.message : 'Authentication failed');
    } finally {
      setLoginBusy(false);
    }
  };

  const handleLogout = async () => {
    await api.logout();
    setEnv(null);
    setWorkspaces([]);
    await refreshAll();
  };

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  // Live SSE auto-refresh (only when connected to a real authenticated dscr daemon)
  useEffect(() => {
    if (!workspace || mode === 'demo' || !health?.authenticated) return;
    const es = new EventSource(
      `${getApiBase()}/api/v1/events/stream?after_event=${env?.latest_event_seq ?? 0}&workspace=${encodeURIComponent(workspace)}`
    );
    es.addEventListener('event', () => {
      void refreshAll(workspace);
    });
    return () => es.close();
  }, [workspace, mode, health?.authenticated]);

  const navItems: { id: Tab; label: string; icon: React.ReactNode; badge?: number }[] = [
    { id: 'environment', label: 'Environment', icon: <Layers className="w-4 h-4" /> },
    { id: 'graph', label: 'Execution Graph', icon: <GitBranch className="w-4 h-4" /> },
    { id: 'terminal', label: 'Terminal & Logs', icon: <Terminal className="w-4 h-4" /> },
    {
      id: 'approvals',
      label: 'Approvals & Policy',
      icon: <ShieldAlert className="w-4 h-4" />,
      badge: env?.pending_approvals.length,
    },
    { id: 'audit', label: 'Audit Journal', icon: <History className="w-4 h-4" /> },
    {
      id: 'chat',
      label: chatAvailable ? 'Agent Chat' : 'Agent Chat (Setup)',
      icon: <Bot className="w-4 h-4" />,
    },
  ];

  return (
    <div className="min-h-screen flex flex-col">
      <TopBar
        health={health}
        mode={mode}
        workspaces={workspaces}
        workspace={workspace}
        onWorkspaceChange={(ws) => {
          setWorkspace(ws);
          setSelectedGraphId(null);
          void refreshAll(ws);
        }}
        pendingApprovals={env?.pending_approvals.length ?? 0}
        themeId={themeId}
        onSelectTheme={setThemeId}
        onOpenApprovals={() => setTab('approvals')}
        onResetDemo={() => {
          resetDemoData();
          void refreshAll();
        }}
        onLogout={mode !== 'demo' && health?.authenticated ? () => void handleLogout() : undefined}
      />

      {mode !== 'demo' && health && !health.authenticated ? (
        <main className="flex-1 flex items-center justify-center p-6">
          <div className="dscr-card max-w-md w-full p-6 space-y-4">
            <div className="flex items-center gap-2.5">
              <div className="p-2 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)]">
                <Lock className="w-5 h-5 text-[var(--accent)]" />
              </div>
              <div>
                <h1 className="text-base font-semibold">Root Session Required</h1>
                <p className="text-xs dscr-muted">
                  Deep Screen requires a one-time login link or human token to issue a browser session cookie.
                </p>
              </div>
            </div>
            <div className="text-xs p-3 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)] space-y-1.5">
              <div className="font-medium">How to log in:</div>
              <p className="dscr-muted">
                Open the one-time link printed by <code>dscr daemon start</code> (
                <code>http://127.0.0.1:7890/?otp=…</code>) to auto-login, or paste the one-time password / human token
                below.
              </p>
            </div>
            {loginError && (
              <div className="text-xs p-2.5 rounded-lg bg-rose-500/15 border border-rose-500/40 text-rose-300">
                {loginError}
              </div>
            )}
            <form onSubmit={handleLogin} className="space-y-3">
              <label className="block space-y-1">
                <span className="text-xs font-medium flex items-center gap-1.5">
                  <KeyRound className="w-3.5 h-3.5 text-[var(--accent)]" />
                  One-Time Password or Human Token
                </span>
                <input
                  type="password"
                  value={loginInput}
                  onChange={(e) => setLoginInput(e.target.value)}
                  placeholder="dscr_otp_... or dscr_human_..."
                  className="w-full text-xs px-3 py-2 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
                  autoFocus
                />
              </label>
              <button
                type="submit"
                disabled={loginBusy || !loginInput.trim()}
                className="w-full text-xs px-3 py-2 rounded-md bg-[var(--accent)] text-slate-950 font-semibold cursor-pointer disabled:opacity-50"
              >
                {loginBusy ? 'Verifying…' : 'Sign In & Exchange Session Cookie'}
              </button>
            </form>
          </div>
        </main>
      ) : (
        <>
          <nav className="flex items-center gap-1 overflow-x-auto border-b border-[var(--border)] bg-[var(--surface)] px-4 py-1.5">
        {navItems.map((item) => (
          <button
            key={item.id}
            onClick={() => setTab(item.id)}
            className={`inline-flex items-center gap-1.5 text-xs px-3 py-1.5 rounded-md cursor-pointer shrink-0 ${
              tab === item.id
                ? 'bg-[var(--surface-alt)] text-[var(--accent)] font-medium border border-[var(--border)]'
                : 'dscr-muted hover:text-[var(--text)]'
            }`}
          >
            {item.icon}
            <span>{item.label}</span>
            {item.badge ? (
              <span className="text-[10px] px-1.5 py-0.2 rounded-full bg-amber-500/20 text-amber-300">
                {item.badge}
              </span>
            ) : null}
          </button>
        ))}
      </nav>

          <main className="flex-1 flex flex-col p-4 max-w-7xl w-full mx-auto min-h-0">
        {tab === 'environment' && (
          <EnvironmentView
            env={env}
            presets={presets}
            workspace={workspace}
            onRefresh={() => void refreshAll(workspace)}
            onInspectExec={(id) => {
              setSelectedExecId(id);
              setTab('terminal');
            }}
            onInspectGraph={(gid) => {
              setSelectedGraphId(gid);
              setTab('graph');
            }}
          />
        )}
        {tab === 'graph' && (
          <GraphView
            workspace={workspace}
            selectedGraphId={selectedGraphId}
            onSelectGraph={setSelectedGraphId}
            onInspectExec={(id) => {
              setSelectedExecId(id);
              setTab('terminal');
            }}
          />
        )}
        {tab === 'terminal' && <TerminalView execId={selectedExecId} themeId={themeId} />}
        {tab === 'approvals' && (
          <ApprovalQueue workspace={workspace} onChanged={() => void refreshAll(workspace)} />
        )}
        {tab === 'audit' && <AuditTimeline workspace={workspace} />}
        {tab === 'chat' && (
          <ChatPanel
            workspace={workspace}
            providers={providers}
            pendingApprovals={env?.pending_approvals ?? []}
            onApprovalChanged={() => void refreshAll(workspace)}
          />
        )}
      </main>

      {/* Live Global Approval Notification Toast */}
      {env &&
        env.pending_approvals.filter((a) => !dismissedApprovalIds.includes(a.id)).length > 0 && (
          <div className="fixed bottom-4 right-4 z-50 max-w-md w-[calc(100vw-2rem)] space-y-2">
            {env.pending_approvals
              .filter((a) => !dismissedApprovalIds.includes(a.id))
              .slice(0, 3)
              .map((apr) => {
                const op = env.pending_operations.find((o) => o.id === apr.op_id);
                return (
                  <div
                    key={apr.id}
                    role="alert"
                    className="rounded-xl border border-amber-500/50 bg-[var(--surface)] shadow-2xl p-3.5 space-y-2 text-xs"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-center gap-1.5 font-semibold text-amber-300">
                        <ShieldAlert className="w-4 h-4 shrink-0" />
                        <span>Approval Required</span>
                      </div>
                      <button
                        onClick={() => setDismissedApprovalIds((prev) => [...prev, apr.id])}
                        aria-label="Dismiss notification"
                        className="p-0.5 rounded hover:bg-[var(--surface-alt)] cursor-pointer"
                      >
                        <X className="w-3.5 h-3.5" />
                      </button>
                    </div>
                    <div className="font-mono text-[11px] px-2 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)] truncate">
                      {op?.spec.command.join(' ') ?? apr.op_id}
                    </div>
                    <div className="text-[11px] dscr-muted">
                      Requested by <strong>{apr.requested_by}</strong> · {apr.reason}
                    </div>
                    <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                      <button
                        onClick={async () => {
                          await api.decideApproval(apr.id, true, 'Approved via notification', false);
                          void refreshAll(workspace);
                        }}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                      >
                        <Check className="w-3 h-3" /> Approve Once
                      </button>
                      <button
                        onClick={async () => {
                          await api.decideApproval(apr.id, true, 'Approved & saved rule', true);
                          void refreshAll(workspace);
                        }}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-sky-500/20 text-sky-300 border border-sky-500/40 cursor-pointer"
                      >
                        <Check className="w-3 h-3" /> Allow Always
                      </button>
                      <button
                        onClick={async () => {
                          await api.decideApproval(apr.id, false, 'Denied via notification', false);
                          void refreshAll(workspace);
                        }}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
                      >
                        <X className="w-3 h-3" /> Deny
                      </button>
                      <button
                        onClick={() => setTab('approvals')}
                        className="ml-auto text-[11px] text-[var(--accent)] hover:underline cursor-pointer"
                      >
                        Queue →
                      </button>
                    </div>
                  </div>
                );
              })}
          </div>
        )}
        </>
      )}
    </div>
  );
};
