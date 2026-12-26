import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  ArrowRight,
  GitBranch,
  Maximize2,
  Plus,
  RefreshCw,
  RotateCcw,
  Terminal,
  X,
  XCircle,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import {
  api,
  type DependencyEdge,
  type Execution,
  type GraphSnapshot,
  type Operation,
} from '../api/client';
import {
  CANVAS_PADDING,
  computeGraphLayout,
  formatEdgeCondition,
  type LayoutEdge,
  type LayoutNode,
} from './graphLayout';

interface Props {
  workspace: string;
  selectedGraphId: string | null;
  onSelectGraph: (id: string | null) => void;
  selectedOpId: string | null;
  onSelectOp: (id: string | null) => void;
  onInspectExec: (execId: string) => void;
}

const MIN_ZOOM = 0.45;
const MAX_ZOOM = 1.5;

function edgeColorVar(conditionKey: string): string {
  switch (conditionKey) {
    case 'on_success':
      return 'var(--success)';
    case 'on_failure':
      return 'var(--danger)';
    case 'on_settled':
      return 'var(--accent)';
    case 'on_cancelled':
      return 'var(--warn)';
    default:
      return 'var(--text-muted)';
  }
}

function edgeMarkerId(conditionKey: string): string {
  switch (conditionKey) {
    case 'on_success':
      return 'dscr-arrow-success';
    case 'on_failure':
      return 'dscr-arrow-failure';
    case 'on_settled':
      return 'dscr-arrow-settled';
    case 'on_cancelled':
      return 'dscr-arrow-cancelled';
    default:
      return 'dscr-arrow-default';
  }
}

function stateBadgeClass(state: string): string {
  switch (state) {
    case 'succeeded':
      return 'bg-emerald-500/20 text-emerald-300 border-emerald-500/30';
    case 'running':
      return 'bg-sky-500/20 text-sky-300 border-sky-500/30';
    case 'failed':
    case 'denied':
      return 'bg-rose-500/20 text-rose-300 border-rose-500/30';
    case 'awaiting_approval':
      return 'bg-amber-500/20 text-amber-300 border-amber-500/30';
    default:
      return 'bg-slate-500/20 text-slate-300 border-slate-500/30';
  }
}

function stateAccentColor(state: string): string {
  switch (state) {
    case 'succeeded':
      return 'var(--success)';
    case 'running':
      return 'var(--accent)';
    case 'failed':
    case 'denied':
      return 'var(--danger)';
    case 'awaiting_approval':
      return 'var(--warn)';
    default:
      return 'var(--text-muted)';
  }
}

function shortActor(actor: string): string {
  const parts = actor.split(':');
  if (parts.length >= 2) return `${parts[0]}:${parts[1]}`;
  return actor;
}

export const GraphView: React.FC<Props> = ({
  workspace,
  selectedGraphId,
  onSelectGraph,
  selectedOpId,
  onSelectOp,
  onInspectExec,
}) => {
  const [ops, setOps] = useState<Operation[]>([]);
  const [graph, setGraph] = useState<GraphSnapshot | null>(null);
  const [loading, setLoading] = useState(false);
  const setSelectedOpId = onSelectOp;
  const [attachTarget, setAttachTarget] = useState<string | null>(null);
  const [cond, setCond] = useState('on_success');
  const [followCmd, setFollowCmd] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [zoom, setZoom] = useState(1);

  const canvasRef = useRef<HTMLDivElement | null>(null);
  const dragState = useRef<{
    active: boolean;
    startX: number;
    startY: number;
    scrollLeft: number;
    scrollTop: number;
    moved: boolean;
  }>({ active: false, startX: 0, startY: 0, scrollLeft: 0, scrollTop: 0, moved: false });

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await api.listOperations(workspace);
      setOps(res.operations);

      const gids = Array.from(new Set(res.operations.map((o) => o.graph_id)));
      if (gids.length === 0) {
        setGraph(null);
        setSelectedOpId(null);
        return;
      }

      const activeGid =
        selectedGraphId && gids.includes(selectedGraphId) ? selectedGraphId : null;

      if (selectedGraphId && !activeGid) {
        onSelectGraph(null);
      }

      if (activeGid) {
        const g = await api.getGraph(activeGid);
        setGraph(g);
      } else {
        const snapshots = await Promise.all(gids.map((gid) => api.getGraph(gid)));
        const opMap = new Map<string, Operation>();
        const edgeMap = new Map<string, DependencyEdge>();
        const execMap = new Map<string, Execution>();
        for (const snap of snapshots) {
          for (const op of snap.operations) opMap.set(op.id, op);
          for (const edge of snap.edges) edgeMap.set(edge.id, edge);
          for (const ex of snap.executions) execMap.set(ex.id, ex);
        }
        setGraph({
          graph_id: '__all__',
          operations: Array.from(opMap.values()),
          edges: Array.from(edgeMap.values()),
          executions: Array.from(execMap.values()),
        });
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [workspace, selectedGraphId, onSelectGraph]);

  useEffect(() => {
    void load();
  }, [load]);

  const uniqueGraphs = useMemo(() => {
    const counts = new Map<string, number>();
    for (const op of ops) {
      counts.set(op.graph_id, (counts.get(op.graph_id) ?? 0) + 1);
    }
    return Array.from(counts.entries()).map(([id, count]) => ({ id, count }));
  }, [ops]);

  const layout = useMemo(() => {
    if (!graph) return computeGraphLayout([], []);
    return computeGraphLayout(graph.operations, graph.edges);
  }, [graph]);

  // Keep selectedOpId valid when graph changes
  useEffect(() => {
    if (!graph || !selectedOpId) return;
    if (!graph.operations.some((o) => o.id === selectedOpId)) {
      setSelectedOpId(null);
      setAttachTarget(null);
    }
  }, [graph, selectedOpId, setSelectedOpId]);

  const execsByOp = useMemo(() => {
    const map = new Map<string, Execution[]>();
    if (!graph) return map;
    for (const ex of graph.executions) {
      const list = map.get(ex.op_id) ?? [];
      list.push(ex);
      map.set(ex.op_id, list);
    }
    for (const list of map.values()) {
      list.sort((a, b) => a.attempt - b.attempt);
    }
    return map;
  }, [graph]);

  const selectedOp = useMemo(
    () => graph?.operations.find((o) => o.id === selectedOpId) ?? null,
    [graph, selectedOpId]
  );

  const connectedNodeIds = useMemo(() => {
    if (!selectedOpId) return null;
    const set = new Set<string>([selectedOpId]);
    for (const le of layout.edges) {
      if (le.edge.from_op_id === selectedOpId) set.add(le.edge.to_op_id);
      if (le.edge.to_op_id === selectedOpId) set.add(le.edge.from_op_id);
    }
    return set;
  }, [selectedOpId, layout.edges]);

  const fitToView = useCallback(() => {
    const el = canvasRef.current;
    if (!el || layout.width === 0 || layout.height === 0) return;
    const availW = Math.max(320, el.clientWidth - 24);
    const availH = Math.max(260, el.clientHeight - 24);
    const nextZoom = Math.min(1, Math.max(MIN_ZOOM, Math.min(availW / layout.width, availH / layout.height)));
    setZoom(Number(nextZoom.toFixed(2)));
    el.scrollTo({ left: 0, top: 0, behavior: 'smooth' });
  }, [layout.width, layout.height]);

  const handleCanvasWheel = (e: React.WheelEvent<HTMLDivElement>) => {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    const delta = e.deltaY < 0 ? 0.1 : -0.1;
    setZoom((z) => Number(Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, z + delta)).toFixed(2)));
  };

  const handleCanvasMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest('[data-graph-node="true"]') || target.closest('button')) return;
    const el = canvasRef.current;
    if (!el) return;
    dragState.current = {
      active: true,
      startX: e.clientX,
      startY: e.clientY,
      scrollLeft: el.scrollLeft,
      scrollTop: el.scrollTop,
      moved: false,
    };
  };

  const handleCanvasMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!dragState.current.active) return;
    const el = canvasRef.current;
    if (!el) return;
    const dx = e.clientX - dragState.current.startX;
    const dy = e.clientY - dragState.current.startY;
    if (Math.abs(dx) > 3 || Math.abs(dy) > 3) {
      dragState.current.moved = true;
    }
    el.scrollLeft = dragState.current.scrollLeft - dx;
    el.scrollTop = dragState.current.scrollTop - dy;
  };

  const handleCanvasMouseUp = () => {
    if (dragState.current.active && !dragState.current.moved) {
      setSelectedOpId(null);
      setAttachTarget(null);
    }
    dragState.current.active = false;
  };

  const handleAttach = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!attachTarget || !followCmd.trim()) return;
    const parts = followCmd.trim().match(/(?:[^\s"']+|"[^"]*"|'[^']*')+/g) ?? [];
    const argv = parts.map((p) => p.replace(/^["']|["']$/g, ''));
    if (argv.length === 0) return;
    try {
      const res = await api.attachContinuation(attachTarget, {
        condition: cond,
        operation: { command: argv, intent: { summary: `Attached (${cond})` } },
      });
      setFollowCmd('');
      setAttachTarget(null);
      setSelectedOpId(res.operation.id);
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const multiNodeComponents = layout.components.filter((c) => !c.isStandalone);
  const standaloneComponents = layout.components.filter((c) => c.isStandalone);
  const firstStandalone = standaloneComponents[0] ?? null;

  const renderEdge = (le: LayoutEdge) => {
    const isHighlighted =
      selectedOpId !== null &&
      (le.edge.from_op_id === selectedOpId || le.edge.to_op_id === selectedOpId);
    const isDimmed = selectedOpId !== null && !isHighlighted;
    const isAnimated = le.to.op.state === 'running' || le.to.op.state === 'pending';
    const color = edgeColorVar(le.conditionKey);

    return (
      <g key={le.edge.id} style={{ opacity: isDimmed ? 0.28 : 1, transition: 'opacity 150ms ease' }}>
        <path
          d={le.path}
          fill="none"
          stroke={color}
          strokeWidth={isHighlighted ? 2.6 : 1.9}
          strokeDasharray={isAnimated ? '6 4' : undefined}
          className={isAnimated ? 'dscr-edge-animated' : undefined}
          markerEnd={`url(#${edgeMarkerId(le.conditionKey)})`}
        />
      </g>
    );
  };

  const renderNodeCard = (node: LayoutNode) => {
    const { op } = node;
    const execs = execsByOp.get(op.id) ?? [];
    const latest = execs[execs.length - 1];
    const isSelected = selectedOpId === op.id;
    const isDimmed = connectedNodeIds !== null && !connectedNodeIds.has(op.id);
    const accent = stateAccentColor(op.state);
    const cmdText = op.spec.command.join(' ');
    const isActivePulse = op.state === 'running' || op.state === 'awaiting_approval';

    return (
      <div
        key={op.id}
        data-graph-node="true"
        role="button"
        tabIndex={0}
        onClick={(e) => {
          e.stopPropagation();
          setSelectedOpId(op.id);
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            setSelectedOpId(op.id);
          }
        }}
        style={{
          left: node.x,
          top: node.y,
          width: node.width,
          height: node.height,
          opacity: isDimmed ? 0.45 : 1,
          borderColor: isSelected ? 'var(--accent)' : undefined,
        }}
        className={`dscr-graph-node absolute rounded-xl border bg-[var(--surface)] transition-all select-none flex flex-col justify-between p-3 text-left cursor-pointer ${
          isSelected
            ? 'ring-2 ring-[var(--accent)]/40 shadow-lg'
            : 'border-[var(--border)] hover:border-[var(--accent)]/70 shadow-sm'
        }`}
      >
        {/* Left state stripe */}
        <span
          aria-hidden="true"
          className="absolute left-0 top-2.5 bottom-2.5 w-[3px] rounded-r-full"
          style={{ backgroundColor: accent }}
        />

        {/* Input port dot */}
        {node.inDegree > 0 && (
          <span
            aria-hidden="true"
            className="absolute -left-1.5 top-1/2 -translate-y-1/2 w-2.5 h-2.5 rounded-full border-2 border-[var(--surface)]"
            style={{ backgroundColor: accent }}
          />
        )}

        {/* Output port dot */}
        {node.outDegree > 0 && (
          <span
            aria-hidden="true"
            className="absolute -right-1.5 top-1/2 -translate-y-1/2 w-2.5 h-2.5 rounded-full border-2 border-[var(--surface)]"
            style={{ backgroundColor: accent }}
          />
        )}

        {/* Header: status dot + command + state badge */}
        <div className="flex items-start justify-between gap-2 pl-1.5">
          <div className="flex items-center gap-1.5 min-w-0">
            <span
              className={`w-2 h-2 rounded-full shrink-0 ${isActivePulse ? 'animate-pulse' : ''}`}
              style={{ backgroundColor: accent }}
            />
            <span
              className="font-mono text-xs font-semibold truncate"
              title={cmdText}
            >
              {cmdText}
            </span>
          </div>
          <span
            className={`text-[9px] uppercase font-semibold px-1.5 py-0.5 rounded-full border shrink-0 ${stateBadgeClass(
              op.state
            )}`}
          >
            {op.state.replace('_', ' ')}
          </span>
        </div>

        {/* Middle: intent summary */}
        <div
          className="text-[11px] dscr-muted truncate pl-1.5"
          title={op.intent.summary || 'No intent summary'}
        >
          {op.intent.summary || 'No intent summary'}
        </div>

        {/* Footer: metadata + quick actions */}
        <div className="flex items-center justify-between gap-2 pl-1.5 pt-1 border-t border-[var(--border)]/60">
          <div className="flex items-center gap-1.5 text-[10px] dscr-muted font-mono min-w-0 truncate">
            <span className="truncate" title={`${op.id} · ${op.created_by}`}>
              {shortActor(op.created_by)}
            </span>
            {latest && (
              <span className="px-1 py-0.2 rounded bg-[var(--surface-alt)] border border-[var(--border)] shrink-0">
                #{latest.attempt}
                {latest.exit_code !== null && latest.exit_code !== undefined
                  ? ` · ${latest.exit_code}`
                  : ''}
              </span>
            )}
          </div>

          <div className="flex items-center gap-1 shrink-0">
            {latest && (
              <button
                type="button"
                title={`View Attempt #${latest.attempt} Logs`}
                onClick={(e) => {
                  e.stopPropagation();
                  onInspectExec(latest.id);
                }}
                className="p-1 rounded hover:bg-[var(--surface-alt)] text-[var(--text-muted)] hover:text-[var(--accent)] cursor-pointer"
              >
                <Terminal className="w-3.5 h-3.5" />
              </button>
            )}
            <button
              type="button"
              title="Attach Continuation"
              onClick={(e) => {
                e.stopPropagation();
                setSelectedOpId(op.id);
                setAttachTarget(op.id);
              }}
              className="p-1 rounded hover:bg-[var(--surface-alt)] text-[var(--text-muted)] hover:text-[var(--accent)] cursor-pointer"
            >
              <Plus className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      </div>
    );
  };

  return (
    <div className="space-y-4">
      {/* Header & Controls */}
      <div className="dscr-card p-3.5 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 min-w-0">
          <GitBranch className="w-4 h-4 text-[var(--accent)] shrink-0" />
          <h2 className="text-sm font-semibold">Dynamic Execution Graph</h2>
          {graph && (
            <span className="text-[11px] dscr-muted font-mono hidden sm:inline">
              {layout.nodes.length} task{layout.nodes.length === 1 ? '' : 's'} ·{' '}
              {layout.edges.length} edge{layout.edges.length === 1 ? '' : 's'}
              {standaloneComponents.length > 0 && multiNodeComponents.length > 0
                ? ` · ${standaloneComponents.length} standalone`
                : ''}
            </span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <select
            aria-label="Select execution graph"
            value={selectedGraphId ?? ''}
            onChange={(e) => {
              const val = e.target.value;
              onSelectGraph(val === '' ? null : val);
            }}
            className="text-xs px-2.5 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
          >
            {uniqueGraphs.length === 0 ? (
              <option value="">No graphs yet</option>
            ) : (
              <>
                <option value="">
                  All graphs ({uniqueGraphs.length} · {ops.length} tasks)
                </option>
                {uniqueGraphs.map((g) => (
                  <option key={g.id} value={g.id}>
                    {g.id} ({g.count} {g.count === 1 ? 'task' : 'tasks'})
                  </option>
                ))}
              </>
            )}
          </select>

          <div className="inline-flex items-center rounded border border-[var(--border)] bg-[var(--surface-alt)] overflow-hidden">
            <button
              type="button"
              onClick={() =>
                setZoom((z) => Number(Math.max(MIN_ZOOM, z - 0.1).toFixed(2)))
              }
              title="Zoom out"
              className="p-1.5 hover:bg-[var(--surface-hover)] cursor-pointer"
            >
              <ZoomOut className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              onClick={() => setZoom(1)}
              title="Reset zoom to 100%"
              className="px-2 py-1 text-[11px] font-mono border-x border-[var(--border)] hover:bg-[var(--surface-hover)] cursor-pointer"
            >
              {Math.round(zoom * 100)}%
            </button>
            <button
              type="button"
              onClick={() =>
                setZoom((z) => Number(Math.min(MAX_ZOOM, z + 0.1).toFixed(2)))
              }
              title="Zoom in"
              className="p-1.5 hover:bg-[var(--surface-hover)] cursor-pointer"
            >
              <ZoomIn className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              onClick={fitToView}
              title="Fit graph to view"
              className="p-1.5 border-l border-[var(--border)] hover:bg-[var(--surface-hover)] cursor-pointer"
            >
              <Maximize2 className="w-3.5 h-3.5" />
            </button>
          </div>

          <button
            type="button"
            onClick={() => void load()}
            disabled={loading}
            title="Refresh graph"
            className="inline-flex items-center gap-1 text-xs px-2.5 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
          </button>
        </div>
      </div>

      {error && <div className="text-xs text-[var(--danger)]">{error}</div>}

      {!graph || layout.nodes.length === 0 ? (
        <div className="dscr-card p-6 text-xs dscr-muted">
          Submit an operation from the Environment tab, CLI, or MCP to inspect its dynamic execution graph.
        </div>
      ) : (
        <>
          {/* Interactive Node-Graph Canvas */}
          <div className="dscr-card overflow-hidden">
            {/* Legend bar */}
            <div className="px-3.5 py-2 border-b border-[var(--border)] bg-[var(--surface-alt)]/60 flex flex-wrap items-center justify-between gap-2 text-[11px] dscr-muted">
              <div className="flex flex-wrap items-center gap-3">
                <span className="inline-flex items-center gap-1.5">
                  <span className="w-3 h-0.5 rounded-full" style={{ backgroundColor: 'var(--success)' }} />
                  on_success
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="w-3 h-0.5 rounded-full" style={{ backgroundColor: 'var(--danger)' }} />
                  on_failure
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="w-3 h-0.5 rounded-full" style={{ backgroundColor: 'var(--accent)' }} />
                  on_settled
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="w-3 h-0.5 rounded-full" style={{ backgroundColor: 'var(--warn)' }} />
                  on_cancelled
                </span>
              </div>
              <span className="text-[10px]">
                Click a node to inspect · Drag canvas to pan · Ctrl+Scroll to zoom
              </span>
            </div>

            <div
              ref={canvasRef}
              onWheel={handleCanvasWheel}
              onMouseDown={handleCanvasMouseDown}
              onMouseMove={handleCanvasMouseMove}
              onMouseUp={handleCanvasMouseUp}
              onMouseLeave={handleCanvasMouseUp}
              className="dscr-graph-canvas relative overflow-auto min-h-[360px] max-h-[68vh] cursor-grab active:cursor-grabbing"
            >
              <div
                style={{
                  width: Math.max(layout.width * zoom, 1),
                  height: Math.max(layout.height * zoom, 1),
                  position: 'relative',
                }}
              >
                <div
                  style={{
                    width: layout.width,
                    height: layout.height,
                    transform: `scale(${zoom})`,
                    transformOrigin: '0 0',
                    position: 'relative',
                  }}
                >
                  {/* Multi-node component headers */}
                  {multiNodeComponents.map((comp) => (
                    <div
                      key={`hdr-${comp.id}`}
                      style={{ left: comp.x, top: comp.y }}
                      className="absolute flex items-center gap-2 text-[11px] font-mono dscr-muted select-none"
                    >
                      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-[var(--surface)] border border-[var(--border)]">
                        <GitBranch className="w-3 h-3 text-[var(--accent)]" />
                        {comp.graphIds.join(', ')}
                      </span>
                      <span>{comp.nodeIds.length} connected tasks</span>
                    </div>
                  ))}

                  {/* Divider label above vertically stacked unrelated tasks */}
                  {firstStandalone && multiNodeComponents.length > 0 && (
                    <div
                      style={{
                        left: CANVAS_PADDING,
                        top: firstStandalone.y - 26,
                        width: Math.max(layout.width - CANVAS_PADDING * 2, 280),
                      }}
                      className="absolute flex items-center gap-2 text-[11px] dscr-muted select-none"
                    >
                      <span className="font-semibold uppercase tracking-wider text-[10px]">
                        Unrelated Tasks ({standaloneComponents.length})
                      </span>
                      <span className="flex-1 border-t border-dashed border-[var(--border)]" />
                    </div>
                  )}

                  {/* SVG Edges Layer */}
                  <svg
                    width={layout.width}
                    height={layout.height}
                    className="absolute inset-0 pointer-events-none overflow-visible"
                  >
                    <defs>
                      {[
                        ['dscr-arrow-success', 'var(--success)'],
                        ['dscr-arrow-failure', 'var(--danger)'],
                        ['dscr-arrow-settled', 'var(--accent)'],
                        ['dscr-arrow-cancelled', 'var(--warn)'],
                        ['dscr-arrow-default', 'var(--text-muted)'],
                      ].map(([id, color]) => (
                        <marker
                          key={id}
                          id={id}
                          viewBox="0 0 10 10"
                          refX="8.5"
                          refY="5"
                          markerWidth="6.5"
                          markerHeight="6.5"
                          orient="auto-start-reverse"
                        >
                          <path d="M 0 1.2 L 9 5 L 0 8.8 z" fill={color} />
                        </marker>
                      ))}
                    </defs>
                    {layout.edges.map(renderEdge)}
                  </svg>

                  {/* Edge condition pill labels */}
                  {layout.edges.map((le) => {
                    const isHighlighted =
                      selectedOpId !== null &&
                      (le.edge.from_op_id === selectedOpId ||
                        le.edge.to_op_id === selectedOpId);
                    const isDimmed = selectedOpId !== null && !isHighlighted;
                    const color = edgeColorVar(le.conditionKey);
                    return (
                      <div
                        key={`lbl-${le.edge.id}`}
                        style={{
                          left: le.labelX,
                          top: le.labelY,
                          transform: 'translate(-50%, -50%)',
                          opacity: isDimmed ? 0.3 : 1,
                          borderColor: color,
                          color,
                        }}
                        className="absolute pointer-events-none px-1.5 py-0.5 rounded-full text-[10px] font-mono font-medium bg-[var(--bg)] border shadow-xs whitespace-nowrap"
                      >
                        {le.label}
                      </div>
                    );
                  })}

                  {/* Task Node Cards */}
                  {layout.nodes.map(renderNodeCard)}
                </div>
              </div>
            </div>
          </div>

          {/* Selected Node Inspector */}
          {selectedOp && (() => {
            const incoming = graph.edges.filter((e) => e.to_op_id === selectedOp.id);
            const outgoing = graph.edges.filter((e) => e.from_op_id === selectedOp.id);
            const execs = execsByOp.get(selectedOp.id) ?? [];
            const latest = execs[execs.length - 1];
            const opById = new Map(graph.operations.map((o) => [o.id, o]));

            return (
              <div className="dscr-card p-4 space-y-3">
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div className="min-w-0 space-y-0.5">
                    <div className="font-mono text-xs font-semibold break-all">
                      {selectedOp.spec.command.join(' ')}
                    </div>
                    <div className="text-[11px] dscr-muted">
                      {selectedOp.id} · graph <code>{selectedOp.graph_id}</code> · by{' '}
                      <strong>{selectedOp.created_by}</strong> · rev {selectedOp.revision} · join{' '}
                      <code>{selectedOp.join_mode}</code>
                    </div>
                    {selectedOp.intent.summary && (
                      <div className="text-xs pt-0.5">{selectedOp.intent.summary}</div>
                    )}
                  </div>
                  <div className="flex items-center gap-2 shrink-0">
                    <span
                      className={`text-[10px] uppercase font-semibold px-2 py-0.5 rounded-full border ${stateBadgeClass(
                        selectedOp.state
                      )}`}
                    >
                      {selectedOp.state}
                    </span>
                    <button
                      type="button"
                      aria-label="Close inspector"
                      onClick={() => {
                        setSelectedOpId(null);
                        setAttachTarget(null);
                      }}
                      className="p-1 rounded hover:bg-[var(--surface-alt)] cursor-pointer"
                    >
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>

                {(incoming.length > 0 || outgoing.length > 0) && (
                  <div className="flex flex-wrap gap-2 text-[11px]">
                    {incoming.map((edge) => {
                      const src = opById.get(edge.from_op_id);
                      return (
                        <button
                          key={edge.id}
                          type="button"
                          onClick={() => setSelectedOpId(edge.from_op_id)}
                          className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] font-mono cursor-pointer"
                        >
                          <span>← {src ? src.spec.command.join(' ') : edge.from_op_id}</span>
                          <span className="dscr-muted">[{formatEdgeCondition(edge.condition)}]</span>
                        </button>
                      );
                    })}
                    {outgoing.map((edge) => {
                      const dst = opById.get(edge.to_op_id);
                      return (
                        <button
                          key={edge.id}
                          type="button"
                          onClick={() => setSelectedOpId(edge.to_op_id)}
                          className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] font-mono cursor-pointer"
                        >
                          <ArrowRight className="w-3 h-3" />
                          <span>{dst ? dst.spec.command.join(' ') : edge.to_op_id}</span>
                          <span className="dscr-muted">[{formatEdgeCondition(edge.condition)}]</span>
                        </button>
                      );
                    })}
                  </div>
                )}

                <div className="flex flex-wrap items-center gap-2 pt-1">
                  {latest && (
                    <button
                      type="button"
                      onClick={() => onInspectExec(latest.id)}
                      className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                    >
                      <Terminal className="w-3.5 h-3.5" /> Attempt #{latest.attempt} Logs
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() =>
                      setAttachTarget(attachTarget === selectedOp.id ? null : selectedOp.id)
                    }
                    className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" /> Attach Continuation
                  </button>
                  <button
                    type="button"
                    onClick={async () => {
                      await api.retryOperation(selectedOp.id);
                      await load();
                    }}
                    className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)] hover:border-[var(--accent)] cursor-pointer"
                  >
                    <RotateCcw className="w-3.5 h-3.5" /> Retry
                  </button>
                  {!['succeeded', 'failed', 'cancelled', 'denied'].includes(selectedOp.state) && (
                    <button
                      type="button"
                      onClick={async () => {
                        await api.cancelOperation(selectedOp.id);
                        await load();
                      }}
                      className="inline-flex items-center gap-1 text-xs px-2.5 py-1 rounded bg-rose-500/15 text-rose-300 border border-rose-500/30 cursor-pointer"
                    >
                      <XCircle className="w-3.5 h-3.5" /> Cancel
                    </button>
                  )}
                </div>

                {attachTarget === selectedOp.id && (
                  <form
                    onSubmit={handleAttach}
                    className="mt-2 flex flex-wrap gap-2 pt-2.5 border-t border-[var(--border)]"
                  >
                    <select
                      value={cond}
                      onChange={(e) => setCond(e.target.value)}
                      className="text-xs px-2 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
                    >
                      <option value="on_success">on_success</option>
                      <option value="on_failure">on_failure</option>
                      <option value="on_settled">on_settled</option>
                      <option value="on_cancelled">on_cancelled</option>
                    </select>
                    <input
                      type="text"
                      placeholder="Follow-up command (e.g. npm test)"
                      value={followCmd}
                      onChange={(e) => setFollowCmd(e.target.value)}
                      className="flex-1 min-w-[200px] text-xs px-2.5 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
                    />
                    <button
                      type="submit"
                      className="text-xs px-3 py-1.5 rounded bg-[var(--accent)] text-slate-950 font-medium cursor-pointer"
                    >
                      Attach
                    </button>
                  </form>
                )}
              </div>
            );
          })()}
        </>
      )}
    </div>
  );
};
