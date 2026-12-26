import React, { useState, type RefObject } from 'react';
import { Check, Copy, ExternalLink, FileText, Terminal, X } from 'lucide-react';

const DEFAULT_ORIGIN = 'https://deep-screen.cognotik.com';

function resolvedBaseUrl(): string {
  if (typeof window !== 'undefined' && /^https?:$/.test(window.location.protocol)) {
    const dir = window.location.pathname.replace(/[^/]*$/, '');
    return `${window.location.origin}${dir}`.replace(/\/+$/, '');
  }
  return DEFAULT_ORIGIN;
}

interface CliAgentModalProps {
  dialogRef: RefObject<HTMLDialogElement | null>;
  workspace: string;
}

export const CliAgentModal: React.FC<CliAgentModalProps> = ({ dialogRef, workspace }) => {
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const baseUrl = resolvedBaseUrl();
  const ws = workspace || '.';

  const installCmd = `curl -fsSL ${baseUrl}/install.sh | sh && dscr --version`;

  const cliCommands = [
    `# 1. Start the local Rust daemon & embedded Web UI (http://127.0.0.1:7890)`,
    `dscr daemon start --port 7890`,
    ``,
    `# 2. Inspect active supervised processes, bound ports & recent failures`,
    `dscr inspect ${ws}`,
    ``,
    `# 3. Run a supervised command with declared operational intent (add -i for PTY)`,
    `dscr run --intent "Run test suite" -- cargo test`,
    ``,
    `# 4. Approve a pending agent command or inspect an execution graph`,
    `dscr approve <approval_id> --save-rule`,
    `dscr graph <graph_id>`,
    ``,
    `# 5. Start MCP stdio server or optional genai CLI chat`,
    `dscr mcp --agent claude-code`,
    `dscr chat --workspace ${ws}`,
  ].join('\n');

  const mcpSnippet = JSON.stringify(
    {
      mcpServers: {
        'deep-screen': {
          command: 'dscr',
          args: ['mcp', '--agent', 'coding-agent'],
        },
      },
    },
    null,
    2
  );

  const agentPrompt = [
    `Use Deep Screen (dscr) as the local process supervisor and operational memory for this workspace:`,
    ``,
    `1. Install once: curl -fsSL ${baseUrl}/install.sh | sh`,
    `2. Read agent onboarding & full CLI/MCP docs:`,
    `   - Onboarding (raw Markdown): ${baseUrl}/onboarding.md`,
    `   - CLI, HTTP/SSE/WS & MCP Reference: ${baseUrl}/cli.md`,
    `   - Execution Graph Model: ${baseUrl}/model.md`,
    `   - Policy & Audit Formats: ${baseUrl}/format.md`,
    `3. Always inspect before mutating workspace state:`,
    `   - MCP tool: inspect_environment({ "workspace": "${ws}" })`,
    `   - Or CLI: dscr inspect "${ws}"`,
    `4. Submit commands with explicit argv arrays and intent; attach on_success / on_failure continuations instead of polling loops.`,
    `5. Connect via MCP stdio (dscr mcp) or Streamable HTTP (POST http://127.0.0.1:7890/mcp).`,
  ].join('\n');

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey((prev) => (prev === key ? null : prev));
      }, 1800);
    } catch {
      setCopiedKey(null);
    }
  };

  return (
    <dialog
      ref={dialogRef}
      className="m-auto max-w-3xl w-[95vw] max-h-[88vh] overflow-auto rounded-xl border border-[var(--border)] bg-[var(--surface)] text-[var(--text)] p-6 shadow-2xl"
    >
      <div className="flex items-start justify-between gap-4 pb-4 border-b border-[var(--border)]">
        <div>
          <h2 className="text-base font-semibold flex items-center gap-2">
            <Terminal className="w-4 h-4 text-[var(--accent)]" />
            Native CLI, MCP Server &amp; AI Agent Onboarding
          </h2>
          <p className="text-xs dscr-muted mt-1">
            Run <code>dscr</code> locally for real process supervision, port inspection, HITL policy enforcement,
            MCP tools, and optional <code>genai</code> chat sessions.
          </p>
        </div>
        <button
          onClick={() => dialogRef.current?.close()}
          aria-label="Close CLI & Agent Onboarding modal"
          className="p-1.5 rounded-md border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
        >
          <X className="w-4 h-4" />
        </button>
      </div>

      <div className="mt-4 space-y-4 text-xs">
        {/* Direct Linkable Docs Bar */}
        <div className="flex flex-wrap items-center gap-2 p-2.5 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)]">
          <span className="font-semibold dscr-muted">Linkable Docs:</span>
          {[
            { label: 'onboarding.md', href: './onboarding.md' },
            { label: 'cli.md', href: './cli.md' },
            { label: 'model.md', href: './model.md' },
            { label: 'format.md', href: './format.md' },
            { label: 'security.md', href: './security.md' },
            { label: 'llms.txt', href: './llms.txt' },
            { label: 'agents.txt', href: './agents.txt' },
          ].map((doc) => (
            <a
              key={doc.label}
              href={doc.href}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-[var(--surface)] border border-[var(--border)] text-[var(--accent)] hover:underline"
            >
              <FileText className="w-3 h-3" /> {doc.label}
              <ExternalLink className="w-2.5 h-2.5 opacity-70" />
            </a>
          ))}
        </div>

        {/* Install */}
        <div className="space-y-1.5">
          <div className="flex items-center justify-between">
            <span className="font-semibold">1. Install Native CLI</span>
            <button
              onClick={() => void copyText('install', installCmd)}
              className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
            >
              {copiedKey === 'install' ? <Check className="w-3 h-3 text-[var(--success)]" /> : <Copy className="w-3 h-3" />}
              {copiedKey === 'install' ? 'Copied' : 'Copy'}
            </button>
          </div>
          <pre className="p-3 rounded-lg bg-[#0b1120] text-slate-200 border border-[var(--border)] font-mono overflow-x-auto">
            {installCmd}
          </pre>
        </div>

        {/* CLI Quickstart */}
        <div className="space-y-1.5">
          <div className="flex items-center justify-between">
            <span className="font-semibold">2. CLI Quickstart</span>
            <button
              onClick={() => void copyText('cli', cliCommands)}
              className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
            >
              {copiedKey === 'cli' ? <Check className="w-3 h-3 text-[var(--success)]" /> : <Copy className="w-3 h-3" />}
              {copiedKey === 'cli' ? 'Copied' : 'Copy'}
            </button>
          </div>
          <pre className="p-3 rounded-lg bg-[#0b1120] text-slate-200 border border-[var(--border)] font-mono overflow-x-auto">
            {cliCommands}
          </pre>
        </div>

        {/* MCP Config */}
        <div className="space-y-1.5">
          <div className="flex items-center justify-between">
            <span className="font-semibold">3. MCP Client Configuration (Stdio or POST /mcp)</span>
            <button
              onClick={() => void copyText('mcp', mcpSnippet)}
              className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[var(--border)] hover:bg-[var(--surface-alt)] cursor-pointer"
            >
              {copiedKey === 'mcp' ? <Check className="w-3 h-3 text-[var(--success)]" /> : <Copy className="w-3 h-3" />}
              {copiedKey === 'mcp' ? 'Copied' : 'Copy JSON'}
            </button>
          </div>
          <pre className="p-3 rounded-lg bg-[#0b1120] text-slate-200 border border-[var(--border)] font-mono overflow-x-auto">
            {mcpSnippet}
          </pre>
        </div>

        {/* Copy Agent Onboarding Prompt */}
        <div className="space-y-1.5">
          <div className="flex items-center justify-between">
            <span className="font-semibold">4. AI Agent Onboarding Prompt</span>
            <button
              onClick={() => void copyText('prompt', agentPrompt)}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-[var(--accent)] text-slate-950 font-medium cursor-pointer"
            >
              {copiedKey === 'prompt' ? <Check className="w-3 h-3" /> : <Copy className="w-3 h-3" />}
              {copiedKey === 'prompt' ? 'Copied Prompt' : 'Copy Agent Prompt'}
            </button>
          </div>
          <pre className="p-3 rounded-lg bg-[#0b1120] text-slate-200 border border-[var(--border)] font-mono whitespace-pre-wrap">
            {agentPrompt}
          </pre>
        </div>
      </div>
    </dialog>
  );
};
