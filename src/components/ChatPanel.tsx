import React, { useCallback, useEffect, useRef, useState } from 'react';
import { ArrowUp, Bot, Check, Copy, Plus, RefreshCw, Send, Square, Trash2, Wrench, X } from 'lucide-react';
import {
  api,
  getApiBase,
  getConnectionMode,
  type ApprovalRequest,
  type ChatMessageRecord,
  type ChatSession,
  type ProviderStatus,
} from '../api/client';
import {
  loadSavedModel,
  loadSavedProvider,
  pickInitialModel,
  pickInitialProvider,
  saveModel,
  saveProvider,
} from '../chatSettings';
import { ChatMarkdown } from './ChatMarkdown';

interface Props {
  workspace: string;
  providers: ProviderStatus[];
  pendingApprovals: ApprovalRequest[];
  selectedSessionId: string | null;
  onSelectSession: (id: string | null, replace?: boolean) => void;
  onActiveSessionTitleChange?: (title: string | null) => void;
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
  selectedSessionId,
  onSelectSession,
  onActiveSessionTitleChange,
  onApprovalChanged,
}) => {
  const configured = providers.filter((p) => p.configured);
  const configuredNames = configured.map((p) => p.provider);
  const [sessions, setSessions] = useState<ChatSession[]>([]);
  const [messages, setMessages] = useState<ChatMessageRecord[]>([]);
  const [liveItems, setLiveItems] = useState<LiveEventItem[]>([]);
  const [selectedProvider, setSelectedProvider] = useState<string>(() => {
    const saved = loadSavedProvider();
    return saved || configured[0]?.provider || '';
  });
  const [availableModels, setAvailableModels] = useState<string[]>([]);
  const [loadingModels, setLoadingModels] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [model, setModel] = useState<string>(() => loadSavedModel(loadSavedProvider()));
  const [input, setInput] = useState('');
  const [streaming, setStreaming] = useState(false);
  const [showBackToTop, setShowBackToTop] = useState(false);
  const [copiedMsgId, setCopiedMsgId] = useState<string | null>(null);

  const activeId = selectedSessionId;
  const activeIdRef = useRef<string | null>(activeId);
  activeIdRef.current = activeId;

  const streamingSessionIdRef = useRef<string | null>(null);
  const messagesLoadSeqRef = useRef(0);
  const modelsLoadSeqRef = useRef(0);
  const transcriptScrollRef = useRef<HTMLDivElement>(null);
  const transcriptEndRef = useRef<HTMLDivElement>(null);
  const copyTimerRef = useRef<number | null>(null);

  const handleTranscriptScroll = () => {
    const el = transcriptScrollRef.current;
    setShowBackToTop(Boolean(el && el.scrollTop > 120));
  };

  const scrollToTop = () => {
    transcriptScrollRef.current?.scrollTo({ top: 0, behavior: 'smooth' });
    if (typeof window !== 'undefined' && window.scrollY > 0) {
      window.scrollTo({ top: 0, behavior: 'smooth' });
    }
  };

  const copyRawMarkdown = (id: string, raw: string) => {
    const done = () => {
      setCopiedMsgId(id);
      if (copyTimerRef.current) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedMsgId(null), 1500);
    };
    if (navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(raw).then(done).catch(() => {});
    } else {
      const ta = document.createElement('textarea');
      ta.value = raw;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      document.body.removeChild(ta);
      done();
    }
  };

  // Resolve initial/valid provider once configured providers load, respecting localStorage.
  useEffect(() => {
    if (configuredNames.length === 0) return;
    const resolved = pickInitialProvider(configuredNames, selectedProvider);
    if (resolved !== selectedProvider) {
      setSelectedProvider(resolved);
    }
    if (resolved) {
      saveProvider(resolved);
    }
  }, [providers, selectedProvider]);

  const handleProviderChange = (nextProvider: string) => {
    setSelectedProvider(nextProvider);
    saveProvider(nextProvider);
    const savedForNext = loadSavedModel(nextProvider);
    setModel(savedForNext);
  };

  const handleModelChange = (nextModel: string) => {
    setModel(nextModel);
    if (nextModel) {
      saveModel(selectedProvider, nextModel);
    }
  };

  const fetchModels = useCallback(async (providerName: string, refresh = false) => {
    if (!providerName) return;
    const seq = ++modelsLoadSeqRef.current;
    setLoadingModels(true);
    setModelsError(null);
    try {
      const res = await api.chatModels(providerName, refresh);
      if (seq !== modelsLoadSeqRef.current) return;
      setAvailableModels(res.models);
      setModel((prev) => {
        const chosen = pickInitialModel(providerName, res.models, prev);
        if (chosen) {
          saveModel(providerName, chosen);
        }
        return chosen;
      });
    } catch (e) {
      if (seq !== modelsLoadSeqRef.current) return;
      setAvailableModels([]);
      setModel('');
      setModelsError(e instanceof Error ? e.message : String(e));
    } finally {
      if (seq === modelsLoadSeqRef.current) {
        setLoadingModels(false);
      }
    }
  }, []);

  useEffect(() => {
    if (selectedProvider) {
      void fetchModels(selectedProvider, false);
    }
  }, [selectedProvider, fetchModels]);

  const pendingApprovalIds = new Set(pendingApprovals.map((a) => a.id));

  const loadSessions = useCallback(async () => {
    if (!workspace) return;
    try {
      const res = await api.listChatSessions(workspace);
      setSessions(res.sessions);
      const currentActive = activeIdRef.current;
      if (!currentActive && res.sessions[0]) {
        onSelectSession(res.sessions[0].id, true);
      }
    } catch {
      // ignore transient reload errors
    }
  }, [workspace, onSelectSession]);

  useEffect(() => {
    void loadSessions();
  }, [loadSessions]);

  // Keep breadcrumb session title in sync.
  useEffect(() => {
    if (!onActiveSessionTitleChange) return;
    const found = sessions.find((s) => s.id === activeId);
    onActiveSessionTitleChange(found?.title ?? null);
  }, [sessions, activeId, onActiveSessionTitleChange]);

  // Load persisted messages when switching sessions, guarded against stale responses
  // and against clobbering an in-flight turn on a newly created session.
  useEffect(() => {
    const seq = ++messagesLoadSeqRef.current;
    if (!activeId) {
      setMessages([]);
      setLiveItems([]);
      return;
    }
    if (streamingSessionIdRef.current === activeId) {
      return;
    }
    setLiveItems([]);
    void api
      .getChatSession(activeId)
      .then((r) => {
        if (seq !== messagesLoadSeqRef.current || activeIdRef.current !== activeId) {
          return;
        }
        if (streamingSessionIdRef.current === activeId) {
          return;
        }
        setMessages(r.messages);
      })
      .catch(() => {
        // leave current messages intact on transient error
      });
  }, [activeId]);

  // Auto-scroll transcript as new messages or live stream chunks arrive.
  useEffect(() => {
    transcriptEndRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' });
  }, [messages.length, liveItems.length]);

  const handleNewSession = async () => {
    if (!workspace || !selectedProvider || !model) return;
    const s = await api.createChatSession({
      workspace,
      title: `Chat (${model})`,
      provider: selectedProvider,
      model,
    });
    onSelectSession(s.id);
    setMessages([]);
    setLiveItems([]);
    await loadSessions();
  };

  const processSseLine = (line: string) => {
    if (!line.startsWith('data:')) return;
    const raw = line.slice(5).trim();
    if (!raw) return;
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
  };

  const handleSend = async (e: React.FormEvent) => {
    e.preventDefault();
    const userMsg = input.trim();
    if (!userMsg || streaming || !workspace) return;

    setStreaming(true);
    let sid = activeId;
    let optimisticId = `optimistic_user_${Date.now()}`;

    try {
      if (!sid) {
        if (!selectedProvider || !model) {
          setLiveItems([{ kind: 'error', text: 'Select a provider and model before sending.' }]);
          setStreaming(false);
          return;
        }
        const s = await api.createChatSession({
          workspace,
          title: userMsg.slice(0, 48),
          provider: selectedProvider,
          model,
        });
        sid = s.id;
        streamingSessionIdRef.current = sid;
        activeIdRef.current = sid;
        onSelectSession(sid);
        void loadSessions();
      } else {
        streamingSessionIdRef.current = sid;
      }

      // Optimistically render the user's message immediately so it is never lost visually.
      const optimisticUserRecord: ChatMessageRecord = {
        id: optimisticId,
        session_id: sid,
        seq: Number.MAX_SAFE_INTEGER,
        role: 'user',
        content: { text: userMsg },
        created_at_ms: Date.now(),
      };
      setMessages((prev) => [...prev, optimisticUserRecord]);
      setInput('');
      setLiveItems([]);

      if (getConnectionMode() === 'demo') {
        await api.sendDemoChatTurn(sid, userMsg, (ev) => {
          if (activeIdRef.current !== sid) return;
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
        if (activeIdRef.current === sid) {
          setMessages(updated.messages);
          setLiveItems([]);
        }
        void loadSessions();
        return;
      }

      const res = await fetch(
        `${getApiBase()}/api/v1/chat/sessions/${encodeURIComponent(sid)}/messages`,
        {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ text: userMsg, max_tool_turns: 12 }),
        }
      );

      if (!res.ok) {
        let errText = `HTTP ${res.status}`;
        try {
          const bodyText = await res.text();
          const parsed = JSON.parse(bodyText);
          errText = parsed.error || bodyText || errText;
        } catch {
          // ignore
        }
        throw new Error(errText);
      }

      const reader = res.body?.getReader();
      const dec = new TextDecoder();
      let buf = '';
      while (reader) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += dec.decode(value, { stream: true });
        const lines = buf.split(/\r?\n/);
        buf = lines.pop() ?? '';
        if (activeIdRef.current === sid) {
          for (const line of lines) {
            processSseLine(line);
          }
        }
      }
      // Flush any remaining decoder bytes / final SSE line without trailing newline.
      buf += dec.decode();
      if (buf.trim() && activeIdRef.current === sid) {
        for (const line of buf.split(/\r?\n/)) {
          processSseLine(line);
        }
      }

      // Reload authoritative persisted transcript from SQLite.
      const updated = await api.getChatSession(sid);
      if (activeIdRef.current === sid) {
        setMessages(updated.messages);
        setLiveItems([]);
      }
      void loadSessions();
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      if (sid && activeIdRef.current === sid) {
        // Refresh whatever was persisted on the server, while keeping the error visible.
        try {
          const updated = await api.getChatSession(sid);
          if (activeIdRef.current === sid && updated.messages.length > 0) {
            setMessages(updated.messages);
          }
        } catch {
          // keep optimistic message visible if server is unreachable
        }
        setLiveItems((prev) => [...prev, { kind: 'error', text: message }]);
      }
    } finally {
      streamingSessionIdRef.current = null;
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
    <div className="flex-1 flex flex-col lg:flex-row gap-4 min-h-[520px] lg:h-[calc(100vh-10.25rem)] w-full">
      <aside className="w-full lg:w-72 xl:w-80 shrink-0 dscr-card p-3 flex flex-col gap-3 max-h-64 lg:max-h-none lg:h-full min-h-0">
        <div className="space-y-2 shrink-0">
          <select
            aria-label="Provider selector"
            value={selectedProvider}
            onChange={(e) => handleProviderChange(e.target.value)}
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
              onChange={(e) => handleModelChange(e.target.value)}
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
            disabled={!model || loadingModels || !workspace}
            className="w-full inline-flex items-center justify-center gap-1 text-xs px-3 py-1.5 rounded bg-[var(--accent)] text-slate-950 font-medium disabled:opacity-50 cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" /> New Chat Session
          </button>
        </div>

        <div className="flex-1 min-h-0 overflow-auto space-y-1 pr-0.5">
          {sessions.map((s) => (
            <div
              key={s.id}
              onClick={() => onSelectSession(s.id)}
              className={`flex items-center justify-between gap-2 p-2 rounded text-xs cursor-pointer ${
                activeId === s.id
                  ? 'bg-[var(--surface-alt)] border border-[var(--accent)]'
                  : 'hover:bg-[var(--surface-alt)]'
              }`}
            >
              <div className="truncate">
                <div className="font-medium truncate">{s.title}</div>
                <div className="text-[10px] dscr-muted truncate">
                  {s.provider} · {s.model}
                </div>
              </div>
              <button
                onClick={async (e) => {
                  e.stopPropagation();
                  await api.deleteChatSession(s.id);
                  if (activeId === s.id) onSelectSession(null);
                  await loadSessions();
                }}
                aria-label={`Delete session ${s.title}`}
                className="p-1 hover:text-[var(--danger)] cursor-pointer shrink-0"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          ))}
        </div>
      </aside>

      <section className="flex-1 min-w-0 min-h-[420px] dscr-card p-4 flex flex-col overflow-hidden">
        <div className="relative flex-1 min-h-0 flex flex-col">
        <div
          ref={transcriptScrollRef}
          onScroll={handleTranscriptScroll}
          className="flex-1 min-h-0 overflow-auto space-y-3 pr-1"
        >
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
            const rawMarkdown =
              typeof m.content.text === 'string'
                ? m.content.text
                : JSON.stringify(m.content, null, 2);

            return (
              <div
                key={m.id}
                className={`p-3 rounded-lg text-xs ${
                  m.role === 'user'
                    ? 'bg-sky-500/15 border border-sky-500/30 ml-6'
                    : m.role === 'error'
                    ? 'bg-rose-500/15 border border-rose-500/40 text-rose-200'
                    : m.role === 'tool'
                    ? 'bg-[var(--surface-alt)] border border-[var(--border)] text-[11px]'
                    : 'bg-[var(--surface-alt)] border border-[var(--border)] mr-4'
                }`}
              >
                <div className="text-[10px] uppercase font-semibold dscr-muted mb-1 flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 min-w-0">
                    {m.role === 'tool' && <Wrench className="w-3 h-3 shrink-0" />}
                    <span>{m.role === 'tool' ? `tool · ${toolName}` : m.role}</span>
                    {m.linked_op_id && <span className="font-mono truncate">· {m.linked_op_id}</span>}
                  </div>
                  <button
                    type="button"
                    onClick={() => copyRawMarkdown(m.id, rawMarkdown)}
                    title="Copy raw Markdown to clipboard"
                    aria-label="Copy raw Markdown"
                    className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded border border-[var(--border)] hover:border-[var(--accent)] hover:text-[var(--text)] normal-case font-normal cursor-pointer shrink-0"
                  >
                    {copiedMsgId === m.id ? (
                      <>
                        <Check className="w-3 h-3 text-[var(--success)]" />
                        <span>Copied</span>
                      </>
                    ) : (
                      <>
                        <Copy className="w-3 h-3" />
                        <span>Copy MD</span>
                      </>
                    )}
                  </button>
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
              {item.kind === 'text' && (
                <div>
                  <div className="flex justify-end mb-1">
                    <button
                      type="button"
                      onClick={() => copyRawMarkdown(`live_${idx}`, item.text ?? '')}
                      title="Copy raw Markdown to clipboard"
                      aria-label="Copy raw Markdown"
                      className="inline-flex items-center gap-1 text-[10px] px-1.5 py-0.5 rounded border border-[var(--border)] dscr-muted hover:border-[var(--accent)] hover:text-[var(--text)] cursor-pointer"
                    >
                      {copiedMsgId === `live_${idx}` ? (
                        <>
                          <Check className="w-3 h-3 text-[var(--success)]" />
                          <span>Copied</span>
                        </>
                      ) : (
                        <>
                          <Copy className="w-3 h-3" />
                          <span>Copy MD</span>
                        </>
                      )}
                    </button>
                  </div>
                  <ChatMarkdown content={item.text ?? ''} />
                </div>
              )}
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
          <div ref={transcriptEndRef} />
        </div>
        {showBackToTop && (
          <button
            type="button"
            onClick={scrollToTop}
            title="Scroll back to top of conversation"
            aria-label="Back to top"
            className="absolute bottom-3 right-4 inline-flex items-center gap-1 text-xs px-2.5 py-1.5 rounded-full bg-[var(--surface)] border border-[var(--border)] shadow-lg hover:border-[var(--accent)] text-[var(--text)] cursor-pointer z-10"
          >
            <ArrowUp className="w-3.5 h-3.5 text-[var(--accent)]" />
            <span>Back to top</span>
          </button>
        )}
        </div>

        <form onSubmit={handleSend} className="mt-3 flex gap-2 pt-3 border-t border-[var(--border)] shrink-0">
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
              disabled={!input.trim() || !workspace}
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
