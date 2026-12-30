import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  Bot,
  Check,
  ChevronRight,
  GitBranch,
  History,
  KeyRound,
  Layers,
  Link2,
  Lock,
  ShieldAlert,
  Terminal,
  X,
} from 'lucide-react';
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
import { ProcessInspector } from './components/ProcessInspector';
import { GraphView } from './components/GraphView';
import { TerminalView } from './components/TerminalView';
import { ApprovalQueue } from './components/ApprovalQueue';
import { AuditTimeline } from './components/AuditTimeline';
import { ChatPanel } from './components/ChatPanel';
import {
  buildBreadcrumbs,
  parseUiUrlState,
  serializeUiUrlHash,
  type Tab,
  type UiUrlState,
} from './urlState';

export const App: React.FC = () => {
  const [themeId, setThemeId] = useState<string>(() => {
    const saved =
      localStorage.getItem('dscr:theme') || localStorage.getItem('cognotik:theme');
    if (saved && themes.some((t) => t.id === saved)) return saved;
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  });

  const [uiState, setUiState] = useState<UiUrlState>(() =>
    typeof window !== 'undefined'
      ? parseUiUrlState(window.location.hash, window.location.search)
      : parseUiUrlState('')
  );
  const [chatSessionTitle, setChatSessionTitle] = useState<string | null>(null);
  const [copiedLink, setCopiedLink] = useState(false);

  const [mode, setMode] = useState<ConnectionMode>('demo');
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [workspaces, setWorkspaces] = useState<string[]>([]);
  const [env, setEnv] = useState<EnvironmentSnapshot | null>(null);
  const [presets, setPresets] = useState<PresetCommand[]>([]);
  const [providers, setProviders] = useState<ProviderStatus[]>([]);
  const [chatAvailable, setChatAvailable] = useState(false);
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

  const nextHistoryModeRef = useRef<'push' | 'replace' | 'skip'>('replace');

  const updateUiState = useCallback(
    (
      patch: Partial<UiUrlState> | ((prev: UiUrlState) => UiUrlState),
      historyMode: 'push' | 'replace' = 'push'
    ) => {
      nextHistoryModeRef.current = historyMode;
      setUiState((prev) => (typeof patch === 'function' ? patch(prev) : { ...prev, ...patch }));
    },
    []
  );

  // Sync UI state -> URL hash breadcrumbs.
  useEffect(() => {
    if (typeof window === 'undefined') return;
    const historyMode = nextHistoryModeRef.current;
    nextHistoryModeRef.current = 'replace';
    if (historyMode === 'skip') return;

    const nextHash = serializeUiUrlHash(uiState);
    if (window.location.hash === nextHash) return;

    const baseUrl = `${window.location.pathname}${window.location.search}${nextHash}`;
    if (historyMode === 'push') {
      window.history.pushState(null, '', baseUrl);
    } else {
      window.history.replaceState(null, '', baseUrl);
    }
  }, [uiState]);

  // Sync browser Back/Forward (popstate / hashchange) -> UI state.
  useEffect(() => {
    if (typeof window === 'undefined') return;
    const onUrlChange = () => {
      nextHistoryModeRef.current = 'skip';
      setUiState(parseUiUrlState(window.location.hash, window.location.search));
    };
    window.addEventListener('hashchange', onUrlChange);
    window.addEventListener('popstate', onUrlChange);
    return () => {
      window.removeEventListener('hashchange', onUrlChange);
      window.removeEventListener('popstate', onUrlChange);
    };
  }, []);

  const {
    tab,
    workspace,
    graphId: selectedGraphId,
    opId: selectedOpId,
    execId: selectedExecId,
    stream: terminalStream,
    processSubTab,
    pid: selectedPid,
    chatSessionId: selectedChatSessionId,
    ruleFilter,
    auditQuery,
  } = uiState;

  useEffect(() => {
    const spec = themes.find((t) => t.id === themeId) ?? themes[0];
    document.documentElement.dataset.theme = spec.id;
    document.documentElement.style.colorScheme = spec.colorScheme;
    localStorage.setItem('dscr:theme', spec.id);
    localStorage.setItem('cognotik:theme', spec.id);
  }, [themeId]);

  const refreshAll = useCallback(
    async (wsOverride?: string) => {
      try {
        const connMode = await ensureConnectionMode();
        setMode(connMode);
        const h = await api.health();
        setHealth(h);
        if (connMode !== 'demo' && !h.authenticated) {
          return;
        }
        const [wsRes, chatRes] = await Promise.all([api.workspaces(), api.chatProviders()]);
        setWorkspaces(wsRes.workspaces);
        setProviders(chatRes.providers);
        setChatAvailable(chatRes.available);
        const activeWs =
          wsOverride ?? (workspace || h.default_workspace || wsRes.workspaces[0] || '.');
        if (!workspace && activeWs) {
          updateUiState({ workspace: activeWs }, 'replace');
        }

        const [envSnap, presetRes] = await Promise.all([
          api.inspectEnvironment(activeWs, true),
          api.presets(activeWs),
        ]);
        setEnv(envSnap);
        setPresets(presetRes.presets);
      } catch {
        // daemon may be restarting
      }
    },
    [workspace, updateUiState]
  );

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
        window.history.replaceState({}, '', `/${window.location.hash}`);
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

  const totalPendingApprovals =
    (env?.pending_approvals.length ?? 0) + (env?.pending_policy_requests?.length ?? 0);

  const navItems: { id: Tab; label: string; icon: React.ReactNode; badge?: number }[] = [
    { id: 'environment', label: 'Environment', icon: <Layers className="w-4 h-4" /> },
    { id: 'processes', label: 'Process Inspector', icon: <Activity className="w-4 h-4" /> },
    { id: 'graph', label: 'Execution Graph', icon: <GitBranch className="w-4 h-4" /> },
    { id: 'terminal', label: 'Terminal & Logs', icon: <Terminal className="w-4 h-4" /> },
    {
      id: 'approvals',
      label: 'Approvals & Policy',
      icon: <ShieldAlert className="w-4 h-4" />,
      badge: totalPendingApprovals,
    },
    { id: 'audit', label: 'Audit Journal', icon: <History className="w-4 h-4" /> },
    {
      id: 'chat',
      label: chatAvailable ? 'Agent Chat' : 'Agent Chat (Setup)',
      icon: <Bot className="w-4 h-4" />,
    },
  ];

  const breadcrumbs = useMemo(
    () => buildBreadcrumbs(uiState, { chatSessionTitle }),
    [uiState, chatSessionTitle]
  );

  const handleCopyBreadcrumbUrl = () => {
    if (typeof window === 'undefined') return;
    void navigator.clipboard.writeText(window.location.href).then(() => {
      setCopiedLink(true);
      setTimeout(() => setCopiedLink(false), 1500);
    });
  };

  return (
    <div className="min-h-screen flex flex-col">
      <div className="sticky top-0 z-30 bg-[var(--surface)]">
      <TopBar
        health={health}
        mode={mode}
        workspaces={workspaces}
        workspace={workspace}
        onWorkspaceChange={(ws) => {
          setChatSessionTitle(null);
          updateUiState(
            { workspace: ws, graphId: null, opId: null, chatSessionId: null },
            'push'
          );
          void refreshAll(ws);
        }}
        pendingApprovals={totalPendingApprovals}
        themeId={themeId}
        onSelectTheme={setThemeId}
        onOpenApprovals={() => updateUiState({ tab: 'approvals' }, 'push')}
        onResetDemo={() => {
          resetDemoData();
          void refreshAll();
        }}
        onLogout={mode !== 'demo' && health?.authenticated ? () => void handleLogout() : undefined}
      />
      </div>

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
          <div className="sticky top-[49px] z-20">
          <nav className="flex items-center gap-1 overflow-x-auto border-b border-[var(--border)] bg-[var(--surface)] px-4 py-1.5">
            {navItems.map((item) => (
              <button
                key={item.id}
                onClick={() => updateUiState({ tab: item.id }, 'push')}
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

          {/* URL Breadcrumb Trail */}
          <div
            aria-label="Breadcrumb"
            className="flex items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--bg)] px-4 py-1 text-[11px]"
          >
            <ol className="flex items-center gap-1 min-w-0 overflow-x-auto">
              {breadcrumbs.map((crumb, idx) => {
                const isLast = idx === breadcrumbs.length - 1;
                return (
                  <li key={crumb.id} className="inline-flex items-center gap-1 shrink-0">
                    {idx > 0 && <ChevronRight className="w-3 h-3 dscr-muted shrink-0" />}
                    <button
                      type="button"
                      title={crumb.title ?? crumb.label}
                      onClick={() => updateUiState(crumb.patch, 'push')}
                      className={`px-1.5 py-0.5 rounded hover:bg-[var(--surface-alt)] cursor-pointer max-w-[220px] truncate ${
                        crumb.mono ? 'font-mono' : ''
                      } ${isLast ? 'text-[var(--text)] font-medium' : 'dscr-muted hover:text-[var(--text)]'}`}
                    >
                      {crumb.label}
                    </button>
                  </li>
                );
              })}
            </ol>
            <button
              type="button"
              onClick={handleCopyBreadcrumbUrl}
              title="Copy direct URL for current view"
              className="inline-flex items-center gap-1 px-2 py-0.5 rounded border border-[var(--border)] dscr-muted hover:text-[var(--text)] hover:bg-[var(--surface-alt)] cursor-pointer shrink-0"
            >
              {copiedLink ? (
                <>
                  <Check className="w-3 h-3 text-[var(--success)]" />
                  <span>Copied</span>
                </>
              ) : (
                <>
                  <Link2 className="w-3 h-3" />
                  <span className="hidden sm:inline">Copy link</span>
                </>
              )}
            </button>
          </div>
          </div>

          <main
            className={`flex-1 flex flex-col p-4 w-full mx-auto min-h-0 ${
              tab === 'chat' ? 'max-w-none' : 'max-w-7xl'
            }`}
          >
            {tab === 'environment' && (
              <EnvironmentView
                env={env}
                presets={presets}
                workspace={workspace}
                onRefresh={() => void refreshAll(workspace)}
                onInspectExec={(id) => {
                  updateUiState({ execId: id, tab: 'terminal', stream: 'live' }, 'push');
                }}
                onInspectGraph={(gid) => {
                  updateUiState({ graphId: gid, opId: null, tab: 'graph' }, 'push');
                }}
                onInspectProcess={(pid, execId) => {
                  updateUiState(
                    {
                      tab: 'processes',
                      processSubTab: pid !== null ? 'proc' : 'top',
                      pid,
                      execId: execId ?? null,
                    },
                    'push'
                  );
                }}
              />
            )}
            {tab === 'processes' && (
              <ProcessInspector
                workspace={workspace}
                subTab={processSubTab}
                selectedPid={selectedPid}
                filterExecId={selectedExecId}
                onSubTabChange={(sub) =>
                  updateUiState({ processSubTab: sub }, 'push')
                }
                onSelectPid={(pid, openProcTab = true) =>
                  updateUiState(
                    {
                      pid,
                      ...(openProcTab && pid !== null ? { processSubTab: 'proc' as const } : {}),
                    },
                    'push'
                  )
                }
                onClearExecFilter={() => updateUiState({ execId: null }, 'replace')}
                onInspectExec={(id, stream = 'live') => {
                  updateUiState({ execId: id, tab: 'terminal', stream }, 'push');
                }}
                onInspectGraph={(gid) => {
                  updateUiState({ graphId: gid, opId: null, tab: 'graph' }, 'push');
                }}
              />
            )}
            {tab === 'graph' && (
              <GraphView
                workspace={workspace}
                selectedGraphId={selectedGraphId}
                onSelectGraph={(gid) => updateUiState({ graphId: gid, opId: null }, 'push')}
                selectedOpId={selectedOpId}
                onSelectOp={(oid) => updateUiState({ opId: oid }, 'replace')}
                onInspectExec={(id) => {
                  updateUiState({ execId: id, tab: 'terminal', stream: 'live' }, 'push');
                }}
              />
            )}
            {tab === 'terminal' && (
              <TerminalView
                execId={selectedExecId}
                themeId={themeId}
                streamTab={terminalStream}
                onStreamTabChange={(s) => updateUiState({ stream: s }, 'replace')}
              />
            )}
            {tab === 'approvals' && (
              <ApprovalQueue
                workspace={workspace}
                ruleFilter={ruleFilter}
                onRuleFilterChange={(rf) => updateUiState({ ruleFilter: rf }, 'replace')}
                onChanged={() => void refreshAll(workspace)}
              />
            )}
            {tab === 'audit' && (
              <AuditTimeline
                workspace={workspace}
                filter={auditQuery}
                onFilterChange={(q) => updateUiState({ auditQuery: q }, 'replace')}
              />
            )}
            {tab === 'chat' && (
              <ChatPanel
                workspace={workspace}
                providers={providers}
                pendingApprovals={env?.pending_approvals ?? []}
                selectedSessionId={selectedChatSessionId}
                onSelectSession={(sid, replace) =>
                  updateUiState({ chatSessionId: sid }, replace ? 'replace' : 'push')
                }
                onActiveSessionTitleChange={setChatSessionTitle}
                onApprovalChanged={() => void refreshAll(workspace)}
              />
            )}
          </main>

          {/* Live Global Approval & Preauthorization Notification Toast */}
          {env &&
            (env.pending_approvals.filter((a) => !dismissedApprovalIds.includes(a.id)).length > 0 ||
              (env.pending_policy_requests ?? []).filter(
                (r) => !dismissedApprovalIds.includes(r.id)
              ).length > 0) && (
              <div className="fixed bottom-4 right-4 z-50 max-w-md w-[calc(100vw-2rem)] space-y-2">
                {(env.pending_policy_requests ?? [])
                  .filter((r) => !dismissedApprovalIds.includes(r.id))
                  .slice(0, 2)
                  .map((preq) => (
                    <div
                      key={preq.id}
                      role="alert"
                      className="rounded-xl border border-sky-500/50 bg-[var(--surface)] shadow-2xl p-3.5 space-y-2 text-xs"
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="flex items-center gap-1.5 font-semibold text-sky-300">
                          <KeyRound className="w-4 h-4 shrink-0" />
                          <span>Preauthorization Policy Requested</span>
                        </div>
                        <button
                          onClick={() => setDismissedApprovalIds((prev) => [...prev, preq.id])}
                          aria-label="Dismiss notification"
                          className="p-0.5 rounded hover:bg-[var(--surface-alt)] cursor-pointer"
                        >
                          <X className="w-3.5 h-3.5" />
                        </button>
                      </div>
                      <div className="font-mono text-[11px] px-2 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)] truncate">
                        {preq.command_prefix.map((p) => p.join(' ')).join(' | ') ||
                          (preq.command_regex ? `/${preq.command_regex}/` : '*')}
                      </div>
                      <div className="text-[11px] dscr-muted">
                        Requested by <strong>{preq.requested_by}</strong> · {preq.reason}
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                        <button
                          onClick={async () => {
                            await api.decidePolicyRequest(
                              preq.id,
                              true,
                              'Approved via notification'
                            );
                            void refreshAll(workspace);
                          }}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                        >
                          <Check className="w-3 h-3" /> Approve Policy
                        </button>
                        <button
                          onClick={async () => {
                            await api.decidePolicyRequest(
                              preq.id,
                              false,
                              'Denied via notification'
                            );
                            void refreshAll(workspace);
                          }}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
                        >
                          <X className="w-3 h-3" /> Deny
                        </button>
                        <button
                          onClick={() => updateUiState({ tab: 'approvals' }, 'push')}
                          className="ml-auto text-[11px] text-[var(--accent)] hover:underline cursor-pointer"
                        >
                          Policy Queue →
                        </button>
                      </div>
                    </div>
                  ))}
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
                            onClick={() => updateUiState({ tab: 'approvals' }, 'push')}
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
