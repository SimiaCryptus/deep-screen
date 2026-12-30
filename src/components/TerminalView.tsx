import React, { useEffect, useRef, useState } from 'react';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { Hand, Square, Unlock } from 'lucide-react';
import { api, getApiBase, getConnectionMode } from '../api/client';
import { themes } from '../themes.js';

import type { TerminalStreamTab } from '../urlState';

interface Props {
  execId: string | null;
  themeId: string;
  streamTab: TerminalStreamTab;
  onStreamTabChange: (tab: TerminalStreamTab) => void;
}

export const TerminalView: React.FC<Props> = ({
  execId,
  themeId,
  streamTab,
  onStreamTabChange,
}) => {
  const containerRef = useRef<HTMLDivElement>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const [live, setLive] = useState(false);
  const [controlled, setControlled] = useState(false);
  const [staticLogs, setStaticLogs] = useState('');

  useEffect(() => {
    if (!execId) return;
    if (streamTab !== 'live') {
      void api.getLogs(execId, streamTab).then((r) => setStaticLogs(r.text || '(empty)'));
      return;
    }

    const activeTheme = themes.find((t) => t.id === themeId) ?? themes[0];
    const term = new Terminal({
      convertEol: true,
      fontSize: 13,
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
      theme: {
        background: activeTheme.swatches.canvas,
        foreground: activeTheme.swatches.text,
        cursor: activeTheme.swatches.brand,
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    if (containerRef.current) {
      containerRef.current.innerHTML = '';
      term.open(containerRef.current);
      fit.fit();
    }

    if (getConnectionMode() === 'demo') {
      setLive(execId === 'exec_01JDEV01' || execId === 'exec_01JPTY01' || execId === 'exec_01JML01');
      void Promise.all([
        api.getLogs(execId, 'pty'),
        api.getLogs(execId, 'stdout'),
        api.getLogs(execId, 'stderr'),
      ]).then(([pty, out, err]) => {
        const initial = pty.text || out.text || err.text || '(no output)\r\n';
        term.write(initial);
      });
      const dataDisp = term.onData((data) => {
        if (data === '\r') {
          term.write('\r\n\x1b[90m[demo pty] command received\x1b[0m\r\n$ ');
        } else {
          term.write(data);
        }
      });
      const onResize = () => {
        try {
          fit.fit();
        } catch {
          // ignore
        }
      };
      window.addEventListener('resize', onResize);
      const ro = new ResizeObserver(() => onResize());
      if (containerRef.current) {
        ro.observe(containerRef.current);
      }
      return () => {
        ro.disconnect();
        window.removeEventListener('resize', onResize);
        dataDisp.dispose();
        term.dispose();
      };
    }

    const base = getApiBase();
    const wsBase = base
      ? base.replace(/^http/, 'ws')
      : `${window.location.protocol === 'https:' ? 'wss:' : 'ws:'}//${window.location.host}`;
    const ws = new WebSocket(`${wsBase}/api/v1/executions/${encodeURIComponent(execId)}/attach`);
    wsRef.current = ws;

    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data);
        if (msg.type === 'replay') {
          setLive(Boolean(msg.live));
          if (msg.data) term.write(msg.data);
        } else if (msg.type === 'output' && msg.data) {
          term.write(msg.data);
        }
      } catch {
        term.write(String(ev.data));
      }
    };

    const dataDisp = term.onData((data) => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'input', data }));
      }
    });

    const onResize = () => {
      try {
        fit.fit();
      } catch {
        // ignore transient fit errors during unmount
      }
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'resize', cols: term.cols, rows: term.rows }));
      }
    };
    window.addEventListener('resize', onResize);
    const ro = new ResizeObserver(() => onResize());
    if (containerRef.current) {
      ro.observe(containerRef.current);
    }

    return () => {
      ro.disconnect();
      window.removeEventListener('resize', onResize);
      dataDisp.dispose();
      ws.close();
      term.dispose();
    };
  }, [execId, streamTab, themeId]);

  if (!execId) {
    return (
      <div className="dscr-card p-6 text-xs dscr-muted">
        Select any active or completed execution from the Environment or Graph view to attach or inspect logs.
      </div>
    );
  }

  const toggleControl = async () => {
    const next = !controlled;
    await api.controlExecution(execId, next ? 'take' : 'release');
    setControlled(next);
  };

  return (
    <div className="dscr-card p-4 flex flex-col gap-3 flex-1 min-h-[420px] h-[calc(100vh-8.5rem)]">
      <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
        <div className="flex items-center gap-2">
          <span className="font-mono text-xs font-semibold">{execId}</span>
          <span className="text-[11px] px-2 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]">
            {live ? 'LIVE' : 'HISTORICAL'}
          </span>
        </div>

        <div className="flex items-center gap-1.5">
          {(['live', 'stdout', 'stderr', 'pty', 'trace'] as const).map((tab) => (
            <button
              key={tab}
              onClick={() => onStreamTabChange(tab)}
              className={`text-xs px-2.5 py-1 rounded border cursor-pointer ${
                streamTab === tab
                  ? 'bg-[var(--accent)] text-slate-950 border-transparent font-medium'
                  : 'border-[var(--border)] hover:bg-[var(--surface-alt)]'
              }`}
            >
              {tab}
            </button>
          ))}
          {live && (
            <>
              <button
                onClick={() => void toggleControl()}
                className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-amber-500/20 text-amber-300 border border-amber-500/40 cursor-pointer"
              >
                {controlled ? <Unlock className="w-3.5 h-3.5" /> : <Hand className="w-3.5 h-3.5" />}
                {controlled ? 'Release Control' : 'Take Control'}
              </button>
              <button
                onClick={() => void api.signalExecution(execId, 'SIGTERM')}
                className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
              >
                <Square className="w-3 h-3" /> SIGTERM
              </button>
            </>
          )}
        </div>
      </div>

      {streamTab === 'live' ? (
        <div className="flex-1 min-h-0 w-full rounded-lg border border-[var(--border)] bg-[var(--bg)] p-2 overflow-hidden flex flex-col">
          <div ref={containerRef} className="dscr-xterm-host flex-1 min-h-0 w-full" />
        </div>
      ) : (
        <pre className="dscr-log-pre flex-1 min-h-0 w-full overflow-auto rounded-lg border border-[var(--border)] bg-[var(--bg)] text-[var(--text)] py-3 pl-3 pr-6 text-xs font-mono whitespace-pre-wrap break-words">
          {staticLogs}
        </pre>
      )}
    </div>
  );
};
