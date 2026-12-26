import type { DependencyEdge, Operation } from '../api/client';

export const NODE_WIDTH = 272;
export const NODE_HEIGHT = 112;
export const COL_GAP = 112;
export const ROW_GAP = 28;
export const COMPONENT_GAP = 40;
export const STANDALONE_GAP = 16;
export const COMPONENT_HEADER_HEIGHT = 24;
export const CANVAS_PADDING = 28;

export interface LayoutNode {
  op: Operation;
  componentId: number;
  layer: number;
  row: number;
  x: number;
  y: number;
  width: number;
  height: number;
  inDegree: number;
  outDegree: number;
}

export interface LayoutEdge {
  edge: DependencyEdge;
  from: LayoutNode;
  to: LayoutNode;
  path: string;
  labelX: number;
  labelY: number;
  label: string;
  conditionKey: string;
  isBackEdge: boolean;
}

export interface LayoutComponent {
  id: number;
  graphIds: string[];
  isStandalone: boolean;
  nodeIds: string[];
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface GraphLayoutResult {
  nodes: LayoutNode[];
  edges: LayoutEdge[];
  components: LayoutComponent[];
  width: number;
  height: number;
}

export function formatEdgeCondition(condition: DependencyEdge['condition']): string {
  if (typeof condition === 'string') return condition;
  if (condition && typeof condition === 'object' && 'on_exit_code' in condition) {
    return `exit=${condition.on_exit_code}`;
  }
  return JSON.stringify(condition);
}

export function conditionKind(condition: DependencyEdge['condition']): string {
  if (typeof condition === 'string') return condition;
  if (condition && typeof condition === 'object' && 'on_exit_code' in condition) {
    return 'on_exit_code';
  }
  return 'other';
}

function cubicPoint(
  p0: number,
  p1: number,
  p2: number,
  p3: number,
  t: number
): number {
  const mt = 1 - t;
  return (
    mt * mt * mt * p0 +
    3 * mt * mt * t * p1 +
    3 * mt * t * t * p2 +
    t * t * t * p3
  );
}

export function computeGraphLayout(
  operations: Operation[],
  edges: DependencyEdge[]
): GraphLayoutResult {
  if (operations.length === 0) {
    return { nodes: [], edges: [], components: [], width: 0, height: 0 };
  }

  const opById = new Map<string, Operation>();
  for (const op of operations) {
    opById.set(op.id, op);
  }

  // Keep only edges whose endpoints both exist in this operation set
  const validEdges = edges.filter(
    (e) => opById.has(e.from_op_id) && opById.has(e.to_op_id) && e.from_op_id !== e.to_op_id
  );

  // Build directed and undirected adjacency lists
  const outgoing = new Map<string, DependencyEdge[]>();
  const incoming = new Map<string, DependencyEdge[]>();
  const undirected = new Map<string, Set<string>>();

  for (const op of operations) {
    outgoing.set(op.id, []);
    incoming.set(op.id, []);
    undirected.set(op.id, new Set());
  }

  for (const edge of validEdges) {
    outgoing.get(edge.from_op_id)!.push(edge);
    incoming.get(edge.to_op_id)!.push(edge);
    undirected.get(edge.from_op_id)!.add(edge.to_op_id);
    undirected.get(edge.to_op_id)!.add(edge.from_op_id);
  }

  // 1. Weakly Connected Components (WCC)
  const visited = new Set<string>();
  const rawComponents: Operation[][] = [];

  for (const op of operations) {
    if (visited.has(op.id)) continue;
    const comp: Operation[] = [];
    const queue: string[] = [op.id];
    visited.add(op.id);
    while (queue.length > 0) {
      const curr = queue.shift()!;
      comp.push(opById.get(curr)!);
      for (const next of undirected.get(curr)!) {
        if (!visited.has(next)) {
          visited.add(next);
          queue.push(next);
        }
      }
    }
    rawComponents.push(comp);
  }

  // Sort components: multi-node connected DAGs first, then standalone unrelated nodes.
  // Within each bucket, sort by most recently updated descending, then id for stability.
  rawComponents.sort((a, b) => {
    const aMulti = a.length > 1 ? 0 : 1;
    const bMulti = b.length > 1 ? 0 : 1;
    if (aMulti !== bMulti) return aMulti - bMulti;
    const aLatest = Math.max(...a.map((o) => o.updated_at_ms || o.created_at_ms));
    const bLatest = Math.max(...b.map((o) => o.updated_at_ms || o.created_at_ms));
    if (aLatest !== bLatest) return bLatest - aLatest;
    return a[0].id.localeCompare(b[0].id);
  });

  const layoutNodes: LayoutNode[] = [];
  const nodeById = new Map<string, LayoutNode>();
  const components: LayoutComponent[] = [];

  let cursorY = CANVAS_PADDING;
  let maxRight = CANVAS_PADDING;
  let prevWasStandalone = false;

  rawComponents.forEach((compOps, compIdx) => {
    const isStandalone = compOps.length === 1;

    if (compIdx > 0) {
      cursorY += isStandalone && prevWasStandalone ? STANDALONE_GAP : COMPONENT_GAP;
    }

    const graphIds = Array.from(new Set(compOps.map((o) => o.graph_id)));
    const compStartY = cursorY;

    if (isStandalone) {
      const op = compOps[0];
      const node: LayoutNode = {
        op,
        componentId: compIdx,
        layer: 0,
        row: 0,
        x: CANVAS_PADDING,
        y: cursorY,
        width: NODE_WIDTH,
        height: NODE_HEIGHT,
        inDegree: 0,
        outDegree: 0,
      };
      layoutNodes.push(node);
      nodeById.set(op.id, node);
      components.push({
        id: compIdx,
        graphIds,
        isStandalone: true,
        nodeIds: [op.id],
        x: CANVAS_PADDING,
        y: compStartY,
        width: NODE_WIDTH,
        height: NODE_HEIGHT,
      });
      maxRight = Math.max(maxRight, CANVAS_PADDING + NODE_WIDTH);
      cursorY += NODE_HEIGHT;
      prevWasStandalone = true;
      return;
    }

    // Reserve vertical space for the component header label on multi-node graphs
    const nodesTopY = cursorY + COMPONENT_HEADER_HEIGHT;

    const compIds = new Set(compOps.map((o) => o.id));
    const compEdges = validEdges.filter(
      (e) => compIds.has(e.from_op_id) && compIds.has(e.to_op_id)
    );

    // 2. Assign topological layers (longest-path relaxation with cycle guard)
    const layerOf = new Map<string, number>();
    const roots = compOps.filter((o) => incoming.get(o.id)!.length === 0);

    for (const op of compOps) {
      layerOf.set(op.id, 0);
    }

    // If pure cycle with no roots, seed earliest node at layer 0 and run bounded relaxation
    const maxPasses = compOps.length;
    for (let pass = 0; pass < maxPasses; pass++) {
      let changed = false;
      for (const edge of compEdges) {
        const fromL = layerOf.get(edge.from_op_id)!;
        const toL = layerOf.get(edge.to_op_id)!;
        if (fromL + 1 > toL && fromL + 1 < compOps.length) {
          layerOf.set(edge.to_op_id, fromL + 1);
          changed = true;
        }
      }
      if (!changed) break;
    }

    // Ensure roots stay at 0 (they always do since inDegree == 0)
    void roots;

    // Group nodes by layer
    const maxLayer = Math.max(...Array.from(layerOf.values()));
    const layers: Operation[][] = Array.from({ length: maxLayer + 1 }, () => []);
    for (const op of compOps) {
      layers[layerOf.get(op.id)!].push(op);
    }

    // 3. Order nodes within each layer using parent barycenter to reduce crossings
    const rowOf = new Map<string, number>();
    layers.forEach((layerOps, lIdx) => {
      if (lIdx === 0) {
        layerOps.sort(
          (a, b) => a.created_at_ms - b.created_at_ms || a.id.localeCompare(b.id)
        );
      } else {
        layerOps.sort((a, b) => {
          const avgParentRow = (opId: string) => {
            const inc = incoming.get(opId)!;
            const parentRows = inc
              .map((e) => rowOf.get(e.from_op_id))
              .filter((r): r is number => r !== undefined);
            if (parentRows.length === 0) return Number.MAX_SAFE_INTEGER;
            return parentRows.reduce((s, r) => s + r, 0) / parentRows.length;
          };
          const ra = avgParentRow(a.id);
          const rb = avgParentRow(b.id);
          if (ra !== rb) return ra - rb;
          return a.created_at_ms - b.created_at_ms || a.id.localeCompare(b.id);
        });
      }
      layerOps.forEach((op, rIdx) => {
        rowOf.set(op.id, rIdx);
      });
    });

    // Compute component dimensions and vertically center narrower layers
    const maxRows = Math.max(...layers.map((l) => l.length));
    const compNodesHeight = maxRows * NODE_HEIGHT + Math.max(0, maxRows - 1) * ROW_GAP;
    const compWidth =
      (maxLayer + 1) * NODE_WIDTH + Math.max(0, maxLayer) * COL_GAP;

    layers.forEach((layerOps, lIdx) => {
      const layerHeight =
        layerOps.length * NODE_HEIGHT + Math.max(0, layerOps.length - 1) * ROW_GAP;
      const offsetY = (compNodesHeight - layerHeight) / 2;

      layerOps.forEach((op, rIdx) => {
        const x = CANVAS_PADDING + lIdx * (NODE_WIDTH + COL_GAP);
        const y = nodesTopY + offsetY + rIdx * (NODE_HEIGHT + ROW_GAP);
        const node: LayoutNode = {
          op,
          componentId: compIdx,
          layer: lIdx,
          row: rIdx,
          x,
          y,
          width: NODE_WIDTH,
          height: NODE_HEIGHT,
          inDegree: incoming.get(op.id)!.length,
          outDegree: outgoing.get(op.id)!.length,
        };
        layoutNodes.push(node);
        nodeById.set(op.id, node);
      });
    });

    components.push({
      id: compIdx,
      graphIds,
      isStandalone: false,
      nodeIds: compOps.map((o) => o.id),
      x: CANVAS_PADDING,
      y: compStartY,
      width: compWidth,
      height: COMPONENT_HEADER_HEIGHT + compNodesHeight,
    });

    maxRight = Math.max(maxRight, CANVAS_PADDING + compWidth);
    cursorY = nodesTopY + compNodesHeight;
    prevWasStandalone = false;
  });

  // 4. Route edges with smooth cubic Beziers
  const layoutEdges: LayoutEdge[] = [];
  for (const edge of validEdges) {
    const from = nodeById.get(edge.from_op_id);
    const to = nodeById.get(edge.to_op_id);
    if (!from || !to) continue;

    const x1 = from.x + from.width;
    const y1 = from.y + from.height / 2;
    const x2 = to.x;
    const y2 = to.y + to.height / 2;
    const isBackEdge = from.layer >= to.layer;

    let path: string;
    let labelX: number;
    let labelY: number;

    if (isBackEdge) {
      // Route back-edges in a gentle loop underneath both nodes
      const loopY = Math.max(from.y + from.height, to.y + to.height) + 34;
      const cx1 = x1 + 42;
      const cx2 = x2 - 42;
      path = `M ${x1} ${y1} C ${cx1} ${loopY}, ${cx2} ${loopY}, ${x2} ${y2}`;
      labelX = cubicPoint(x1, cx1, cx2, x2, 0.5);
      labelY = cubicPoint(y1, loopY, loopY, y2, 0.5);
    } else if (to.layer - from.layer > 1 && Math.abs(y1 - y2) < NODE_HEIGHT * 0.6) {
      // Skip-layer horizontal edge: arch gently above intermediate layer nodes
      const archY = Math.min(from.y, to.y) - 24;
      const cx1 = x1 + (x2 - x1) * 0.3;
      const cx2 = x1 + (x2 - x1) * 0.7;
      path = `M ${x1} ${y1} C ${cx1} ${archY}, ${cx2} ${archY}, ${x2} ${y2}`;
      labelX = cubicPoint(x1, cx1, cx2, x2, 0.5);
      labelY = cubicPoint(y1, archY, archY, y2, 0.5);
    } else {
      const dx = Math.max(48, (x2 - x1) * 0.5);
      const cx1 = x1 + dx;
      const cx2 = x2 - dx;
      path = `M ${x1} ${y1} C ${cx1} ${y1}, ${cx2} ${y2}, ${x2} ${y2}`;
      labelX = cubicPoint(x1, cx1, cx2, x2, 0.5);
      labelY = cubicPoint(y1, y1, y2, y2, 0.5);
    }

    layoutEdges.push({
      edge,
      from,
      to,
      path,
      labelX,
      labelY,
      label: formatEdgeCondition(edge.condition),
      conditionKey: conditionKind(edge.condition),
      isBackEdge,
    });
  }

  return {
    nodes: layoutNodes,
    edges: layoutEdges,
    components,
    width: Math.max(maxRight + CANVAS_PADDING, NODE_WIDTH + CANVAS_PADDING * 2),
    height: cursorY + CANVAS_PADDING,
  };
}
