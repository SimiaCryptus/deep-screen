export type Tab = 'environment' | 'processes' | 'graph' | 'terminal' | 'approvals' | 'audit' | 'chat';
export type TerminalStreamTab = 'live' | 'stdout' | 'stderr' | 'pty' | 'trace';
export type ProcessInspectorSubTab = 'top' | 'ps' | 'lsof' | 'proc';
export type PolicyRuleFilter = 'all' | 'allow' | 'guard';

export interface UiUrlState {
  tab: Tab;
  workspace: string;
  graphId: string | null;
  opId: string | null;
  execId: string | null;
  stream: TerminalStreamTab;
  processSubTab: ProcessInspectorSubTab;
  pid: number | null;
  chatSessionId: string | null;
  ruleFilter: PolicyRuleFilter;
  auditQuery: string;
}

export interface BreadcrumbItem {
  id: string;
  label: string;
  title?: string;
  mono?: boolean;
  patch: Partial<UiUrlState>;
}

const VALID_TABS = new Set<Tab>(['environment', 'processes', 'graph', 'terminal', 'approvals', 'audit', 'chat']);
const VALID_STREAMS = new Set<TerminalStreamTab>(['live', 'stdout', 'stderr', 'pty', 'trace']);
const VALID_PROCESS_SUBTABS = new Set<ProcessInspectorSubTab>(['top', 'ps', 'lsof', 'proc']);
const VALID_RULE_FILTERS = new Set<PolicyRuleFilter>(['all', 'allow', 'guard']);

export const TAB_LABELS: Record<Tab, string> = {
  environment: 'Environment',
  processes: 'Process Inspector',
  graph: 'Execution Graph',
  terminal: 'Terminal & Logs',
  approvals: 'Approvals & Policy',
  audit: 'Audit Journal',
  chat: 'Agent Chat',
};

export const DEFAULT_UI_STATE: UiUrlState = {
  tab: 'environment',
  workspace: '',
  graphId: null,
  opId: null,
  execId: null,
  stream: 'live',
  processSubTab: 'top',
  pid: null,
  chatSessionId: null,
  ruleFilter: 'all',
  auditQuery: '',
};

function safeDecode(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

export function parseUiUrlState(hash: string, search = ''): UiUrlState {
  const result: UiUrlState = { ...DEFAULT_UI_STATE };

  const cleanHash = hash.replace(/^#/, '');
  const [rawPath, hashQuery = ''] = cleanHash.split('?');
  const hashParams = new URLSearchParams(hashQuery);
  const searchParams = new URLSearchParams(search.replace(/^\?/, ''));

  const getParam = (key: string): string | null => hashParams.get(key) ?? searchParams.get(key);

  const ws = getParam('ws');
  if (ws) result.workspace = ws;

  const segments = rawPath
    .split('/')
    .map((s) => s.trim())
    .filter(Boolean)
    .map(safeDecode);

  const candidateTab = segments[0] ?? getParam('tab') ?? '';
  if (VALID_TABS.has(candidateTab as Tab)) {
    result.tab = candidateTab as Tab;
  }

  if (result.tab === 'processes') {
    const sub = segments[1] ?? getParam('view');
    if (sub && VALID_PROCESS_SUBTABS.has(sub as ProcessInspectorSubTab)) {
      result.processSubTab = sub as ProcessInspectorSubTab;
    }
    const rawPid = segments[2] ?? getParam('pid');
    if (rawPid && /^\d+$/.test(rawPid)) {
      result.pid = Number(rawPid);
    }
  } else if (result.tab === 'graph') {
    const graphId = segments[1] ?? getParam('graph');
    const opId = segments[2] ?? getParam('op');
    if (graphId) result.graphId = graphId;
    if (opId) result.opId = opId;
  } else if (result.tab === 'terminal') {
    const execId = segments[1] ?? getParam('exec');
    const stream = segments[2] ?? getParam('stream');
    if (execId) result.execId = execId;
    if (stream && VALID_STREAMS.has(stream as TerminalStreamTab)) {
      result.stream = stream as TerminalStreamTab;
    }
  } else if (result.tab === 'chat') {
    const sessionId = segments[1] ?? getParam('session');
    if (sessionId) result.chatSessionId = sessionId;
  } else if (result.tab === 'approvals') {
    const rf = getParam('filter');
    if (rf && VALID_RULE_FILTERS.has(rf as PolicyRuleFilter)) {
      result.ruleFilter = rf as PolicyRuleFilter;
    }
  } else if (result.tab === 'audit') {
    const q = getParam('q');
    if (q) result.auditQuery = q;
  }

  // Also capture secondary context if present in query params for cross-tab deep links
  if (!result.graphId && getParam('graph')) result.graphId = getParam('graph');
  if (!result.execId && getParam('exec')) result.execId = getParam('exec');
  if (!result.chatSessionId && getParam('session')) result.chatSessionId = getParam('session');

  return result;
}

export function serializeUiUrlHash(state: UiUrlState): string {
  const segments: string[] = [state.tab];
  const params = new URLSearchParams();

  if (state.workspace) {
    params.set('ws', state.workspace);
  }

  if (state.tab === 'processes') {
    if (state.processSubTab && state.processSubTab !== 'top') {
      segments.push(encodeURIComponent(state.processSubTab));
    } else if (state.pid !== null) {
      segments.push('proc');
    }
    if (state.pid !== null) {
      segments.push(String(state.pid));
    }
    if (state.execId) {
      params.set('exec', state.execId);
    }
  } else if (state.tab === 'graph') {
    if (state.graphId) {
      segments.push(encodeURIComponent(state.graphId));
      if (state.opId) {
        segments.push(encodeURIComponent(state.opId));
      }
    }
  } else if (state.tab === 'terminal') {
    if (state.execId) {
      segments.push(encodeURIComponent(state.execId));
      if (state.stream && state.stream !== 'live') {
        segments.push(encodeURIComponent(state.stream));
      }
    }
  } else if (state.tab === 'chat') {
    if (state.chatSessionId) {
      segments.push(encodeURIComponent(state.chatSessionId));
    }
  } else if (state.tab === 'approvals') {
    if (state.ruleFilter && state.ruleFilter !== 'all') {
      params.set('filter', state.ruleFilter);
    }
  } else if (state.tab === 'audit') {
    const q = state.auditQuery.trim();
    if (q) {
      params.set('q', q);
    }
  }

  const query = params.toString();
  return `#/${segments.join('/')}${query ? `?${query}` : ''}`;
}

export function shortWorkspaceLabel(workspace: string): string {
  if (!workspace) return 'workspace';
  const trimmed = workspace.replace(/\/+$/, '');
  const parts = trimmed.split('/').filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : workspace;
}

export function buildBreadcrumbs(
  state: UiUrlState,
  labels?: { chatSessionTitle?: string | null }
): BreadcrumbItem[] {
  const crumbs: BreadcrumbItem[] = [];

  if (state.workspace) {
    crumbs.push({
      id: 'workspace',
      label: shortWorkspaceLabel(state.workspace),
      title: state.workspace,
      mono: true,
      patch: { tab: 'environment', graphId: null, opId: null },
    });
  }

  crumbs.push({
    id: `tab:${state.tab}`,
    label: TAB_LABELS[state.tab],
    patch:
      state.tab === 'processes'
        ? { tab: 'processes', processSubTab: 'top', pid: null }
        : state.tab === 'graph'
        ? { tab: 'graph', graphId: null, opId: null }
        : state.tab === 'terminal'
        ? { tab: 'terminal', execId: null, stream: 'live' }
        : state.tab === 'chat'
        ? { tab: 'chat', chatSessionId: null }
        : state.tab === 'approvals'
        ? { tab: 'approvals', ruleFilter: 'all' }
        : state.tab === 'audit'
        ? { tab: 'audit', auditQuery: '' }
        : { tab: 'environment' },
  });

  if (state.tab === 'processes') {
    const subLabel: Record<ProcessInspectorSubTab, string> = {
      top: 'Top',
      ps: 'PS',
      lsof: 'LSOF',
      proc: '/proc',
    };
    crumbs.push({
      id: `proc-sub:${state.processSubTab}`,
      label: subLabel[state.processSubTab],
      patch: { tab: 'processes', processSubTab: state.processSubTab, pid: null },
    });
    if (state.pid !== null) {
      crumbs.push({
        id: `pid:${state.pid}`,
        label: `PID ${state.pid}`,
        mono: true,
        patch: { tab: 'processes', processSubTab: 'proc', pid: state.pid },
      });
    }
  } else if (state.tab === 'graph' && state.graphId) {
    crumbs.push({
      id: `graph:${state.graphId}`,
      label: state.graphId,
      mono: true,
      patch: { tab: 'graph', graphId: state.graphId, opId: null },
    });
    if (state.opId) {
      crumbs.push({
        id: `op:${state.opId}`,
        label: state.opId,
        mono: true,
        patch: { tab: 'graph', graphId: state.graphId, opId: state.opId },
      });
    }
  } else if (state.tab === 'terminal' && state.execId) {
    crumbs.push({
      id: `exec:${state.execId}`,
      label: state.execId,
      mono: true,
      patch: { tab: 'terminal', execId: state.execId, stream: 'live' },
    });
    if (state.stream !== 'live') {
      crumbs.push({
        id: `stream:${state.stream}`,
        label: state.stream,
        mono: true,
        patch: { tab: 'terminal', execId: state.execId, stream: state.stream },
      });
    }
  } else if (state.tab === 'chat' && state.chatSessionId) {
    crumbs.push({
      id: `chat:${state.chatSessionId}`,
      label: labels?.chatSessionTitle?.trim() || state.chatSessionId,
      title: state.chatSessionId,
      mono: !labels?.chatSessionTitle?.trim(),
      patch: { tab: 'chat', chatSessionId: state.chatSessionId },
    });
  } else if (state.tab === 'approvals' && state.ruleFilter !== 'all') {
    crumbs.push({
      id: `filter:${state.ruleFilter}`,
      label: state.ruleFilter === 'allow' ? 'Allow rules' : 'Ask / Deny rules',
      patch: { tab: 'approvals', ruleFilter: state.ruleFilter },
    });
  } else if (state.tab === 'audit' && state.auditQuery.trim()) {
    crumbs.push({
      id: `audit:${state.auditQuery.trim()}`,
      label: `"${state.auditQuery.trim()}"`,
      patch: { tab: 'audit', auditQuery: state.auditQuery.trim() },
    });
  }

  return crumbs;
}
