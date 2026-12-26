import { describe, expect, it } from 'vitest';
import type { DependencyEdge, Operation } from '../api/client';
import {
  CANVAS_PADDING,
  NODE_HEIGHT,
  NODE_WIDTH,
  computeGraphLayout,
  formatEdgeCondition,
} from './graphLayout';

function makeOp(
  id: string,
  graphId = 'g1',
  createdAt = 1000,
  updatedAt = createdAt
): Operation {
  return {
    id,
    graph_id: graphId,
    workspace: '/ws',
    created_by: 'test',
    intent: { summary: `Task ${id}`, tags: [] },
    spec: {
      command: ['echo', id],
      cwd: '/ws',
      env_overrides: {},
      interactive: false,
      max_retries: 0,
    },
    join_mode: 'all',
    state: 'succeeded',
    revision: 1,
    created_at_ms: createdAt,
    updated_at_ms: updatedAt,
  };
}

function makeEdge(
  id: string,
  from: string,
  to: string,
  condition: DependencyEdge['condition'] = 'on_success'
): DependencyEdge {
  return {
    id,
    from_op_id: from,
    to_op_id: to,
    condition,
    created_at_ms: 1000,
  };
}

describe('computeGraphLayout', () => {
  it('handles empty graphs', () => {
    const res = computeGraphLayout([], []);
    expect(res.nodes).toEqual([]);
    expect(res.edges).toEqual([]);
    expect(res.components).toEqual([]);
    expect(res.width).toBe(0);
    expect(res.height).toBe(0);
  });

  it('lists unrelated standalone nodes vertically in a single column', () => {
    const ops = [
      makeOp('op_a', 'g1', 1000, 3000),
      makeOp('op_b', 'g2', 2000, 2000),
      makeOp('op_c', 'g3', 3000, 1000),
    ];
    const res = computeGraphLayout(ops, []);

    expect(res.components).toHaveLength(3);
    expect(res.components.every((c) => c.isStandalone)).toBe(true);
    expect(res.nodes).toHaveLength(3);

    // All unrelated nodes share the same X coordinate and increase strictly in Y
    expect(res.nodes[0].x).toBe(CANVAS_PADDING);
    expect(res.nodes[1].x).toBe(CANVAS_PADDING);
    expect(res.nodes[2].x).toBe(CANVAS_PADDING);
    expect(res.nodes[0].y).toBeLessThan(res.nodes[1].y);
    expect(res.nodes[1].y).toBeLessThan(res.nodes[2].y);
    expect(res.nodes[1].y - res.nodes[0].y).toBeGreaterThanOrEqual(NODE_HEIGHT);
  });

  it('lays out a connected chain left-to-right', () => {
    const ops = [makeOp('a', 'g1', 1), makeOp('b', 'g1', 2), makeOp('c', 'g1', 3)];
    const edges = [makeEdge('e1', 'a', 'b'), makeEdge('e2', 'b', 'c')];
    const res = computeGraphLayout(ops, edges);

    expect(res.components).toHaveLength(1);
    expect(res.components[0].isStandalone).toBe(false);

    const byId = new Map(res.nodes.map((n) => [n.op.id, n]));
    expect(byId.get('a')!.layer).toBe(0);
    expect(byId.get('b')!.layer).toBe(1);
    expect(byId.get('c')!.layer).toBe(2);

    expect(byId.get('a')!.x).toBeLessThan(byId.get('b')!.x);
    expect(byId.get('b')!.x).toBeLessThan(byId.get('c')!.x);
    expect(byId.get('a')!.y).toBe(byId.get('b')!.y);
    expect(byId.get('b')!.y).toBe(byId.get('c')!.y);
    expect(res.edges).toHaveLength(2);
  });

  it('centers parent node vertically across branching children and places unrelated nodes below', () => {
    const ops = [
      makeOp('root', 'g1', 100),
      makeOp('ok_branch', 'g1', 200),
      makeOp('fail_branch', 'g1', 300),
      makeOp('solo_1', 'g2', 400),
      makeOp('solo_2', 'g3', 500),
    ];
    const edges = [
      makeEdge('e1', 'root', 'ok_branch', 'on_success'),
      makeEdge('e2', 'root', 'fail_branch', 'on_failure'),
    ];
    const res = computeGraphLayout(ops, edges);

    const byId = new Map(res.nodes.map((n) => [n.op.id, n]));
    const root = byId.get('root')!;
    const ok = byId.get('ok_branch')!;
    const fail = byId.get('fail_branch')!;
    const solo1 = byId.get('solo_1')!;
    const solo2 = byId.get('solo_2')!;

    // Root is vertically centered between its two children
    expect(root.y).toBeCloseTo((ok.y + fail.y) / 2, 1);
    expect(ok.x).toBe(fail.x);
    expect(ok.x).toBeGreaterThanOrEqual(root.x + NODE_WIDTH);

    // Unrelated nodes are stacked vertically below the connected graph (most recently updated first)
    const graphBottom = Math.max(ok.y, fail.y) + NODE_HEIGHT;
    expect(solo2.y).toBeGreaterThan(graphBottom);
    expect(solo1.y).toBeGreaterThan(solo2.y + NODE_HEIGHT);
    expect(solo1.x).toBe(solo2.x);
  });

  it('handles cycles defensively without hanging', () => {
    const ops = [makeOp('a', 'g1', 1), makeOp('b', 'g1', 2)];
    const edges = [makeEdge('e1', 'a', 'b'), makeEdge('e2', 'b', 'a')];
    const res = computeGraphLayout(ops, edges);

    expect(res.nodes).toHaveLength(2);
    expect(res.edges).toHaveLength(2);
    expect(res.edges.some((e) => e.isBackEdge)).toBe(true);
  });

  it('formats object edge conditions cleanly', () => {
    expect(formatEdgeCondition('on_success')).toBe('on_success');
    expect(formatEdgeCondition({ on_exit_code: 42 })).toBe('exit=42');
  });
});
