import React, { useEffect, useState } from 'react';
import { Bot, Check, Plus, RefreshCw, Send, Square, Trash2, Wrench, X } from 'lucide-react';
import {
  api,
  getApiBase,
  getConnectionMode,
  type ApprovalRequest,
  type ChatMessageRecord,
  type ChatSession,
  type ProviderStatus,
} from '../api/client';
import { ChatMarkdown } from './ChatMarkdown';

interface Props {
  workspace: string;
  providers: ProviderStatus[];
  pendingApprovals: ApprovalRequest[];
  onApprovalChanged: () => void;
}

interface LiveEventItem {
  kind: 'status' | 'text' | 'tool_call' | 'tool_result' | 'approval' | 'error';
  text?: string;
  name?: string;
  payload?: unknown;
  approvalId?: string;
  command?: string[];
  reason?: string;
  decided?: 'approved' | 'denied';
}

export const ChatPanel: React.FC<Props> = ({
  workspace,
  providers,
  pendingApprovals,
  onApprovalChanged,
}) => {
  const configured = providers.filter((p) => p.configured);
  const [sessions, setSessions] = useState<ChatSession[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChatMessageRecord[]>([]);
  const [liveItems, setLiveItems] = useState<LiveEventItem[]>([]);
  const [selectedProvider, setSelectedProvider] = useState(configured[0]?.provider ?? '');
  const [availableModels, setAvailableModels] = useState<string[]>([]);
  const [loadingModels, setLoadingModels] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [model, setModel] = useState('');
  const [input, setInput] = useState('');
  const [streaming, setStreaming] = useState(false);

  useEffect(() => {
    if (configured.length === 0) return;
    if (!configured.some((p) => p.provider === selectedProvider)) {
      setSelectedProvider(configured[0].provider);
    }
  }, [providers, selectedProvider]);

  const fetchModels = async (providerName: string, refresh = false) => {
    if (!providerName) return;
    setLoadingModels(true);
    setModelsError(null);
    try {
      const res = await api.chatModels(providerName, refresh);
      setAvailableModels(res.models);
      setModel((prev) => (res.models.includes(prev) ? prev : res.models[0] ?? ''));
    } catch (e) {
      setAvailableModels([]);
      setModel('');
      setModelsError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoadingModels(false);
    }
  };

  useEffect(() => {
    if (selectedProvider) {
      void fetchModels(selectedProvider, false);
    }
  }, [selectedProvider]);

  const pendingApprovalIds = new Set(pendingApprovals.map((a) => a.id));

  const loadSessions = async () => {
    const res = await api.listChatSessions(workspace);
    setSessions(res.sessions);
    if (!activeId && res.sessions[0]) {
      setActiveId(res.sessions[0].id);
    }
  };

  useEffect(() => {
    void loadSessions();
  }, [workspace]);

  useEffect(() => {
    if (!activeId) {
      setMessages([]);
      return;
    }
    void api.getChatSession(activeId).then((r) => setMessages(r.messages));
  }, [activeId]);

  const handleNewSession = async () => {
    const s = await api.createChatSession({
      workspace,
      title: `Chat (${model})`,
      provider: selectedProvider,
      model,
    });
    setActiveId(s.id);
    setMessages([]);
    setLiveItems([]);
    await loadSessions();
  };

  const handleSend = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!input.trim() || streaming) return;
    let sid = activeId;
    if (!sid) {
      const s = await api.createChatSession({
        workspace,
        title: input.trim().slice(0, 40),
        provider: selectedProvider,
        model,
      });
      sid = s.id;
      setActiveId(s.id);
      await loadSessions();
    }

    const userMsg = input.trim();
    setInput('');
    setStreaming(true);
    setLiveItems([]);

    try {
      if (getConnectionMode() === 'demo') {
        await api.sendDemoChatTurn(sid, userMsg, (ev) => {
          if (ev.type === 'text_delta') {
            setLiveItems((prev) => [...prev, { kind: 'text', text: String(ev.text ?? '') }]);
          } else if (ev.type === 'tool_call') {
            setLiveItems((prev) => [
              ...prev,
              { kind: 'tool_call', name: String(ev.name ?? ''), payload: ev.arguments },
            ]);
          } else if (ev.type === 'tool_result') {
            setLiveItems((prev) => [
              ...prev,
              { kind: 'tool_result', name: String(ev.name ?? ''), payload: ev.result },
            ]);
          }
        });
        const updated = await api.getChatSession(sid);
        setMessages(updated.messages);
        setLiveItems([]);
        return;
      }

      const res = await fetch(`${getApiBase()}/api/v1/chat/sessions/${encodeURIComponent(sid)}/messages`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ text: userMsg, max_tool_turns: 12 }),
      });
      const reader = res.body?.getReader();
      const dec = new TextDecoder();
      let buf = '';
      while (reader) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += dec.decode(value, { stream: true });
        const lines = buf.split('\n');
        buf = lines.pop() ?? '';
        for (const line of lines) {
          if (!line.startsWith('data:')) continue;
          const raw = line.slice(5).trim();
          if (!raw) continue;
          try {
            const ev = JSON.parse(raw);
            if (ev.type === 'status') {
              setLiveItems((prev) => [...prev, { kind: 'status', text: ev.message }]);
            } else if (ev.type === 'text_delta') {
              setLiveItems((prev) => {
                const last = prev[prev.length - 1];
                if (last && last.kind === 'text') {
                  return [...prev.slice(0, -1), { ...last, text: (last.text ?? '') + ev.text }];
                }
                return [...prev, { kind: 'text', text: ev.text }];
              });
            } else if (ev.type === 'tool_call') {
              setLiveItems((prev) => [
                ...prev,
                { kind: 'tool_call', name: ev.name, payload: ev.arguments },
              ]);
            } else if (ev.type === 'tool_result') {
              setLiveItems((prev) => [
                ...prev,
                { kind: 'tool_result', name: ev.name, payload: ev.result },
              ]);
            } else if (ev.type === 'approval_required') {
              setLiveItems((prev) => [
                ...prev,
                {
                  kind: 'approval',
                  approvalId: ev.approval_id,
                  name: ev.tool_name,
                  command: Array.isArray(ev.command) ? ev.command : [],
                  reason: typeof ev.reason === 'string' ? ev.reason : undefined,
                },
              ]);
              onApprovalChanged();
            } else if (ev.type === 'error') {
              setLiveItems((prev) => [...prev, { kind: 'error', text: ev.message }]);
            }
          } catch {
            // ignore non-json
          }
        }
      }
      const updated = await api.getChatSession(sid);
      setMessages(updated.messages);
      setLiveItems([]);
    } finally {
      setStreaming(false);
    }
  };

  if (configured.length === 0) {
    return (
      <div className="dscr-card p-6 space-y-2 text-xs">
        <div className="font-semibold flex items-center gap-2">
          <Bot className="w-4 h-4 text-[var(--accent)]" />
          Built-In `genai` Chat (Dormant — No Provider Keys Configured)
        </div>
        <p className="dscr-muted">
          Set any supported provider environment variable before starting <code>dscr daemon start</code> to enable
          built-in chat sessions wired directly to Deep Screen&apos;s MCP tools:
        </p>
        <div className="flex flex-wrap gap-1.5 pt-1 font-mono text-[11px]">
          {providers.map((p) => (
            <span key={p.provider} className="px-2 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]">
              {p.env_var}
            </span>
          ))}
        </div>
      </div>
    );
  }

  return (
    <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
      <aside className="lg:col-span-3 dscr-card p-3 space-y-3">
        <div className="space-y-2">
          <select
            aria-label="Provider selector"
            value={selectedProvider}
            onChange={(e) => setSelectedProvider(e.target.value)}
            className="w-full text-xs px-2 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
          >
            {configured.map((p) => (
              <option key={p.provider} value={p.provider}>
                {p.provider} ({p.env_var})
              </option>
            ))}
          </select>
          <div className="flex items-center gap-1.5">
            <select
              aria-label="Model selector"
              value={model}
              disabled={loadingModels || availableModels.length === 0}
              onChange={(e) => setModel(e.target.value)}
              className="flex-1 min-w-0 text-xs px-2 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono disabled:opacity-60"
            >
              {loadingModels && <option value="">Loading live models...</option>}
              {!loadingModels && availableModels.length === 0 && (
                <option value="">No models returned</option>
              )}
              {availableModels.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </select>
            <button
              type="button"
              onClick={() => void fetchModels(selectedProvider, true)}
              disabled={loadingModels || !selectedProvider}
              title="Refresh live models from provider API"
              className="p-1.5 rounded border border-[var(--border)] hover:bg-[var(--surface-alt)] disabled:opacity-50 cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${loadingModels ? 'animate-spin' : ''}`} />
            </button>
          </div>
          {modelsError && (
            <div className="text-[11px] text-[var(--danger)] break-words">{modelsError}</div>
          )}
          <button
            onClick={() => void handleNewSession()}
            disabled={!model || loadingModels}
            className="w-full inline-flex items-center justify-center gap-1 text-xs px-3 py-1.5 rounded bg-[var(--accent)] text-slate-950 font-medium disabled:opacity-50 cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" /> New Chat Session
          </button>
        </div>

        <div className="space-y-1 max-h-[420px] overflow-auto">
          {sessions.map((s) => (
            <div
              key={s.id}
              onClick={() => setActiveId(s.id)}
              className={`flex items-center justify-between gap-2 p-2 rounded text-xs cursor-pointer ${
                activeId === s.id
                  ? 'bg-[var(--surface-alt)] border border-[var(--accent)]'
                  : 'hover:bg-[var(--surface-alt)]'
              }`}
            >
              <div className="truncate">
                <div className="font-medium truncate">{s.title}</div>
                <div className="text-[10px] dscr-muted">{s.model}</div>
              </div>
              <button
                onClick={async (e) => {
                  e.stopPropagation();
                  await api.deleteChatSession(s.id);
                  if (activeId === s.id) setActiveId(null);
                  await loadSessions();
                }}
                className="p-1 hover:text-[var(--danger)] cursor-pointer"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          ))}
        </div>
      </aside>

      <section className="lg:col-span-9 dscr-card p-4 flex flex-col h-[560px]">
        <div className="flex-1 overflow-auto space-y-3 pr-1">
          {messages.map((m) => {
            const approvalObj =
              m.role === 'tool' &&
              m.content &&
              typeof m.content.approval === 'object' &&
              m.content.approval !== null
                ? (m.content.approval as { id?: string; reason?: string; matched_rule?: string })
                : null;
            const opObj =
              m.role === 'tool' &&
              m.content &&
              typeof m.content.operation === 'object' &&
              m.content.operation !== null
                ? (m.content.operation as { spec?: { command?: string[] } })
                : null;
            const isStillPending = Boolean(approvalObj?.id && pendingApprovalIds.has(approvalObj.id));
            const toolName =
              typeof m.tool_calls?.name === 'string' ? m.tool_calls.name : 'tool';

            return (
              <div
                key={m.id}
                className={`p-3 rounded-lg text-xs ${
                  m.role === 'user'
                    ? 'bg-sky-500/15 border border-sky-500/30 ml-8'
                    : m.role === 'tool'
                    ? 'bg-[var(--surface-alt)] border border-[var(--border)] text-[11px]'
                    : 'bg-[var(--surface-alt)] border border-[var(--border)] mr-8'
                }`}
              >
                <div className="text-[10px] uppercase font-semibold dscr-muted mb-1 flex items-center gap-1.5">
                  {m.role === 'tool' && <Wrench className="w-3 h-3" />}
                  {m.role === 'tool' ? `tool · ${toolName}` : m.role}
                  {m.linked_op_id && <span className="font-mono">· {m.linked_op_id}</span>}
                </div>

                {approvalObj?.id && (
                  <div className="mb-2 p-2.5 rounded-md bg-amber-500/15 border border-amber-500/40 flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <div className="font-semibold text-amber-300">
                        {isStillPending ? 'Approval Required' : 'Approval Decided'} ·{' '}
                        <code className="font-mono">{opObj?.spec?.command?.join(' ') ?? approvalObj.id}</code>
                      </div>
                      <div className="text-[11px] dscr-muted">
                        {approvalObj.reason} (<code>{approvalObj.id}</code>)
                      </div>
                    </div>
                    {isStillPending && (
                      <div className="flex flex-wrap gap-1.5">
                        <button
                          onClick={async () => {
                            await api.decideApproval(approvalObj.id!, true, 'Approved in chat', false);
                            onApprovalChanged();
                          }}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                        >
                          <Check className="w-3 h-3" /> Approve Once
                        </button>
                        <button
                          onClick={async () => {
                            await api.decideApproval(approvalObj.id!, true, 'Approved & saved rule in chat', true);
                            onApprovalChanged();
                          }}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-sky-500/20 text-sky-300 border border-sky-500/40 cursor-pointer"
                        >
                          <Check className="w-3 h-3" /> Approve &amp; Save Rule
                        </button>
                        <button
                          onClick={async () => {
                            await api.decideApproval(approvalObj.id!, false, 'Denied in chat', false);
                            onApprovalChanged();
                          }}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
                        >
                          <X className="w-3 h-3" /> Deny
                        </button>
                      </div>
                    )}
                  </div>
                )}

                {m.role === 'tool' ? (
                  <details>
                    <summary className="cursor-pointer dscr-muted hover:text-[var(--text)]">
                      Inspect raw tool payload
                    </summary>
                    <pre className="mt-1.5 font-mono whitespace-pre-wrap overflow-x-auto max-h-60">
                      {JSON.stringify(m.content, null, 2)}
                    </pre>
                  </details>
                ) : (
                  <ChatMarkdown
                    content={
                      typeof m.content.text === 'string'
                        ? m.content.text
                        : JSON.stringify(m.content, null, 2)
                    }
                  />
                )}
              </div>
            );
          })}

          {liveItems.map((item, idx) => (
            <div key={idx} className="p-2.5 rounded-lg text-xs bg-[var(--surface-alt)] border border-[var(--border)]">
              {item.kind === 'status' && <div className="dscr-muted italic">{item.text}</div>}
              {item.kind === 'text' && <ChatMarkdown content={item.text ?? ''} />}
              {item.kind === 'tool_call' && (
                <div className="font-mono text-[11px]">
                  <span className="text-[var(--accent)]">tool_call:</span> {item.name}(
                  {JSON.stringify(item.payload)})
                </div>
              )}
              {item.kind === 'tool_result' && (
                <div className="font-mono text-[11px] dscr-muted">
                  tool_result ({item.name}): {JSON.stringify(item.payload).slice(0, 300)}
                </div>
              )}
              {item.kind === 'approval' && item.approvalId && (
                <div className="p-2 rounded-md bg-amber-500/15 border border-amber-500/40 flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <div className="font-semibold text-amber-300">
                      {item.decided
                        ? item.decided === 'approved'
                          ? 'Approved — running & resuming agent...'
                          : 'Denied — notifying agent...'
                        : 'Approval Required'}{' '}
                      · <code className="font-mono">{item.command?.join(' ') || item.name}</code>
                    </div>
                    <div className="text-[11px] dscr-muted">
                      {item.reason || 'Requires human approval'} (<code>{item.approvalId}</code>)
                    </div>
                  </div>
                  {!item.decided && (
                    <div className="flex flex-wrap gap-1.5">
                      <button
                        onClick={async () => {
                          await api.decideApproval(item.approvalId!, true, 'Approved in chat', false);
                          setLiveItems((prev) =>
                            prev.map((x, i) => (i === idx ? { ...x, decided: 'approved' } : x))
                          );
                          onApprovalChanged();
                        }}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                      >
                        <Check className="w-3 h-3" /> Approve Once
                      </button>
                      <button
                        onClick={async () => {
                          await api.decideApproval(item.approvalId!, true, 'Approved & saved rule in chat', true);
                          setLiveItems((prev) =>
                            prev.map((x, i) => (i === idx ? { ...x, decided: 'approved' } : x))
                          );
                          onApprovalChanged();
                        }}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-sky-500/20 text-sky-300 border border-sky-500/40 cursor-pointer"
                      >
                        <Check className="w-3 h-3" /> Approve &amp; Save Rule
                      </button>
                      <button
                        onClick={async () => {
                          await api.decideApproval(item.approvalId!, false, 'Denied in chat', false);
                          setLiveItems((prev) =>
                            prev.map((x, i) => (i === idx ? { ...x, decided: 'denied' } : x))
                          );
                          onApprovalChanged();
                        }}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
                      >
                        <X className="w-3 h-3" /> Deny
                      </button>
                    </div>
                  )}
                </div>
              )}
              {item.kind === 'error' && <div className="text-[var(--danger)]">{item.text}</div>}
            </div>
          ))}
        </div>

        <form onSubmit={handleSend} className="mt-3 flex gap-2 pt-3 border-t border-[var(--border)]">
          <input
            value={input}
            onChange={(e) => setInput(e.target.value)}
            placeholder="Ask the workspace assistant to inspect ports, run tests, or attach continuations..."
            className="flex-1 text-xs px-3 py-2 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
          />
          {streaming && activeId ? (
            <button
              type="button"
              onClick={() => void api.cancelChatTurn(activeId)}
              className="inline-flex items-center gap-1 text-xs px-3 py-2 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
            >
              <Square className="w-3.5 h-3.5" /> Stop
            </button>
          ) : (
            <button
              type="submit"
              disabled={!input.trim()}
              className="inline-flex items-center gap-1 text-xs px-3 py-2 rounded bg-[var(--accent)] text-slate-950 font-medium disabled:opacity-50 cursor-pointer"
            >
              <Send className="w-3.5 h-3.5" /> Send
            </button>
          )}
        </form>
      </section>
    </div>
  );
};
