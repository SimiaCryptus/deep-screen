import { demoApi, resetDemoState } from './demoEngine';

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  description: string;
  mount_url: string;
  is_default: boolean;
  nav?: { label?: string | null; order?: number };
  config?: Record<string, unknown>;
}

export interface HealthResponse {
  ok: boolean;
  service: string;
  version: string;
  uptime_ms: number;
  active_executions: number;
  embedded_ui: boolean;
  chat_available: boolean;
  default_workspace: string;
  authenticated?: boolean;
  is_human?: boolean;
  principal_id?: string | null;
  plugins?: PluginInfo[];
  default_ui?: string | null;
}

export interface AuthTokenRecord {
  id: string;
  token_prefix: string;
  principal_id: string;
  kind: 'human' | 'agent' | 'system';
  agent_platform?: string | null;
  session_id?: string | null;
  label?: string | null;
  source: string;
  scopes: string[];
  created_at_ms: number;
  revoked_at_ms?: number | null;
}

export interface PolicyRule {
  id: string;
  effect: 'allow' | 'ask' | 'deny';
  principals: string[];
  workspaces: string[];
  command_prefix: string[][];
  command_regex?: string | null;
  interactive?: boolean | null;
  require_wrapper?: string | null;
  require_wrapper_args?: string[];
  reason?: string | null;
}

export interface PolicyRequest {
  id: string;
  requested_by: string;
  workspace: string;
  command_prefix: string[][];
  command_regex?: string | null;
  interactive?: boolean | null;
  require_wrapper?: string | null;
  reason: string;
  status: string;
  decided_by?: string | null;
  decided_at_ms?: number | null;
  note?: string | null;
  applied_rule_id?: string | null;
  created_at_ms: number;
}

export interface ListeningPort {
  protocol: string;
  address: string;
  port: number;
  pid: number;
}

export interface WrapperRequest {
  id: string;
  args?: string[];
}

export interface WrapperDefinition {
  id: string;
  name: string;
  description: string;
  binary: string;
  args: string[];
  default_extra_args: string[];
  mode: 'wrap' | 'attach';
  output_mode: 'file' | 'stdio' | 'none';
  enabled: boolean;
  allow_extra_args: boolean;
  supports_interactive: boolean;
  env: Record<string, string>;
}

export interface WrapperStatusView extends WrapperDefinition {
  available: boolean;
  resolved_path?: string | null;
}

export interface PidAttribution {
  managed: boolean;
  role: string;
  exec_id?: string | null;
  op_id?: string | null;
  graph_id?: string | null;
  workspace?: string | null;
  created_by?: string | null;
  wrapper_id?: string | null;
  wrapper_ids?: string[];
}

export interface TrackedPidRecord {
  exec_id: string;
  op_id: string;
  pid: number;
  ppid?: number | null;
  role: string;
  comm: string;
  proc_start_time?: number | null;
  first_seen_ms: number;
  last_seen_ms: number;
  alive: boolean;
}

export interface ProcIoStats {
  rchar: number;
  wchar: number;
  syscr: number;
  syscw: number;
  read_bytes: number;
  write_bytes: number;
  cancelled_write_bytes: number;
}

export interface ProcLimitEntry {
  resource: string;
  soft: string;
  hard: string;
  units?: string | null;
}

export interface ProcStatSummary {
  state: string;
  ppid?: number | null;
  pgrp?: number | null;
  session?: number | null;
  tty_nr?: number | null;
  utime_ticks: number;
  stime_ticks: number;
  num_threads: number;
  starttime_ticks: number;
  vsize_bytes: number;
  rss_pages: number;
}

export interface ProcSnapshot {
  pid: number;
  captured_at_ms: number;
  alive: boolean;
  comm: string;
  command: string[];
  exe?: string | null;
  cwd?: string | null;
  stat?: ProcStatSummary | null;
  status: Record<string, string>;
  io?: ProcIoStats | null;
  limits: ProcLimitEntry[];
  cgroup: string[];
  oom_score?: number | null;
  oom_score_adj?: number | null;
  fd_count: number;
  thread_ids: number[];
  environ?: Record<string, string> | null;
  attribution: PidAttribution;
}

export interface PsEntry {
  pid: number;
  ppid?: number | null;
  uid?: string | null;
  state: string;
  cpu_percent: number;
  mem_percent: number;
  rss_bytes: number;
  vsz_bytes: number;
  read_bytes: number;
  written_bytes: number;
  threads: number;
  fd_count: number;
  start_time_secs: number;
  run_time_secs: number;
  name: string;
  command: string[];
  cwd?: string | null;
  exe?: string | null;
  listening_ports: ListeningPort[];
  attribution: PidAttribution;
}

export interface PsResponse {
  captured_at_ms: number;
  total: number;
  processes: PsEntry[];
}

export interface SystemSummary {
  cpu_count: number;
  cpu_usage_percent: number;
  load_avg: [number, number, number];
  total_memory_bytes: number;
  used_memory_bytes: number;
  available_memory_bytes: number;
  total_swap_bytes: number;
  used_swap_bytes: number;
  uptime_secs: number;
  process_count: number;
  supervised_process_count: number;
}

export interface TopResponse {
  captured_at_ms: number;
  sort_by: string;
  system: SystemSummary;
  processes: PsEntry[];
}

export interface SocketEndpointInfo {
  protocol: string;
  local_addr: string;
  remote_addr?: string | null;
  state: string;
  inode: number;
}

export interface LsofEntry {
  pid: number;
  comm: string;
  fd: string;
  kind: string;
  target: string;
  flags?: string | null;
  pos?: number | null;
  socket?: SocketEndpointInfo | null;
  attribution: PidAttribution;
}

export interface LsofResponse {
  captured_at_ms: number;
  total: number;
  entries: LsofEntry[];
}

export interface Operation {
  id: string;
  graph_id: string;
  workspace: string;
  created_by: string;
  intent: { summary: string; tags: string[] };
  spec: {
    command: string[];
    cwd: string;
    env_overrides: Record<string, string>;
    interactive: boolean;
    timeout_ms?: number | null;
    max_retries: number;
    wrapper?: WrapperRequest | null;
    wrappers?: WrapperRequest[];
  };
  join_mode: 'all' | 'any';
  state: string;
  revision: number;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface Execution {
  id: string;
  op_id: string;
  attempt: number;
  pid?: number | null;
  pgid?: number | null;
  state: string;
  exit_code?: number | null;
  exit_signal?: string | null;
  terminated_by?: string | null;
  stdout_bytes: number;
  stderr_bytes: number;
  pty_bytes: number;
  wrapper_id?: string | null;
  wrapper_ids?: string[];
  trace_bytes?: number;
  started_at_ms: number;
  ended_at_ms?: number | null;
}

export interface ActiveExecutionView {
  execution: Execution;
  operation: Operation;
  child_pids: number[];
  listening_ports: ListeningPort[];
  memory_bytes: number;
  cpu_percent: number;
  controlled_by?: string | null;
}

export interface ExternalProcessView {
  pid: number;
  name: string;
  command: string[];
  cwd?: string | null;
  listening_ports: ListeningPort[];
  attribution: string;
}

export interface DependencyEdge {
  id: string;
  from_op_id: string;
  to_op_id: string;
  condition: string | { on_exit_code: number };
  created_at_ms: number;
}

export interface ApprovalRequest {
  id: string;
  op_id: string;
  action: string;
  requested_by: string;
  matched_rule: string;
  reason: string;
  status: string;
  decided_by?: string | null;
  decided_at_ms?: number | null;
  note?: string | null;
  created_at_ms: number;
}

export interface ExecutionSummary {
  exec_id: string;
  op_id: string;
  graph_id: string;
  command: string[];
  intent_summary: string;
  created_by: string;
  state: string;
  exit_code?: number | null;
  started_at_ms: number;
  ended_at_ms?: number | null;
  stdout_bytes: number;
  stderr_bytes: number;
  wrapper_id?: string | null;
  wrapper_ids?: string[];
  trace_bytes?: number;
}

export interface EnvironmentSnapshot {
  workspace: string;
  captured_at_ms: number;
  latest_event_seq: number;
  active_executions: ActiveExecutionView[];
  pending_operations: Operation[];
  pending_edges: DependencyEdge[];
  pending_approvals: ApprovalRequest[];
  pending_policy_requests?: PolicyRequest[];
  recent_failures: ExecutionSummary[];
  recent_completed: ExecutionSummary[];
  external_observed: ExternalProcessView[];
}

export interface EventRecord {
  seq: number;
  ts_ms: number;
  workspace: string;
  graph_id?: string | null;
  op_id?: string | null;
  exec_id?: string | null;
  actor: string;
  kind: string;
  payload: Record<string, unknown>;
}

export interface GraphSnapshot {
  graph_id: string;
  operations: Operation[];
  edges: DependencyEdge[];
  executions: Execution[];
}

export interface PresetCommand {
  source: string;
  label: string;
  command: string[];
  description: string;
}

export interface ProviderStatus {
  provider: string;
  env_var: string;
  configured: boolean;
}

export interface ChatSession {
  id: string;
  workspace: string;
  title: string;
  provider: string;
  model: string;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface ChatMessageRecord {
  id: string;
  session_id: string;
  seq: number;
  role: string;
  content: Record<string, unknown>;
  tool_calls?: Record<string, unknown> | null;
  tool_call_id?: string | null;
  linked_op_id?: string | null;
  created_at_ms: number;
}

export type ConnectionMode = 'embedded' | 'local-paired' | 'demo';

let resolvedMode: ConnectionMode | null = null;
let apiBase = '';
let modePromise: Promise<ConnectionMode> | null = null;

async function probeHealth(base: string, timeoutMs: number): Promise<boolean> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const res = await fetch(`${base}/api/v1/health`, { signal: ctrl.signal });
    if (!res.ok) return false;
    const ct = res.headers.get('content-type') || '';
    if (!ct.includes('application/json')) return false;
    const data = (await res.json()) as Partial<HealthResponse>;
    return data.ok === true && typeof data.service === 'string';
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
  }
}

export async function ensureConnectionMode(forceReprobe = false): Promise<ConnectionMode> {
  if (!forceReprobe && resolvedMode) return resolvedMode;
  if (!forceReprobe && modePromise) return modePromise;

  modePromise = (async () => {
    // 1. Same-origin Rust-hosted embedded server (e.g. http://127.0.0.1:7890)
    if (await probeHealth('', 600)) {
      resolvedMode = 'embedded';
      apiBase = '';
      return resolvedMode;
    }
    // 2. Hosted portal auto-pairing with local dscr daemon
    if (await probeHealth('http://127.0.0.1:7890', 700)) {
      resolvedMode = 'local-paired';
      apiBase = 'http://127.0.0.1:7890';
      return resolvedMode;
    }
    // 3. Static hosted showcase -> Interactive Demo Mode with rich test data
    resolvedMode = 'demo';
    apiBase = '';
    return resolvedMode;
  })();

  const mode = await modePromise;
  modePromise = null;
  return mode;
}

export function getConnectionMode(): ConnectionMode {
  return resolvedMode ?? 'demo';
}

export function getApiBase(): string {
  return apiBase;
}

export function resetDemoData(): void {
  resetDemoState();
}

async function apiJson<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${apiBase}${path}`, {
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json', ...(init?.headers ?? {}) },
    ...init,
  });
  const text = await res.text();
  if (!res.ok) {
    let msg = text;
    try {
      const parsed = JSON.parse(text);
      if (parsed.error) msg = parsed.error;
    } catch {
      // ignore
    }
    throw new Error(msg || `HTTP ${res.status}`);
  }
  return text ? (JSON.parse(text) as T) : ({} as T);
}

export const api = {
  health: async (): Promise<HealthResponse> => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { ...demoApi.health(), authenticated: true, is_human: true };
    return apiJson<HealthResponse>('/api/v1/health');
  },
  login: async (body: { otp?: string; token?: string }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { ok: true, principal_id: 'human:demo' };
    return apiJson<{ ok: boolean; principal_id: string }>('/api/v1/auth/login', {
      method: 'POST',
      body: JSON.stringify(body),
    });
  },
  logout: async () => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { ok: true };
    return apiJson<{ ok: boolean }>('/api/v1/auth/logout', { method: 'POST' });
  },
  listTokens: async () => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { tokens: [] as AuthTokenRecord[] };
    return apiJson<{ tokens: AuthTokenRecord[] }>('/api/v1/tokens');
  },
  createToken: async (body: {
    agent_platform: string;
    label?: string;
    session_id?: string;
    preauthorizations?: {
      command_prefix: string[];
      workspaces?: string[];
      require_wrapper?: string | null;
      reason?: string;
    }[];
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') {
      const now = Date.now();
      const pid = `agent:${body.agent_platform}:demo_${now}`;
      return {
        token: `dscr_tok_demo_${now}`,
        record: {
          id: `tok_demo_${now}`,
          token_prefix: 'dscr_tok_demo…',
          principal_id: pid,
          kind: 'agent' as const,
          agent_platform: body.agent_platform,
          label: body.label ?? null,
          source: 'ui',
          scopes: ['inspect', 'execute', 'signal_own'],
          created_at_ms: now,
        },
        rules_created: [] as PolicyRule[],
      };
    }
    return apiJson<{
      token: string;
      record: AuthTokenRecord;
      rules_created: PolicyRule[];
    }>('/api/v1/tokens', {
      method: 'POST',
      body: JSON.stringify(body),
    });
  },
  revokeToken: async (id: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { ok: true, revoked: id };
    return apiJson<{ ok: boolean; revoked: string }>(`/api/v1/tokens/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  },
  listPolicyRules: async () => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.listPolicyRules();
    return apiJson<{ rules: PolicyRule[] }>('/api/v1/policy/rules');
  },
  addPolicyRule: async (body: {
    id?: string;
    effect: 'allow' | 'ask' | 'deny';
    principals?: string[];
    workspaces?: string[];
    command_prefix?: string[][];
    command_regex?: string | null;
    interactive?: boolean | null;
    require_wrapper?: string | null;
    require_wrapper_args?: string[];
    reason?: string | null;
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.addPolicyRule(body);
    return apiJson<{ rule: PolicyRule }>('/api/v1/policy/rules', {
      method: 'POST',
      body: JSON.stringify(body),
    });
  },
  updatePolicyRule: async (
    id: string,
    body: {
      effect: 'allow' | 'ask' | 'deny';
      principals?: string[];
      workspaces?: string[];
      command_prefix?: string[][];
      command_regex?: string | null;
      interactive?: boolean | null;
      require_wrapper?: string | null;
      require_wrapper_args?: string[];
      reason?: string | null;
    }
  ) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.updatePolicyRule(id, body);
    return apiJson<{ rule: PolicyRule }>(`/api/v1/policy/rules/${encodeURIComponent(id)}`, {
      method: 'PUT',
      body: JSON.stringify(body),
    });
  },
  deletePolicyRule: async (id: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.deletePolicyRule(id);
    return apiJson<{ ok: boolean; deleted: string }>(
      `/api/v1/policy/rules/${encodeURIComponent(id)}`,
      { method: 'DELETE' }
    );
  },
  listPolicyRequests: async (pendingOnly = false) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.listPolicyRequests(pendingOnly);
    return apiJson<{ requests: PolicyRequest[] }>(
      `/api/v1/policy/requests?pending_only=${pendingOnly}`
    );
  },
  requestPreauthorization: async (body: {
    workspace?: string;
    command_prefix?: string[][];
    command_regex?: string | null;
    interactive?: boolean | null;
    reason: string;
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.requestPreauthorization(body);
    return apiJson<PolicyRequest>('/api/v1/policy/requests', {
      method: 'POST',
      body: JSON.stringify(body),
    });
  },
  decidePolicyRequest: async (
    id: string,
    approve: boolean,
    note?: string,
    requireWrapper?: string | null
  ) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.decidePolicyRequest(id, approve, note);
    return apiJson<PolicyRequest>(`/api/v1/policy/requests/${encodeURIComponent(id)}/decide`, {
      method: 'POST',
      body: JSON.stringify({ approve, note, require_wrapper: requireWrapper || undefined }),
    });
  },
  workspaces: async () => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.workspaces();
    return apiJson<{ workspaces: string[] }>('/api/v1/workspaces');
  },
  presets: async (workspace: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.presets(workspace);
    return apiJson<{ workspace: string; presets: PresetCommand[] }>(
      `/api/v1/presets?workspace=${encodeURIComponent(workspace)}`
    );
  },
  inspectEnvironment: async (workspace: string, includeExternal = true) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.inspectEnvironment(workspace, includeExternal);
    return apiJson<EnvironmentSnapshot>(
      `/api/v1/environment?workspace=${encodeURIComponent(workspace)}&include_external=${includeExternal}`
    );
  },
  listOperations: async (workspace: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.listOperations(workspace);
    return apiJson<{ operations: Operation[] }>(
      `/api/v1/operations?workspace=${encodeURIComponent(workspace)}&limit=100`
    );
  },
  submitOperation: async (body: {
    command: string[];
    cwd?: string;
    workspace?: string;
    interactive?: boolean;
    wrapper?: WrapperRequest;
    wrappers?: WrapperRequest[];
    intent?: { summary: string; tags?: string[] };
    on_success?: { command: string[]; intent?: { summary: string } };
    on_failure?: { command: string[]; intent?: { summary: string } };
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.submitOperation(body);
    return apiJson<{ operation: Operation }>('/api/v1/operations', {
      method: 'POST',
      body: JSON.stringify(body),
    });
  },
  attachContinuation: async (
    fromOpId: string,
    body: { condition: string; operation: { command: string[]; intent?: { summary: string } } }
  ) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.attachContinuation(fromOpId, body);
    return apiJson<{ operation: Operation }>(
      `/api/v1/operations/${encodeURIComponent(fromOpId)}/continuations`,
      { method: 'POST', body: JSON.stringify(body) }
    );
  },
  cancelOperation: async (opId: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.cancelOperation(opId);
    return apiJson<Operation>(`/api/v1/operations/${encodeURIComponent(opId)}`, {
      method: 'DELETE',
    });
  },
  retryOperation: async (opId: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.retryOperation(opId);
    return apiJson<Execution>(`/api/v1/operations/${encodeURIComponent(opId)}/retry`, {
      method: 'POST',
    });
  },
  getGraph: async (graphId: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.getGraph(graphId);
    return apiJson<GraphSnapshot>(`/api/v1/graphs/${encodeURIComponent(graphId)}`);
  },
  signalExecution: async (execId: string, signal = 'SIGTERM') => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.signalExecution(execId, signal);
    return apiJson<{ ok: boolean }>(`/api/v1/executions/${encodeURIComponent(execId)}/signal`, {
      method: 'POST',
      body: JSON.stringify({ signal }),
    });
  },
  controlExecution: async (execId: string, action: 'take' | 'release') => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.controlExecution(execId, action);
    return apiJson<{ ok: boolean }>(`/api/v1/executions/${encodeURIComponent(execId)}/control`, {
      method: 'POST',
      body: JSON.stringify({ action }),
    });
  },
  getLogs: async (execId: string, stream: 'stdout' | 'stderr' | 'pty' | 'trace' = 'stdout') => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.getLogs(execId, stream);
    return apiJson<{ exec_id: string; stream: string; text: string; total_bytes: number }>(
      `/api/v1/executions/${encodeURIComponent(execId)}/logs?stream=${stream}&tail_bytes=131072`
    );
  },
  getTrace: async (execId: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') {
      const r = await demoApi.getLogs(execId, 'trace');
      return {
        exec_id: execId,
        op_id: '',
        wrapper_id: null as string | null,
        has_trace: r.total_bytes > 0,
        offset: 0,
        next_offset: r.total_bytes,
        total_bytes: r.total_bytes,
        text: r.text,
      };
    }
    return apiJson<{
      exec_id: string;
      op_id: string;
      wrapper_id?: string | null;
      has_trace: boolean;
      offset: number;
      next_offset: number;
      total_bytes: number;
      text: string;
    }>(`/api/v1/executions/${encodeURIComponent(execId)}/trace?tail_bytes=131072`);
  },
  listTraces: async (workspace?: string, wrapperId?: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { traces: [] as ExecutionSummary[] };
    const qs = new URLSearchParams();
    if (workspace) qs.set('workspace', workspace);
    if (wrapperId) qs.set('wrapper_id', wrapperId);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return apiJson<{ traces: ExecutionSummary[] }>(`/api/v1/traces${suffix}`);
  },
  listWrappers: async () => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.listWrappers();
    return apiJson<{ wrappers: WrapperStatusView[] }>('/api/v1/wrappers');
  },
  upsertWrapper: async (def: WrapperDefinition) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { wrapper: { ...def, available: true, resolved_path: `/usr/bin/${def.binary}` } };
    return apiJson<{ wrapper: WrapperStatusView }>('/api/v1/wrappers', {
      method: 'POST',
      body: JSON.stringify(def),
    });
  },
  deleteWrapper: async (id: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { ok: true, deleted: id };
    return apiJson<{ ok: boolean; deleted: string }>(`/api/v1/wrappers/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  },
  resetWrappers: async () => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.listWrappers();
    return apiJson<{ wrappers: WrapperStatusView[] }>('/api/v1/wrappers/reset', {
      method: 'POST',
    });
  },
  getProc: async (pid: number, includeEnv = false) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.getProc(pid, includeEnv);
    return apiJson<ProcSnapshot>(
      `/api/v1/proc/${pid}?include_env=${includeEnv ? 'true' : 'false'}`
    );
  },
  getExecutionPids: async (execId: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.getExecutionPids(execId);
    return apiJson<{ exec_id: string; pids: TrackedPidRecord[] }>(
      `/api/v1/executions/${encodeURIComponent(execId)}/pids`
    );
  },
  getExecutionProc: async (execId: string, includeEnv = false) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.getExecutionProc(execId, includeEnv);
    return apiJson<{ exec_id: string; processes: ProcSnapshot[] }>(
      `/api/v1/executions/${encodeURIComponent(execId)}/proc?include_env=${includeEnv ? 'true' : 'false'}`
    );
  },
  getExecutionLsof: async (
    execId: string,
    params?: { kind?: string; path_contains?: string; listening_only?: boolean; limit?: number }
  ) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.lsof({ ...params, exec_id: execId });
    const qs = new URLSearchParams();
    if (params?.kind) qs.set('kind', params.kind);
    if (params?.path_contains) qs.set('path_contains', params.path_contains);
    if (params?.listening_only) qs.set('listening_only', 'true');
    if (params?.limit) qs.set('limit', String(params.limit));
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return apiJson<LsofResponse>(`/api/v1/executions/${encodeURIComponent(execId)}/lsof${suffix}`);
  },
  ps: async (params?: {
    workspace?: string;
    exec_id?: string;
    op_id?: string;
    graph_id?: string;
    pid?: number;
    state?: string;
    search?: string;
    supervised_only?: boolean;
    sort?: string;
    order?: 'asc' | 'desc';
    limit?: number;
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.ps(params);
    const qs = new URLSearchParams();
    if (params) {
      for (const [k, v] of Object.entries(params)) {
        if (v !== undefined && v !== null && v !== '') qs.set(k, String(v));
      }
    }
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return apiJson<PsResponse>(`/api/v1/ps${suffix}`);
  },
  top: async (params?: {
    sort_by?: string;
    limit?: number;
    workspace?: string;
    exec_id?: string;
    supervised_only?: boolean;
    sample_ms?: number;
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.top(params);
    const qs = new URLSearchParams();
    if (params) {
      for (const [k, v] of Object.entries(params)) {
        if (v !== undefined && v !== null && v !== '') qs.set(k, String(v));
      }
    }
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return apiJson<TopResponse>(`/api/v1/top${suffix}`);
  },
  lsof: async (params?: {
    pid?: number;
    exec_id?: string;
    op_id?: string;
    workspace?: string;
    kind?: string;
    path_contains?: string;
    listening_only?: boolean;
    supervised_only?: boolean;
    limit?: number;
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.lsof(params);
    const qs = new URLSearchParams();
    if (params) {
      for (const [k, v] of Object.entries(params)) {
        if (v !== undefined && v !== null && v !== '') qs.set(k, String(v));
      }
    }
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return apiJson<LsofResponse>(`/api/v1/lsof${suffix}`);
  },
  listApprovals: async (pendingOnly = false) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.listApprovals(pendingOnly);
    return apiJson<{ approvals: { approval: ApprovalRequest; operation?: Operation }[] }>(
      `/api/v1/approvals?pending_only=${pendingOnly}`
    );
  },
  decideApproval: async (
    id: string,
    approve: boolean,
    note?: string,
    saveRule = false,
    requireWrapper?: string | null
  ) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.decideApproval(id, approve, note, saveRule);
    return apiJson<ApprovalRequest>(`/api/v1/approvals/${encodeURIComponent(id)}/decide`, {
      method: 'POST',
      body: JSON.stringify({
        approve,
        note,
        save_rule: saveRule,
        require_wrapper: requireWrapper || undefined,
      }),
    });
  },
  evaluatePolicy: async (body: {
    principal_id: string;
    workspace: string;
    command: string[];
    interactive: boolean;
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.evaluatePolicy(body);
    return apiJson<{ effect: string; matched_rule: string; reason: string }>(
      '/api/v1/policy/evaluate',
      { method: 'POST', body: JSON.stringify(body) }
    );
  },
  pollEvents: async (afterEvent: number, workspace?: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.pollEvents(afterEvent, workspace);
    return apiJson<{ events: EventRecord[]; next_cursor: number; timed_out: boolean }>(
      '/api/v1/events/poll',
      {
        method: 'POST',
        body: JSON.stringify({ after_event: afterEvent, workspace, timeout_ms: 0, limit: 200 }),
      }
    );
  },
  chatProviders: async () => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.chatProviders();
    return apiJson<{ available: boolean; providers: ProviderStatus[] }>('/api/v1/chat/providers');
  },
  chatModels: async (provider: string, refresh = false) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.chatModels(provider);
    return apiJson<{ provider: string; models: string[]; error?: string }>(
      `/api/v1/chat/models?provider=${encodeURIComponent(provider)}&refresh=${refresh}`
    );
  },
  listChatSessions: async (workspace: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.listChatSessions(workspace);
    return apiJson<{ sessions: ChatSession[] }>(
      `/api/v1/chat/sessions?workspace=${encodeURIComponent(workspace)}`
    );
  },
  createChatSession: async (body: {
    workspace: string;
    title?: string;
    provider: string;
    model: string;
  }) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.createChatSession(body);
    return apiJson<ChatSession>('/api/v1/chat/sessions', {
      method: 'POST',
      body: JSON.stringify(body),
    });
  },
  getChatSession: async (id: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.getChatSession(id);
    return apiJson<{ session: ChatSession; messages: ChatMessageRecord[] }>(
      `/api/v1/chat/sessions/${encodeURIComponent(id)}`
    );
  },
  deleteChatSession: async (id: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return demoApi.deleteChatSession(id);
    return apiJson<{ ok: boolean }>(`/api/v1/chat/sessions/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  },
  cancelChatTurn: async (id: string) => {
    const mode = await ensureConnectionMode();
    if (mode === 'demo') return { ok: true };
    return apiJson<{ ok: boolean }>(`/api/v1/chat/sessions/${encodeURIComponent(id)}/cancel`, {
      method: 'POST',
    });
  },
  sendDemoChatTurn: demoApi.sendDemoChatTurn,
};
