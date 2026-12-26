import React, { useEffect, useRef } from 'react';
import {
  Activity,
  BookOpen,
  ExternalLink,
  HelpCircle,
  Layers,
  LogOut,
  Palette,
  RotateCcw,
  ShieldAlert,
  Sparkles,
  Terminal,
  TerminalSquare,
} from 'lucide-react';
import type { ConnectionMode, HealthResponse } from '../api/client';
import { themes } from '../themes.js';
import { CliAgentModal } from './CliAgentModal';

interface TopBarProps {
  health: HealthResponse | null;
  mode: ConnectionMode;
  workspaces: string[];
  workspace: string;
  onWorkspaceChange: (ws: string) => void;
  pendingApprovals: number;
  themeId: string;
  onSelectTheme: (id: string) => void;
  onOpenApprovals: () => void;
  onResetDemo: () => void;
  onLogout?: () => void;
}

export const TopBar: React.FC<TopBarProps> = ({
  health,
  mode,
  workspaces,
  workspace,
  onWorkspaceChange,
  pendingApprovals,
  themeId,
  onSelectTheme,
  onOpenApprovals,
  onResetDemo,
  onLogout,
}) => {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const cliDialogRef = useRef<HTMLDialogElement>(null);
  const docsMenuRef = useRef<HTMLDetailsElement>(null);
  const themeMenuRef = useRef<HTMLDetailsElement>(null);
  const pluginMenuRef = useRef<HTMLDetailsElement>(null);
  const activeTheme = themes.find((t) => t.id === themeId) ?? themes[0];
  const mountedPlugins = health?.plugins ?? [];

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (docsMenuRef.current?.open && !docsMenuRef.current.contains(e.target as Node)) {
        docsMenuRef.current.open = false;
      }
      if (themeMenuRef.current?.open && !themeMenuRef.current.contains(e.target as Node)) {
        themeMenuRef.current.open = false;
      }
      if (pluginMenuRef.current?.open && !pluginMenuRef.current.contains(e.target as Node)) {
        pluginMenuRef.current.open = false;
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (docsMenuRef.current?.open) docsMenuRef.current.open = false;
        if (themeMenuRef.current?.open) themeMenuRef.current.open = false;
        if (pluginMenuRef.current?.open) pluginMenuRef.current.open = false;
      }
    };
    document.addEventListener('click', onDocClick);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('click', onDocClick);
      document.removeEventListener('keydown', onKey);
    };
  }, []);

  const copyDiagnostics = () => {
    const diag = {
      app: 'deep-screen',
      health,
      workspace,
      theme: themeId,
      userAgent: navigator.userAgent,
      timestamp: new Date().toISOString(),
    };
    navigator.clipboard.writeText(JSON.stringify(diag, null, 2));
  };

  return (
    <>
      <header className="flex items-center justify-between gap-4 border-b border-[var(--border)] bg-[var(--surface)] px-4 py-2.5">
        <div className="flex items-center gap-3 min-w-0">
          <div className="flex items-center gap-2 font-semibold text-base tracking-tight">
            <TerminalSquare className="w-5 h-5 text-[var(--accent)] shrink-0" />
            <span>Deep Screen</span>
          </div>
          <a
            href="https://tools.cognotik.com"
            target="_blank"
            rel="noopener noreferrer"
            className="hidden sm:inline-flex items-center gap-1 text-xs px-2 py-0.5 rounded-full border border-[var(--border)] dscr-muted hover:text-[var(--text)]"
          >
            Cognotik Tools <ExternalLink className="w-3 h-3" />
          </a>
          <select
            aria-label="Workspace selector"
            value={workspace}
            onChange={(e) => onWorkspaceChange(e.target.value)}
            className="max-w-xs truncate text-xs px-2.5 py-1.5 rounded-md bg-[var(--surface-alt)] border border-[var(--border)] text-[var(--text)]"
          >
            {workspaces.map((ws) => (
              <option key={ws} value={ws}>
                {ws}
              </option>
            ))}
          </select>
          {mountedPlugins.length > 0 && (
            <details ref={pluginMenuRef} className="relative">
              <summary
                title="Switch between Deep Screen UI and mounted UI plugins"
                className="list-none inline-flex items-center gap-1.5 text-xs px-2.5 py-1.5 rounded-md border border-[var(--border)] bg-[var(--surface-alt)] hover:border-[var(--accent)] cursor-pointer select-none"
              >
                <Layers className="w-3.5 h-3.5 text-[var(--accent)]" />
                <span>UI Plugins ({mountedPlugins.length})</span>
              </summary>
              <div className="absolute left-0 mt-1.5 w-60 rounded-lg border border-[var(--border)] bg-[var(--surface)] shadow-xl py-1.5 z-50 text-xs">
                <a
                  href="/_dscr/"
                  className="block px-3 py-1.5 hover:bg-[var(--surface-alt)] font-medium"
                >
                  Deep Screen Core
                </a>
                <div className="my-1 border-t border-[var(--border)]" />
                {mountedPlugins.map((p) => (
                  <a
                    key={p.id}
                    href={p.mount_url}
                    className="block px-3 py-1.5 hover:bg-[var(--surface-alt)]"
                  >
                    <div className="font-medium text-[var(--accent)]">
                      {p.nav?.label || p.name}
                    </div>
                    {p.description && (
                      <div className="text-[11px] dscr-muted truncate">{p.description}</div>
                    )}
                  </a>
                ))}
              </div>
            </details>
          )}
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {mode === 'demo' && (
            <div className="inline-flex items-center gap-1.5 text-xs px-2.5 py-1 rounded-full bg-violet-500/15 text-violet-300 border border-violet-500/35">
              <Sparkles className="w-3.5 h-3.5" />
              <span>Interactive Demo</span>
              <button
                onClick={onResetDemo}
                title="Reset demo data"
                className="ml-1 inline-flex items-center gap-0.5 text-[11px] underline hover:text-white cursor-pointer"
              >
                <RotateCcw className="w-3 h-3" /> Reset
              </button>
            </div>
          )}

          <span
            className="inline-flex items-center gap-1.5 text-xs px-2.5 py-1 rounded-full border border-[var(--border)] bg-[var(--surface-alt)]"
            title={health ? `v${health.version}` : 'Connecting'}
          >
            <Activity
              className={`w-3.5 h-3.5 ${health?.ok ? 'text-[var(--success)]' : 'text-[var(--danger)]'}`}
            />
            <span>{health?.ok ? `${health.active_executions} active` : 'offline'}</span>
          </span>

          {pendingApprovals > 0 && (
            <button
              onClick={onOpenApprovals}
              className="inline-flex items-center gap-1.5 text-xs font-medium px-2.5 py-1 rounded-full bg-amber-500/20 text-amber-300 border border-amber-500/40 hover:bg-amber-500/30 cursor-pointer"
            >
              <ShieldAlert className="w-3.5 h-3.5" />
              {pendingApprovals} pending
            </button>
          )}

          <button
            onClick={() => cliDialogRef.current?.showModal()}
            title="Native CLI, MCP server & AI agent onboarding"
            className="inline-flex items-center gap-1.5 text-xs px-2.5 py-1.5 rounded-md border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
          >
            <Terminal className="w-3.5 h-3.5 text-[var(--accent)]" />
            <span className="hidden md:inline">CLI &amp; Agents</span>
          </button>

          <details ref={docsMenuRef} className="relative">
            <summary
              title="Agent onboarding, CLI, model, format & security docs"
              className="list-none inline-flex items-center gap-1 text-xs px-2.5 py-1.5 rounded-md border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer select-none"
            >
              <BookOpen className="w-3.5 h-3.5" />
              <span className="hidden sm:inline">Docs</span>
            </summary>
            <div className="absolute right-0 mt-1.5 w-56 rounded-lg border border-[var(--border)] bg-[var(--surface)] shadow-xl py-1.5 z-50 text-xs">
              <button
                onClick={() => {
                  if (docsMenuRef.current) docsMenuRef.current.open = false;
                  cliDialogRef.current?.showModal();
                }}
                className="w-full text-left px-3 py-1.5 hover:bg-[var(--surface-alt)] cursor-pointer font-medium text-[var(--accent)]"
              >
                CLI &amp; Agent Onboarding Modal
              </button>
              <div className="my-1 border-t border-[var(--border)]" />
              {[
                { label: 'Agent Onboarding (onboarding.md)', href: './onboarding.md' },
                { label: 'CLI & MCP Reference (cli.md)', href: './cli.md' },
                { label: 'Execution Graph Model (model.md)', href: './model.md' },
                { label: 'Wire & Policy Format (format.md)', href: './format.md' },
                { label: 'Architecture (architecture.md)', href: './architecture.md' },
                { label: 'Security & Threat Model (security.md)', href: './security.md' },
              ].map((item) => (
                <a
                  key={item.href}
                  href={item.href}
                  target="_blank"
                  rel="noopener noreferrer"
                  onClick={() => {
                    if (docsMenuRef.current) docsMenuRef.current.open = false;
                  }}
                  className="block px-3 py-1.5 hover:bg-[var(--surface-alt)]"
                >
                  {item.label} ↗
                </a>
              ))}
              <div className="my-1 border-t border-[var(--border)]" />
              <a
                href="./llms.txt"
                target="_blank"
                rel="noopener noreferrer"
                className="block px-3 py-1.5 dscr-muted hover:bg-[var(--surface-alt)]"
              >
                llms.txt ↗
              </a>
              <a
                href="./agents.txt"
                target="_blank"
                rel="noopener noreferrer"
                className="block px-3 py-1.5 dscr-muted hover:bg-[var(--surface-alt)]"
              >
                agents.txt ↗
              </a>
            </div>
          </details>

          <details ref={themeMenuRef} className="relative">
            <summary
              aria-label="Select ThemeCAD color theme"
              title={`ThemeCAD theme: ${activeTheme.label}`}
              className="list-none inline-flex items-center gap-1.5 text-xs px-2.5 py-1.5 rounded-md border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer select-none"
            >
              <Palette className="w-3.5 h-3.5 text-[var(--accent)]" />
              <span className="inline-flex items-center gap-0.5">
                <span
                  className="w-2.5 h-2.5 rounded-full border border-[var(--border)]"
                  style={{ background: activeTheme.swatches.canvas }}
                />
                <span
                  className="w-2.5 h-2.5 rounded-full border border-[var(--border)]"
                  style={{ background: activeTheme.swatches.brand }}
                />
                <span
                  className="w-2.5 h-2.5 rounded-full border border-[var(--border)]"
                  style={{ background: activeTheme.swatches.accent }}
                />
              </span>
              <span className="hidden lg:inline">{activeTheme.label}</span>
            </summary>
            <div className="absolute right-0 mt-1.5 w-60 rounded-lg border border-[var(--border)] bg-[var(--surface)] shadow-xl py-1.5 z-50 text-xs max-h-[70vh] overflow-auto">
              <div className="px-3 py-1 text-[10px] uppercase tracking-wider font-semibold dscr-muted flex items-center justify-between">
                <span>ThemeCAD Palettes ({themes.length})</span>
                <a
                  href="https://pcad.cognotik.com/"
                  target="_blank"
                  rel="noopener noreferrer"
                  className="text-[var(--accent)] hover:underline normal-case"
                >
                  pcad ↗
                </a>
              </div>
              {themes.map((t) => (
                <button
                  key={t.id}
                  onClick={() => {
                    onSelectTheme(t.id);
                    if (themeMenuRef.current) themeMenuRef.current.open = false;
                  }}
                  className={`w-full flex items-center justify-between gap-2 px-3 py-1.5 text-left hover:bg-[var(--surface-alt)] cursor-pointer ${
                    t.id === themeId ? 'bg-[var(--surface-alt)] font-semibold text-[var(--accent)]' : ''
                  }`}
                >
                  <span className="truncate">{t.label}</span>
                  <span className="inline-flex items-center gap-1 shrink-0">
                    {[t.swatches.canvas, t.swatches.surface, t.swatches.brand, t.swatches.accent].map(
                      (hex, idx) => (
                        <span
                          key={idx}
                          className="w-3 h-3 rounded-full border border-black/25"
                          style={{ background: hex }}
                        />
                      )
                    )}
                  </span>
                </button>
              ))}
            </div>
          </details>

          <button
            onClick={() => dialogRef.current?.showModal()}
            aria-label="About Deep Screen"
            className="inline-flex items-center gap-1 text-xs px-2.5 py-1.5 rounded-md border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
          >
            <HelpCircle className="w-3.5 h-3.5" />
            About
          </button>

          {onLogout && (
            <button
              onClick={onLogout}
              title="Log out and revoke browser session cookie"
              aria-label="Log out"
              className="inline-flex items-center gap-1 text-xs px-2.5 py-1.5 rounded-md border border-[var(--border)] hover:bg-rose-500/15 hover:text-rose-300 hover:border-rose-500/40 cursor-pointer"
            >
              <LogOut className="w-3.5 h-3.5" />
              <span className="hidden sm:inline">Log out</span>
            </button>
          )}
        </div>
      </header>

      <dialog
        ref={dialogRef}
        className="m-auto max-w-lg w-full rounded-xl border border-[var(--border)] bg-[var(--surface)] text-[var(--text)] p-6 shadow-2xl"
      >
        <div className="flex items-start justify-between gap-4 mb-4">
          <div>
            <h2 className="text-lg font-semibold">Deep Screen (`dscr`)</h2>
            <p className="text-xs dscr-muted mt-1">
              Persistent local process execution supervisor, dynamic execution graph, authorization broker, and
              operational audit service for humans and AI agents.
            </p>
          </div>
          <span className="text-xs px-2 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]">
            v{health?.version ?? '0.1.0'}
          </span>
        </div>

        <div className="space-y-3 text-xs">
          <div className="p-3 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)]">
            <strong>Local-First & Privacy:</strong> Runs 100% locally on loopback (<code>127.0.0.1</code>). No commands
            or logs are sent externally unless you explicitly start an optional <code>genai</code> chat session using
            your own environment API keys.
          </div>
          <div className="flex flex-wrap gap-3 pt-1">
            <a
              href="./onboarding.md"
              target="_blank"
              rel="noopener noreferrer"
              className="text-[var(--accent)] hover:underline"
            >
              Agent Onboarding Docs ↗
            </a>
            <a
              href="./cli.md"
              target="_blank"
              rel="noopener noreferrer"
              className="text-[var(--accent)] hover:underline"
            >
              CLI &amp; MCP Reference ↗
            </a>
            <a
              href="https://tools.cognotik.com"
              target="_blank"
              rel="noopener noreferrer"
              className="text-[var(--accent)] hover:underline"
            >
              Cognotik Tools Portal ↗
            </a>
          </div>
        </div>

        <div className="mt-5 flex items-center justify-end gap-2">
          <button
            onClick={copyDiagnostics}
            className="text-xs px-3 py-1.5 rounded-md border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
          >
            Copy Diagnostics
          </button>
          <button
            onClick={() => dialogRef.current?.close()}
            className="text-xs px-3 py-1.5 rounded-md bg-[var(--accent)] text-slate-950 font-medium cursor-pointer"
          >
            Close
          </button>
        </div>
      </dialog>

      <CliAgentModal dialogRef={cliDialogRef} workspace={workspace} />
    </>
  );
};
