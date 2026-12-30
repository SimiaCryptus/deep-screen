import { describe, expect, it } from 'vitest';
import {
  buildBreadcrumbs,
  DEFAULT_UI_STATE,
  parseUiUrlState,
  serializeUiUrlHash,
} from './urlState';

describe('urlState breadcrumbs', () => {
  it('round-trips chat session and workspace in hash breadcrumbs', () => {
    const state = {
      ...DEFAULT_UI_STATE,
      tab: 'chat' as const,
      workspace: '/projects/acme-webapp',
      chatSessionId: 'chat_01ABC',
    };
    const hash = serializeUiUrlHash(state);
    expect(hash).toBe('#/chat/chat_01ABC?ws=%2Fprojects%2Facme-webapp');

    const parsed = parseUiUrlState(hash);
    expect(parsed.tab).toBe('chat');
    expect(parsed.workspace).toBe('/projects/acme-webapp');
    expect(parsed.chatSessionId).toBe('chat_01ABC');
  });

  it('round-trips graph, op, terminal stream, approvals filter, and audit query', () => {
    const graphHash = serializeUiUrlHash({
      ...DEFAULT_UI_STATE,
      tab: 'graph',
      workspace: '/ws/a',
      graphId: 'graph_1',
      opId: 'op_9',
    });
    expect(parseUiUrlState(graphHash)).toMatchObject({
      tab: 'graph',
      workspace: '/ws/a',
      graphId: 'graph_1',
      opId: 'op_9',
    });

    const termHash = serializeUiUrlHash({
      ...DEFAULT_UI_STATE,
      tab: 'terminal',
      workspace: '/ws/a',
      execId: 'exec_42',
      stream: 'stderr',
    });
    expect(parseUiUrlState(termHash)).toMatchObject({
      tab: 'terminal',
      workspace: '/ws/a',
      execId: 'exec_42',
      stream: 'stderr',
    });

    const approvalsHash = serializeUiUrlHash({
      ...DEFAULT_UI_STATE,
      tab: 'approvals',
      ruleFilter: 'guard',
    });
    expect(parseUiUrlState(approvalsHash)).toMatchObject({
      tab: 'approvals',
      ruleFilter: 'guard',
    });

    const auditHash = serializeUiUrlHash({
      ...DEFAULT_UI_STATE,
      tab: 'audit',
      auditQuery: 'policy',
    });
    expect(parseUiUrlState(auditHash)).toMatchObject({
      tab: 'audit',
      auditQuery: 'policy',
    });
  });

  it('falls back gracefully for invalid tabs and builds clickable breadcrumbs', () => {
    const parsed = parseUiUrlState('#/unknown-tab/foo');
    expect(parsed.tab).toBe('environment');

    const crumbs = buildBreadcrumbs(
      {
        ...DEFAULT_UI_STATE,
        tab: 'chat',
        workspace: '/projects/acme-webapp',
        chatSessionId: 'chat_1',
      },
      { chatSessionTitle: 'Build triage' }
    );
    expect(crumbs.map((c) => c.label)).toEqual(['acme-webapp', 'Agent Chat', 'Build triage']);
  });

  it('round-trips process inspector sub-views, PID, and exec filter with breadcrumbs', () => {
    const hash = serializeUiUrlHash({
      ...DEFAULT_UI_STATE,
      tab: 'processes',
      workspace: '/projects/acme-webapp',
      processSubTab: 'proc',
      pid: 4210,
      execId: 'exec_01JDEV01',
    });
    expect(hash).toBe('#/processes/proc/4210?ws=%2Fprojects%2Facme-webapp&exec=exec_01JDEV01');

    const parsed = parseUiUrlState(hash);
    expect(parsed).toMatchObject({
      tab: 'processes',
      workspace: '/projects/acme-webapp',
      processSubTab: 'proc',
      pid: 4210,
      execId: 'exec_01JDEV01',
    });

    const crumbs = buildBreadcrumbs(parsed);
    expect(crumbs.map((c) => c.label)).toEqual([
      'acme-webapp',
      'Process Inspector',
      '/proc',
      'PID 4210',
    ]);
  });
});
