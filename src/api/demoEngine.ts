import type {
  ApprovalRequest,
  ChatMessageRecord,
  ChatSession,
  DependencyEdge,
  EnvironmentSnapshot,
  EventRecord,
  Execution,
  GraphSnapshot,
  HealthResponse,
  LsofEntry,
  LsofResponse,
  Operation,
  PidAttribution,
  PolicyRequest,
  PolicyRule,
  PresetCommand,
  ProcSnapshot,
  ProviderStatus,
  PsEntry,
  PsResponse,
  TopResponse,
  TrackedPidRecord,
  WrapperRequest,
  WrapperStatusView,
} from './client';

interface DemoState {
  seq: number;
  operations: Operation[];
  edges: DependencyEdge[];
  executions: Execution[];
  approvals: ApprovalRequest[];
  policyRules: PolicyRule[];
  policyRequests: PolicyRequest[];
  events: EventRecord[];
  logs: Record<string, { stdout: string; stderr: string; pty: string; trace?: string }>;
  controlledBy: Record<string, string | null>;
  chatSessions: ChatSession[];
  chatMessages: Record<string, ChatMessageRecord[]>;
}

const WS_MAIN = '/projects/acme-webapp';
const WS_ML = '/projects/ml-pipeline';

function createInitialState(): DemoState {
  const now = Date.now();
  const min = 60_000;

  const operations: Operation[] = [
    {
      id: 'op_01JDEV01',
      graph_id: 'graph_01JDEV',
      workspace: WS_MAIN,
      created_by: 'agent:claude-code:sess_84a1',
      intent: { summary: 'Start local Vite dev server for checkout UI work', tags: ['dev-server'] },
      spec: {
        command: ['npm', 'run', 'dev', '--', '--port', '3000'],
        cwd: WS_MAIN,
        env_overrides: { NODE_ENV: 'development', STRIPE_SECRET_KEY: '[REDACTED:sha256:9f4b2c1a]' },
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'running',
      revision: 2,
      created_at_ms: now - 42 * min,
      updated_at_ms: now - 42 * min,
    },
    {
      id: 'op_01JPTY01',
      graph_id: 'graph_01JWATCH',
      workspace: WS_MAIN,
      created_by: 'agent:antigravity:sess_c19e',
      intent: { summary: 'Interactive Cargo watch loop for Rust API crate', tags: ['pty', 'tests'] },
      spec: {
        command: ['cargo', 'watch', '-x', 'test'],
        cwd: `${WS_MAIN}/backend`,
        env_overrides: { RUST_LOG: 'info' },
        interactive: true,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'running',
      revision: 1,
      created_at_ms: now - 18 * min,
      updated_at_ms: now - 18 * min,
    },
    {
      id: 'op_01JREL01',
      graph_id: 'graph_01JRELEASE',
      workspace: WS_MAIN,
      created_by: 'agent:antigravity:sess_c19e',
      intent: { summary: 'Production bundle build before release verification', tags: ['build'] },
      spec: {
        command: ['npm', 'run', 'build'],
        cwd: WS_MAIN,
        env_overrides: {},
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'succeeded',
      revision: 3,
      created_at_ms: now - 14 * min,
      updated_at_ms: now - 13 * min,
    },
    {
      id: 'op_01JREL02',
      graph_id: 'graph_01JRELEASE',
      workspace: WS_MAIN,
      created_by: 'agent:antigravity:sess_c19e',
      intent: { summary: 'Run unit test suite on successful build', tags: ['test'] },
      spec: {
        command: ['npm', 'test'],
        cwd: WS_MAIN,
        env_overrides: {},
        interactive: false,
        max_retries: 1,
      },
      join_mode: 'all',
      state: 'succeeded',
      revision: 3,
      created_at_ms: now - 14 * min,
      updated_at_ms: now - 11 * min,
    },
    {
      id: 'op_01JREL03',
      graph_id: 'graph_01JRELEASE',
      workspace: WS_MAIN,
      created_by: 'agent:cursor:sess_3b77',
      intent: { summary: 'Run Playwright checkout E2E regression suite', tags: ['e2e'] },
      spec: {
        command: ['npx', 'playwright', 'test', 'e2e/checkout.spec.ts'],
        cwd: WS_MAIN,
        env_overrides: {},
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'failed',
      revision: 3,
      created_at_ms: now - 11 * min,
      updated_at_ms: now - 9 * min,
    },
    {
      id: 'op_01JREL04',
      graph_id: 'graph_01JRELEASE',
      workspace: WS_MAIN,
      created_by: 'agent:cursor:sess_3b77',
      intent: { summary: 'Collect browser trace & port diagnostics on E2E failure', tags: ['diagnostics'] },
      spec: {
        command: ['npm', 'run', 'diagnostics'],
        cwd: WS_MAIN,
        env_overrides: {},
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'succeeded',
      revision: 2,
      created_at_ms: now - 11 * min,
      updated_at_ms: now - 8 * min,
    },
    {
      id: 'op_01JAPR01',
      graph_id: 'graph_01JMAINT',
      workspace: WS_MAIN,
      created_by: 'agent:cursor:sess_3b77',
      intent: { summary: 'Clear stale Vite cache and reinstall lockfile dependencies', tags: ['maintenance'] },
      spec: {
        command: ['bash', '-c', 'rm -rf node_modules/.vite && npm ci'],
        cwd: WS_MAIN,
        env_overrides: {},
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'awaiting_approval',
      revision: 2,
      created_at_ms: now - 4 * min,
      updated_at_ms: now - 4 * min,
    },
    {
      id: 'op_01JAPR02',
      graph_id: 'graph_01JRELEASE',
      workspace: WS_MAIN,
      created_by: 'agent:antigravity:sess_c19e',
      intent: { summary: 'Deploy verified build artifact to staging environment', tags: ['deploy'] },
      spec: {
        command: ['./scripts/deploy-staging.sh', '--dry-run'],
        cwd: WS_MAIN,
        env_overrides: { AWS_ACCESS_KEY_ID: '[REDACTED:sha256:4a1e88d0]' },
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'awaiting_approval',
      revision: 2,
      created_at_ms: now - 2 * min,
      updated_at_ms: now - 2 * min,
    },
    {
      id: 'op_01JML01',
      graph_id: 'graph_01JML',
      workspace: WS_ML,
      created_by: 'agent:claude-code:sess_91d2',
      intent: { summary: 'Serve local embedding inference server on port 8090', tags: ['ml', 'server'] },
      spec: {
        command: ['python3', '-m', 'uvicorn', 'app.server:app', '--port', '8090'],
        cwd: WS_ML,
        env_overrides: { CUDA_VISIBLE_DEVICES: '0' },
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: 'running',
      revision: 1,
      created_at_ms: now - 25 * min,
      updated_at_ms: now - 25 * min,
    },
  ];

  const edges: DependencyEdge[] = [
    {
      id: 'edge_01',
      from_op_id: 'op_01JREL01',
      to_op_id: 'op_01JREL02',
      condition: 'on_success',
      created_at_ms: now - 14 * min,
    },
    {
      id: 'edge_02',
      from_op_id: 'op_01JREL02',
      to_op_id: 'op_01JREL03',
      condition: 'on_success',
      created_at_ms: now - 11 * min,
    },
    {
      id: 'edge_03',
      from_op_id: 'op_01JREL03',
      to_op_id: 'op_01JREL04',
      condition: 'on_failure',
      created_at_ms: now - 11 * min,
    },
    {
      id: 'edge_04',
      from_op_id: 'op_01JREL04',
      to_op_id: 'op_01JAPR02',
      condition: 'on_settled',
      created_at_ms: now - 2 * min,
    },
  ];

  const executions: Execution[] = [
    {
      id: 'exec_01JDEV01',
      op_id: 'op_01JDEV01',
      attempt: 1,
      pid: 48210,
      pgid: 48210,
      state: 'running',
      stdout_bytes: 1420,
      stderr_bytes: 0,
      pty_bytes: 0,
      started_at_ms: now - 42 * min,
    },
    {
      id: 'exec_01JPTY01',
      op_id: 'op_01JPTY01',
      attempt: 1,
      pid: 49104,
      pgid: 49104,
      state: 'running',
      stdout_bytes: 0,
      stderr_bytes: 0,
      pty_bytes: 2840,
      started_at_ms: now - 18 * min,
    },
    {
      id: 'exec_01JREL01',
      op_id: 'op_01JREL01',
      attempt: 1,
      pid: 49500,
      pgid: 49500,
      state: 'succeeded',
      exit_code: 0,
      stdout_bytes: 890,
      stderr_bytes: 0,
      pty_bytes: 0,
      started_at_ms: now - 14 * min,
      ended_at_ms: now - 13 * min,
    },
    {
      id: 'exec_01JREL02',
      op_id: 'op_01JREL02',
      attempt: 1,
      pid: 49612,
      pgid: 49612,
      state: 'succeeded',
      exit_code: 0,
      stdout_bytes: 1210,
      stderr_bytes: 0,
      pty_bytes: 0,
      started_at_ms: now - 13 * min,
      ended_at_ms: now - 11 * min,
    },
    {
      id: 'exec_01JREL03',
      op_id: 'op_01JREL03',
      attempt: 1,
      pid: 49801,
      pgid: 49801,
      state: 'failed',
      exit_code: 1,
      stdout_bytes: 640,
      stderr_bytes: 980,
      pty_bytes: 0,
      started_at_ms: now - 11 * min,
      ended_at_ms: now - 9 * min,
    },
    {
      id: 'exec_01JREL04',
      op_id: 'op_01JREL04',
      attempt: 1,
      pid: 49940,
      pgid: 49940,
      state: 'succeeded',
      exit_code: 0,
      stdout_bytes: 720,
      stderr_bytes: 0,
      pty_bytes: 0,
      started_at_ms: now - 9 * min,
      ended_at_ms: now - 8 * min,
    },
    {
      id: 'exec_01JML01',
      op_id: 'op_01JML01',
      attempt: 1,
      pid: 51200,
      pgid: 51200,
      state: 'running',
      stdout_bytes: 980,
      stderr_bytes: 0,
      pty_bytes: 0,
      started_at_ms: now - 25 * min,
    },
  ];

  const approvals: ApprovalRequest[] = [
    {
      id: 'apr_01JSHELL',
      op_id: 'op_01JAPR01',
      action: 'execute',
      requested_by: 'agent:cursor:sess_3b77',
      matched_rule: 'ask-shell-invocations',
      reason: 'Arbitrary shell invocation requires human review',
      status: 'pending',
      created_at_ms: now - 4 * min,
    },
    {
      id: 'apr_01JDEPLOY',
      op_id: 'op_01JAPR02',
      action: 'execute',
      requested_by: 'agent:antigravity:sess_c19e',
      matched_rule: 'default',
      reason: 'Requires human approval under default agent policy',
      status: 'pending',
      created_at_ms: now - 2 * min,
    },
  ];

  const events: EventRecord[] = [
    {
      seq: 1,
      ts_ms: now - 42 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JDEV',
      op_id: 'op_01JDEV01',
      exec_id: 'exec_01JDEV01',
      actor: 'agent:claude-code:sess_84a1',
      kind: 'execution.started',
      payload: { command: ['npm', 'run', 'dev', '--', '--port', '3000'], pid: 48210, port: 3000 },
    },
    {
      seq: 2,
      ts_ms: now - 18 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JWATCH',
      op_id: 'op_01JPTY01',
      exec_id: 'exec_01JPTY01',
      actor: 'agent:antigravity:sess_c19e',
      kind: 'execution.started',
      payload: { command: ['cargo', 'watch', '-x', 'test'], interactive: true, pid: 49104 },
    },
    {
      seq: 3,
      ts_ms: now - 13 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JRELEASE',
      op_id: 'op_01JREL01',
      exec_id: 'exec_01JREL01',
      actor: 'system:dscr',
      kind: 'execution.succeeded',
      payload: { exit_code: 0, duration_ms: 48200 },
    },
    {
      seq: 4,
      ts_ms: now - 11 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JRELEASE',
      op_id: 'op_01JREL02',
      exec_id: 'exec_01JREL02',
      actor: 'system:dscr',
      kind: 'execution.succeeded',
      payload: { exit_code: 0, passed: 148 },
    },
    {
      seq: 5,
      ts_ms: now - 9 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JRELEASE',
      op_id: 'op_01JREL03',
      exec_id: 'exec_01JREL03',
      actor: 'system:dscr',
      kind: 'execution.failed',
      payload: { exit_code: 1, failed_spec: 'e2e/checkout.spec.ts:44' },
    },
    {
      seq: 6,
      ts_ms: now - 8 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JRELEASE',
      op_id: 'op_01JREL04',
      exec_id: 'exec_01JREL04',
      actor: 'system:dscr',
      kind: 'execution.succeeded',
      payload: { exit_code: 0, artifact: 'traces/checkout-failure.zip' },
    },
    {
      seq: 7,
      ts_ms: now - 4 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JMAINT',
      op_id: 'op_01JAPR01',
      actor: 'agent:cursor:sess_3b77',
      kind: 'operation.awaiting_approval',
      payload: { approval_id: 'apr_01JSHELL', matched_rule: 'ask-shell-invocations' },
    },
    {
      seq: 8,
      ts_ms: now - 2 * min,
      workspace: WS_MAIN,
      graph_id: 'graph_01JRELEASE',
      op_id: 'op_01JAPR02',
      actor: 'agent:antigravity:sess_c19e',
      kind: 'operation.awaiting_approval',
      payload: { approval_id: 'apr_01JDEPLOY', matched_rule: 'default' },
    },
  ];

  const logs: Record<string, { stdout: string; stderr: string; pty: string }> = {
    exec_01JDEV01: {
      stdout:
        '\x1b[36m  VITE v6.4.6\x1b[0m  ready in \x1b[1m312 ms\x1b[0m\r\n\r\n' +
        '  \x1b[32m➜\x1b[0m  \x1b[1mLocal:\x1b[0m   http://127.0.0.1:3000/\r\n' +
        '  \x1b[32m➜\x1b[0m  \x1b[1mNetwork:\x1b[0m use --host to expose\r\n' +
        '\x1b[90m17:04:12 [vite] hmr update /src/checkout/CartSummary.tsx\x1b[0m\r\n' +
        '\x1b[90m17:19:45 [vite] page reload /src/checkout/PaymentForm.tsx\x1b[0m\r\n',
      stderr: '',
      pty: '',
    },
    exec_01JPTY01: {
      stdout: '',
      stderr: '',
      pty:
        '\x1b[33m[Running \'cargo test\']\x1b[0m\r\n' +
        '   Compiling acme-api v0.4.2 (/projects/acme-webapp/backend)\r\n' +
        '    \x1b[32mFinished\x1b[0m `test` profile [unoptimized + debuginfo] in 1.84s\r\n' +
        'running 14 tests\r\n' +
        'test cart::pricing_discount_rounds_half_even ... \x1b[32mok\x1b[0m\r\n' +
        'test checkout::idempotency_key_deduplicates ... \x1b[32mok\x1b[0m\r\n' +
        'test auth::token_rotation_preserves_session ... \x1b[32mok\x1b[0m\r\n' +
        '\x1b[32mtest result: ok. 14 passed; 0 failed; 0 ignored\x1b[0m\r\n' +
        '\x1b[90m[Watching for file changes... Click "Take Control" to type into this interactive PTY demo]\x1b[0m\r\n$ ',
    },
    exec_01JREL01: {
      stdout: '✓ 1420 modules transformed.\ndist/assets/index-8a2f1c.js  214.6 kB │ gzip: 68.2 kB\n✓ built in 4.82s\n',
      stderr: '',
      pty: '',
    },
    exec_01JREL02: {
      stdout: 'Test Files  19 passed (19)\n     Tests  148 passed (148)\n  Duration  3.41s\n',
      stderr: '',
      pty: '',
    },
    exec_01JREL03: {
      stdout: 'Running 6 tests using 2 workers\n  ✓ checkout loads cart (412ms)\n  ✘ checkout applies promo code (5012ms)\n',
      stderr:
        'Error: expect(locator).toContainText("-$15.00")\n' +
        '  at e2e/checkout.spec.ts:44:28\n' +
        '  Received: "$0.00" (API returned 503 while promo cache warmed up)\n',
      pty: '',
    },
    exec_01JREL04: {
      stdout:
        'Deep Screen Diagnostics Collector\n' +
        '• Port 3000 bound by supervised PID 48210 (agent:claude-code:sess_84a1)\n' +
        '• Port 5432 bound by unmanaged OS process postgres (PID 1184)\n' +
        '• Saved Playwright trace to traces/checkout-failure.zip\n',
      stderr: '',
      pty: '',
    },
    exec_01JML01: {
      stdout:
        'INFO:     Started server process [51200]\n' +
        'INFO:     Loaded bge-small-en-v1.5 (384-dim) in 0.92s\n' +
        'INFO:     Uvicorn running on http://127.0.0.1:8090\n',
      stderr: '',
      pty: '',
    },
  };

  const chatSessions: ChatSession[] = [
    {
      id: 'chat_01JDEMO',
      workspace: WS_MAIN,
      title: 'Why did checkout E2E fail?',
      provider: 'demo',
      model: 'demo-mcp-assistant',
      created_at_ms: now - 6 * min,
      updated_at_ms: now - 5 * min,
    },
  ];

  const chatMessages: Record<string, ChatMessageRecord[]> = {
    chat_01JDEMO: [
      {
        id: 'msg_01',
        session_id: 'chat_01JDEMO',
        seq: 1,
        role: 'user',
        content: { text: 'What is currently running in this workspace and why did the E2E suite fail?' },
        created_at_ms: now - 6 * min,
      },
      {
        id: 'msg_02',
        session_id: 'chat_01JDEMO',
        seq: 2,
        role: 'tool',
        content: {
          active_executions: 2,
          ports: [3000],
          recent_failures: [{ exec_id: 'exec_01JREL03', command: ['npx', 'playwright', 'test', 'e2e/checkout.spec.ts'], exit_code: 1 }],
        },
        tool_calls: { name: 'inspect_environment', arguments: { workspace: WS_MAIN } },
        tool_call_id: 'call_01',
        created_at_ms: now - 6 * min + 400,
      },
      {
        id: 'msg_03',
        session_id: 'chat_01JDEMO',
        seq: 3,
        role: 'assistant',
        content: {
          text:
            'Two supervised processes are active in `/projects/acme-webapp`:\n' +
            '1. `npm run dev -- --port 3000` (PID 48210, started by `agent:claude-code:sess_84a1`, listening on `:3000`).\n' +
            '2. `cargo watch -x test` (PID 49104, interactive PTY started by `agent:antigravity:sess_c19e`).\n\n' +
            'The Playwright E2E step (`op_01JREL03`) failed at `e2e/checkout.spec.ts:44` with a `503` while the promo cache was warming up, which automatically triggered the `on_failure` diagnostics continuation (`op_01JREL04`). You can retry `op_01JREL03` from the **Execution Graph** tab or ask me to re-run it here.',
        },
        created_at_ms: now - 5 * min,
      },
    ],
  };

  const policyRules: PolicyRule[] = [
    {
      id: 'deny-destructive-fs',
      effect: 'deny',
      principals: ['agent:*'],
      workspaces: [],
      command_prefix: [],
      command_regex: '^rm\\s+.*-[a-zA-Z]*r[a-zA-Z]*f[a-zA-Z]*\\s+(/|~|\\$HOME)(\\s|$)',
      interactive: null,
      reason: 'Recursive root or home directory deletion is prohibited',
    },
    {
      id: 'ask-shell-invocations',
      effect: 'ask',
      principals: ['agent:*'],
      workspaces: [],
      command_prefix: [
        ['sh', '-c'],
        ['bash', '-c'],
        ['zsh', '-c'],
      ],
      command_regex: null,
      interactive: null,
      reason: 'Arbitrary shell invocation requires human review',
    },
    {
      id: 'allow-readonly-git',
      effect: 'allow',
      principals: ['agent:*'],
      workspaces: [],
      command_prefix: [
        ['git', 'status'],
        ['git', 'diff'],
        ['git', 'log'],
        ['git', 'branch'],
      ],
      command_regex: null,
      interactive: null,
      reason: 'Read-only git inspection is allowed',
    },
  ];

  const policyRequests: PolicyRequest[] = [
    {
      id: 'preq_01JDEMO01',
      requested_by: 'agent:claude-code:sess_84a1',
      workspace: WS_MAIN,
      command_prefix: [
        ['npm', 'test'],
        ['npm', 'run', 'lint'],
      ],
      command_regex: null,
      interactive: false,
      reason: 'Run unit tests and linter iteratively without prompting on every edit',
      status: 'pending',
      decided_by: null,
      decided_at_ms: null,
      note: null,
      applied_rule_id: null,
      created_at_ms: now - 3 * min,
    },
  ];

  return {
    seq: events.length,
    operations,
    edges,
    executions,
    approvals,
    policyRules,
    policyRequests,
    events,
    logs,
    controlledBy: {},
    chatSessions,
    chatMessages,
  };
}

let state: DemoState = createInitialState();

function nextId(prefix: string): string {
  return `${prefix}_demo_${Math.random().toString(36).slice(2, 8)}`;
}

function pushEvent(
  workspace: string,
  actor: string,
  kind: string,
  payload: Record<string, unknown>,
  ids?: { graph_id?: string; op_id?: string; exec_id?: string }
): EventRecord {
  state.seq += 1;
  const ev: EventRecord = {
    seq: state.seq,
    ts_ms: Date.now(),
    workspace,
    graph_id: ids?.graph_id,
    op_id: ids?.op_id,
    exec_id: ids?.exec_id,
    actor,
    kind,
    payload,
  };
  state.events.push(ev);
  return ev;
}

export function resetDemoState(): void {
  state = createInitialState();
}

export const demoApi = {
  health: async (): Promise<HealthResponse> => ({
    ok: true,
    service: 'deep-screen (demo)',
    version: '0.1.0-demo',
    uptime_ms: 42 * 60_000,
    active_executions: state.executions.filter((e) => e.state === 'running').length,
    embedded_ui: false,
    chat_available: true,
    default_workspace: WS_MAIN,
  }),

  workspaces: async (): Promise<{ workspaces: string[] }> => ({
    workspaces: [WS_MAIN, WS_ML],
  }),

  presets: async (workspace: string): Promise<{ workspace: string; presets: PresetCommand[] }> => ({
    workspace,
    presets:
      workspace === WS_ML
        ? [
            { source: 'Makefile', label: 'make eval', command: ['make', 'eval'], description: 'Run embedding benchmark' },
            { source: 'Makefile', label: 'make lint', command: ['make', 'lint'], description: 'Ruff + mypy check' },
          ]
        : [
            { source: 'package.json', label: 'npm run build', command: ['npm', 'run', 'build'], description: 'Vite production build' },
            { source: 'package.json', label: 'npm test', command: ['npm', 'test'], description: 'Vitest unit tests' },
            { source: 'Cargo.toml', label: 'cargo test', command: ['cargo', 'test'], description: 'Run backend Rust tests' },
            { source: 'Makefile', label: 'make lint', command: ['make', 'lint'], description: 'Lint frontend + backend' },
          ],
  }),

  inspectEnvironment: async (workspace: string, includeExternal = true): Promise<EnvironmentSnapshot> => {
    const wsOps = state.operations.filter((o) => o.workspace === workspace);
    const opById = new Map(wsOps.map((o) => [o.id, o]));

    const active_executions = state.executions
      .filter((ex) => ex.state === 'running' && opById.has(ex.op_id))
      .map((ex) => {
        const op = opById.get(ex.op_id)!;
        const ports =
          ex.id === 'exec_01JDEV01'
            ? [{ protocol: 'tcp', address: '127.0.0.1', port: 3000, pid: ex.pid ?? 48210 }]
            : ex.id === 'exec_01JML01'
            ? [{ protocol: 'tcp', address: '127.0.0.1', port: 8090, pid: ex.pid ?? 51200 }]
            : [];
        return {
          execution: ex,
          operation: op,
          child_pids: ex.id === 'exec_01JDEV01' ? [48215, 48219] : [],
          listening_ports: ports,
          memory_bytes: ex.id === 'exec_01JML01' ? 612 * 1048576 : 148 * 1048576,
          cpu_percent: 2.4,
          controlled_by: state.controlledBy[ex.id] ?? null,
        };
      });

    const pending_operations = wsOps.filter((o) =>
      ['pending', 'awaiting_approval', 'ready'].includes(o.state)
    );
    const pendingIds = new Set(pending_operations.map((o) => o.id));
    const pending_edges = state.edges.filter((e) => pendingIds.has(e.to_op_id));
    const pending_approvals = state.approvals.filter(
      (a) => a.status === 'pending' && opById.has(a.op_id)
    );

    const summaries = state.executions
      .filter((ex) => ex.state !== 'running' && opById.has(ex.op_id))
      .map((ex) => {
        const op = opById.get(ex.op_id)!;
        return {
          exec_id: ex.id,
          op_id: op.id,
          graph_id: op.graph_id,
          command: op.spec.command,
          intent_summary: op.intent.summary,
          created_by: op.created_by,
          state: ex.state,
          exit_code: ex.exit_code,
          started_at_ms: ex.started_at_ms,
          ended_at_ms: ex.ended_at_ms,
          stdout_bytes: ex.stdout_bytes,
          stderr_bytes: ex.stderr_bytes,
        };
      })
      .reverse();

    return {
      workspace,
      captured_at_ms: Date.now(),
      latest_event_seq: state.seq,
      active_executions,
      pending_operations,
      pending_edges,
      pending_approvals,
      pending_policy_requests: state.policyRequests.filter(
        (r) => r.status === 'pending' && r.workspace === workspace
      ),
      recent_failures: summaries.filter((s) => s.state === 'failed' || s.state === 'killed'),
      recent_completed: summaries,
      external_observed: includeExternal
        ? [
            {
              pid: 1184,
              name: 'postgres',
              command: ['postgres', '-D', '/var/lib/postgresql/16/main'],
              cwd: workspace,
              listening_ports: [{ protocol: 'tcp', address: '127.0.0.1', port: 5432, pid: 1184 }],
              attribution: 'unmanaged_os_process',
            },
            {
              pid: 1422,
              name: 'redis-server',
              command: ['redis-server', '127.0.0.1:6379'],
              cwd: workspace,
              listening_ports: [{ protocol: 'tcp', address: '127.0.0.1', port: 6379, pid: 1422 }],
              attribution: 'unmanaged_os_process',
            },
          ]
        : [],
    };
  },

  listOperations: async (workspace: string): Promise<{ operations: Operation[] }> => ({
    operations: state.operations.filter((o) => o.workspace === workspace).slice().reverse(),
  }),

  submitOperation: async (body: {
    command: string[];
    cwd?: string;
    workspace?: string;
    interactive?: boolean;
    wrapper?: WrapperRequest;
    intent?: { summary: string; tags?: string[] };
  }): Promise<{ operation: Operation }> => {
    const now = Date.now();
    const ws = body.workspace || WS_MAIN;
    const opId = nextId('op');
    const graphId = nextId('graph');
    const execId = nextId('exec');
    const op: Operation = {
      id: opId,
      graph_id: graphId,
      workspace: ws,
      created_by: 'human:demo-visitor',
      intent: { summary: body.intent?.summary || `Demo run: ${body.command.join(' ')}`, tags: ['demo'] },
      spec: {
        command: body.command,
        cwd: body.cwd || ws,
        env_overrides: {},
        interactive: Boolean(body.interactive),
        max_retries: 0,
        wrapper: body.wrapper ?? null,
      },
      join_mode: 'all',
      state: body.interactive ? 'running' : 'succeeded',
      revision: 1,
      created_at_ms: now,
      updated_at_ms: now,
    };
    state.operations.push(op);

    const demoTrace = body.wrapper
      ? `[demo ${body.wrapper.id}] execve("${body.command[0] ?? ''}", ${JSON.stringify(body.command)}) = 0\n[demo ${body.wrapper.id}] write(1, "...", 64) = 64\n[demo ${body.wrapper.id}] exit_group(0) = ?\n`
      : '';
    const ex: Execution = {
      id: execId,
      op_id: opId,
      attempt: 1,
      pid: 52000 + Math.floor(Math.random() * 4000),
      pgid: 52000,
      state: body.interactive ? 'running' : 'succeeded',
      exit_code: body.interactive ? null : 0,
      stdout_bytes: 220,
      stderr_bytes: 0,
      pty_bytes: body.interactive ? 180 : 0,
      wrapper_id: body.wrapper?.id ?? null,
      trace_bytes: demoTrace.length,
      started_at_ms: now,
      ended_at_ms: body.interactive ? null : now + 420,
    };
    state.executions.push(ex);

    const out = `\x1b[36m[demo]\x1b[0m Executed: ${body.command.join(' ')}\r\n\x1b[32m✓ Completed cleanly in simulated demo environment.\x1b[0m\r\n`;
    state.logs[execId] = body.interactive
      ? { stdout: '', stderr: '', pty: `${out}$ `, trace: demoTrace }
      : { stdout: out, stderr: '', pty: '', trace: demoTrace };

    pushEvent(ws, op.created_by, 'operation.created', { command: body.command }, { graph_id: graphId, op_id: opId });
    pushEvent(
      ws,
      'system:dscr',
      body.interactive ? 'execution.started' : 'execution.succeeded',
      { command: body.command, exit_code: body.interactive ? null : 0 },
      { graph_id: graphId, op_id: opId, exec_id: execId }
    );
    return { operation: op };
  },

  attachContinuation: async (
    fromOpId: string,
    body: { condition: string; operation: { command: string[]; intent?: { summary: string } } }
  ): Promise<{ operation: Operation }> => {
    const upstream = state.operations.find((o) => o.id === fromOpId);
    if (!upstream) throw new Error(`operation ${fromOpId} not found`);
    const now = Date.now();
    const opId = nextId('op');
    const satisfied =
      (body.condition === 'on_success' && upstream.state === 'succeeded') ||
      (body.condition === 'on_failure' && upstream.state === 'failed') ||
      (body.condition === 'on_settled' && ['succeeded', 'failed', 'cancelled'].includes(upstream.state));

    const op: Operation = {
      id: opId,
      graph_id: upstream.graph_id,
      workspace: upstream.workspace,
      created_by: 'human:demo-visitor',
      intent: { summary: body.operation.intent?.summary || `Continuation (${body.condition})`, tags: ['continuation'] },
      spec: {
        command: body.operation.command,
        cwd: upstream.workspace,
        env_overrides: {},
        interactive: false,
        max_retries: 0,
      },
      join_mode: 'all',
      state: satisfied ? 'succeeded' : 'pending',
      revision: 1,
      created_at_ms: now,
      updated_at_ms: now,
    };
    state.operations.push(op);
    state.edges.push({
      id: nextId('edge'),
      from_op_id: fromOpId,
      to_op_id: opId,
      condition: body.condition,
      created_at_ms: now,
    });

    if (satisfied) {
      const execId = nextId('exec');
      state.executions.push({
        id: execId,
        op_id: opId,
        attempt: 1,
        pid: 54120,
        pgid: 54120,
        state: 'succeeded',
        exit_code: 0,
        stdout_bytes: 160,
        stderr_bytes: 0,
        pty_bytes: 0,
        started_at_ms: now,
        ended_at_ms: now + 210,
      });
      state.logs[execId] = {
        stdout: `[demo] Upstream ${fromOpId} was already ${upstream.state} -> evaluated immediately and ran: ${body.operation.command.join(' ')}\n✓ exit 0\n`,
        stderr: '',
        pty: '',
      };
    }

    pushEvent(
      upstream.workspace,
      'human:demo-visitor',
      'dependency.added',
      { from_op_id: fromOpId, to_op_id: opId, condition: body.condition, immediate_eval: satisfied },
      { graph_id: upstream.graph_id, op_id: opId }
    );
    return { operation: op };
  },

  cancelOperation: async (opId: string): Promise<Operation> => {
    const op = state.operations.find((o) => o.id === opId);
    if (!op) throw new Error('operation not found');
    op.state = 'cancelled';
    op.revision += 1;
    for (const ex of state.executions) {
      if (ex.op_id === opId && ex.state === 'running') {
        ex.state = 'killed';
        ex.ended_at_ms = Date.now();
      }
    }
    pushEvent(op.workspace, 'human:demo-visitor', 'operation.cancelled', { op_id: opId }, { graph_id: op.graph_id, op_id: opId });
    return op;
  },

  retryOperation: async (opId: string): Promise<Execution> => {
    const op = state.operations.find((o) => o.id === opId);
    if (!op) throw new Error('operation not found');
    const prev = state.executions.filter((e) => e.op_id === opId).length;
    const now = Date.now();
    const execId = nextId('exec');
    op.state = 'succeeded';
    op.revision += 1;
    const ex: Execution = {
      id: execId,
      op_id: opId,
      attempt: prev + 1,
      pid: 55310,
      pgid: 55310,
      state: 'succeeded',
      exit_code: 0,
      stdout_bytes: 195,
      stderr_bytes: 0,
      pty_bytes: 0,
      started_at_ms: now,
      ended_at_ms: now + 350,
    };
    state.executions.push(ex);
    state.logs[execId] = {
      stdout: `[demo] Retry attempt #${ex.attempt} for ${op.spec.command.join(' ')}\n✓ All checks passed on retry!\n`,
      stderr: '',
      pty: '',
    };
    pushEvent(op.workspace, 'human:demo-visitor', 'operation.retried', { attempt: ex.attempt }, { graph_id: op.graph_id, op_id: opId, exec_id: execId });
    return ex;
  },

  getGraph: async (graphId: string): Promise<GraphSnapshot> => {
    const operations = state.operations.filter((o) => o.graph_id === graphId);
    const opIds = new Set(operations.map((o) => o.id));
    return {
      graph_id: graphId,
      operations,
      edges: state.edges.filter((e) => opIds.has(e.from_op_id) || opIds.has(e.to_op_id)),
      executions: state.executions.filter((ex) => opIds.has(ex.op_id)),
    };
  },

  signalExecution: async (execId: string, signal = 'SIGTERM'): Promise<{ ok: boolean }> => {
    const ex = state.executions.find((e) => e.id === execId);
    if (ex && ex.state === 'running') {
      ex.state = 'killed';
      ex.exit_signal = signal;
      ex.ended_at_ms = Date.now();
      const op = state.operations.find((o) => o.id === ex.op_id);
      if (op) {
        op.state = 'cancelled';
        pushEvent(op.workspace, 'human:demo-visitor', 'execution.signalled', { signal }, { graph_id: op.graph_id, op_id: op.id, exec_id: execId });
      }
    }
    return { ok: true };
  },

  controlExecution: async (execId: string, action: 'take' | 'release'): Promise<{ ok: boolean }> => {
    state.controlledBy[execId] = action === 'take' ? 'human:demo-visitor' : null;
    pushEvent(
      WS_MAIN,
      'human:demo-visitor',
      action === 'take' ? 'pty.control_taken' : 'pty.control_released',
      { exec_id: execId }
    );
    return { ok: true };
  },

  getLogs: async (execId: string, stream: 'stdout' | 'stderr' | 'pty' | 'trace' = 'stdout') => {
    const entry = state.logs[execId] ?? { stdout: '', stderr: '', pty: '', trace: '' };
    const text = entry[stream] || '';
    return { exec_id: execId, stream, text, total_bytes: text.length };
  },

  listWrappers: async (): Promise<{ wrappers: WrapperStatusView[] }> => ({
    wrappers: [
      {
        id: 'strace',
        name: 'strace',
        description: 'Trace system calls and signals via strace (-f -o <trace_file>)',
        binary: 'strace',
        args: ['-f', '-o', '{trace_file}', '{extra_args}', '--', '{command}'],
        default_extra_args: [],
        mode: 'wrap',
        output_mode: 'file',
        enabled: true,
        allow_extra_args: true,
        supports_interactive: true,
        env: {},
        available: true,
        resolved_path: '/usr/bin/strace',
      },
      {
        id: 'perf_trace',
        name: 'perf trace',
        description: 'Low-overhead syscall tracing via perf trace (-o <trace_file>)',
        binary: 'perf',
        args: ['trace', '-o', '{trace_file}', '{extra_args}', '--', '{command}'],
        default_extra_args: [],
        mode: 'wrap',
        output_mode: 'file',
        enabled: true,
        allow_extra_args: true,
        supports_interactive: true,
        env: {},
        available: true,
        resolved_path: '/usr/bin/perf',
      },
      {
        id: 'bpftrace',
        name: 'bpftrace',
        description: 'eBPF tracing via bpftrace (-o <trace_file> -c <command>)',
        binary: 'bpftrace',
        args: ['-o', '{trace_file}', '-c', '{command_shell}', '{extra_args}'],
        default_extra_args: [
          '-e',
          'tracepoint:raw_syscalls:sys_enter /pid == cpid/ { @[comm, args->id] = count(); }',
        ],
        mode: 'wrap',
        output_mode: 'file',
        enabled: true,
        allow_extra_args: true,
        supports_interactive: true,
        env: {},
        available: true,
        resolved_path: '/usr/bin/bpftrace',
      },
      {
        id: 'jai',
        name: 'jai (casual)',
        description: 'Sandbox command via Stanford SCS jai in casual mode (CoW home overlay, writable cwd)',
        binary: 'jai',
        args: ['-m', 'casual', '{extra_args}', '--', '{command}'],
        default_extra_args: [],
        mode: 'wrap',
        output_mode: 'none',
        enabled: true,
        allow_extra_args: true,
        supports_interactive: true,
        env: {},
        available: true,
        resolved_path: '/usr/local/bin/jai',
      },
      {
        id: 'jai_strict',
        name: 'jai (strict)',
        description: 'Sandbox command via Stanford SCS jai in strict mode (unprivileged jai user, empty home)',
        binary: 'jai',
        args: ['-m', 'strict', '{extra_args}', '--', '{command}'],
        default_extra_args: [],
        mode: 'wrap',
        output_mode: 'none',
        enabled: true,
        allow_extra_args: true,
        supports_interactive: true,
        env: {},
        available: true,
        resolved_path: '/usr/local/bin/jai',
      },
      {
        id: 'jai_bare',
        name: 'jai (bare)',
        description: 'Sandbox command via Stanford SCS jai in bare mode (empty home, current user credentials)',
        binary: 'jai',
        args: ['-m', 'bare', '{extra_args}', '--', '{command}'],
        default_extra_args: [],
        mode: 'wrap',
        output_mode: 'none',
        enabled: true,
        allow_extra_args: true,
        supports_interactive: true,
        env: {},
        available: true,
        resolved_path: '/usr/local/bin/jai',
      },
    ],
  }),

  listApprovals: async (pendingOnly = false) => {
    const list = pendingOnly
      ? state.approvals.filter((a) => a.status === 'pending')
      : state.approvals;
    return {
      approvals: list.map((a) => ({
        approval: a,
        operation: state.operations.find((o) => o.id === a.op_id),
      })),
    };
  },

  decideApproval: async (
    id: string,
    approve: boolean,
    note?: string,
    saveRule = false
  ): Promise<ApprovalRequest> => {
    const apr = state.approvals.find((a) => a.id === id);
    if (!apr) throw new Error('approval not found');
    apr.status = approve ? 'approved' : 'rejected';
    apr.decided_by = 'human:demo-visitor';
    apr.decided_at_ms = Date.now();
    apr.note = note ?? null;

    const op = state.operations.find((o) => o.id === apr.op_id);
    if (op) {
      op.state = approve ? 'succeeded' : 'denied';
      if (approve && saveRule && op.spec.command.length > 0) {
        const prefix = op.spec.command.slice(0, Math.min(2, op.spec.command.length));
        state.policyRules.push({
          id: `approved-${apr.id.slice(4, 12)}`,
          effect: 'allow',
          principals: [op.created_by],
          workspaces: [op.workspace],
          command_prefix: [prefix],
          command_regex: null,
          interactive: null,
          reason: `Promoted from approval ${apr.id} by human:demo-visitor for ${op.created_by}`,
        });
      }
      if (approve) {
        const execId = nextId('exec');
        state.executions.push({
          id: execId,
          op_id: op.id,
          attempt: 1,
          pid: 56102,
          pgid: 56102,
          state: 'succeeded',
          exit_code: 0,
          stdout_bytes: 180,
          stderr_bytes: 0,
          pty_bytes: 0,
          started_at_ms: Date.now(),
          ended_at_ms: Date.now() + 260,
        });
        state.logs[execId] = {
          stdout: `[demo] Approved by human:demo-visitor -> executed: ${op.spec.command.join(' ')}\n✓ exit 0\n`,
          stderr: '',
          pty: '',
        };
      }
      pushEvent(
        op.workspace,
        'human:demo-visitor',
        approve ? 'operation.approved' : 'operation.denied',
        { approval_id: id, command: op.spec.command },
        { graph_id: op.graph_id, op_id: op.id }
      );
    }
    return apr;
  },

  listPolicyRules: async (): Promise<{ rules: PolicyRule[] }> => ({
    rules: state.policyRules.map((r) => ({ ...r })),
  }),

  addPolicyRule: async (body: {
    id?: string;
    effect: 'allow' | 'ask' | 'deny';
    principals?: string[];
    workspaces?: string[];
    command_prefix?: string[][];
    command_regex?: string | null;
    interactive?: boolean | null;
    reason?: string | null;
  }): Promise<{ rule: PolicyRule }> => {
    const rule: PolicyRule = {
      id: body.id?.trim() || nextId('rule'),
      effect: body.effect,
      principals: body.principals ?? [],
      workspaces: body.workspaces ?? [],
      command_prefix: body.command_prefix ?? [],
      command_regex: body.command_regex ?? null,
      interactive: body.interactive ?? null,
      reason: body.reason ?? null,
    };
    const idx = state.policyRules.findIndex((r) => r.id === rule.id);
    if (idx >= 0) state.policyRules[idx] = rule;
    else state.policyRules.push(rule);
    return { rule };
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
      reason?: string | null;
    }
  ): Promise<{ rule: PolicyRule }> => {
    const idx = state.policyRules.findIndex((r) => r.id === id);
    if (idx < 0) throw new Error(`policy rule '${id}' not found`);
    const rule: PolicyRule = {
      id,
      effect: body.effect,
      principals: body.principals ?? [],
      workspaces: body.workspaces ?? [],
      command_prefix: body.command_prefix ?? [],
      command_regex: body.command_regex ?? null,
      interactive: body.interactive ?? null,
      reason: body.reason ?? null,
    };
    state.policyRules[idx] = rule;
    return { rule };
  },

  deletePolicyRule: async (id: string): Promise<{ ok: boolean; deleted: string }> => {
    state.policyRules = state.policyRules.filter((r) => r.id !== id);
    return { ok: true, deleted: id };
  },

  listPolicyRequests: async (pendingOnly = false): Promise<{ requests: PolicyRequest[] }> => ({
    requests: state.policyRequests
      .filter((r) => !pendingOnly || r.status === 'pending')
      .map((r) => ({ ...r })),
  }),

  requestPreauthorization: async (body: {
    workspace?: string;
    command_prefix?: string[][];
    command_regex?: string | null;
    interactive?: boolean | null;
    reason: string;
  }): Promise<PolicyRequest> => {
    const req: PolicyRequest = {
      id: nextId('preq'),
      requested_by: 'agent:demo:auto_01',
      workspace: body.workspace || WS_MAIN,
      command_prefix: body.command_prefix ?? [],
      command_regex: body.command_regex ?? null,
      interactive: body.interactive ?? null,
      reason: body.reason || 'Preauthorization requested',
      status: 'pending',
      decided_by: null,
      decided_at_ms: null,
      note: null,
      applied_rule_id: null,
      created_at_ms: Date.now(),
    };
    state.policyRequests.unshift(req);
    return req;
  },

  decidePolicyRequest: async (
    id: string,
    approve: boolean,
    note?: string
  ): Promise<PolicyRequest> => {
    const req = state.policyRequests.find((r) => r.id === id);
    if (!req) throw new Error('policy request not found');
    req.status = approve ? 'approved' : 'rejected';
    req.decided_by = 'human:demo-visitor';
    req.decided_at_ms = Date.now();
    req.note = note ?? null;
    if (approve) {
      const ruleId = `preauth-${req.id.slice(5, 13)}`;
      req.applied_rule_id = ruleId;
      state.policyRules.push({
        id: ruleId,
        effect: 'allow',
        principals: [req.requested_by],
        workspaces: [req.workspace],
        command_prefix: req.command_prefix,
        command_regex: req.command_regex ?? null,
        interactive: req.interactive ?? null,
        reason: `Approved preauthorization request ${req.id}: ${req.reason}`,
      });
    }
    return { ...req };
  },

  evaluatePolicy: async (body: { principal_id: string; command: string[] }) => {
    const joined = body.command.join(' ');
    if (body.principal_id.startsWith('human:')) {
      return { effect: 'allow', matched_rule: 'default:human_execute', reason: 'Allowed by default human policy' };
    }
    if (/^rm\s+.*-rf\s+(\/|~)/.test(joined)) {
      return { effect: 'deny', matched_rule: 'deny-destructive-fs', reason: 'Recursive root or home deletion is prohibited' };
    }
    if (body.command[0] === 'git' && ['status', 'diff', 'log', 'branch'].includes(body.command[1])) {
      return { effect: 'allow', matched_rule: 'allow-readonly-git', reason: 'Read-only git inspection is allowed' };
    }
    if (['sh', 'bash', 'zsh'].includes(body.command[0]) && body.command[1] === '-c') {
      return { effect: 'ask', matched_rule: 'ask-shell-invocations', reason: 'Arbitrary shell invocation requires human review' };
    }
    return { effect: 'ask', matched_rule: 'default', reason: 'Requires human approval under default agent policy' };
  },

  pollEvents: async (afterEvent: number, workspace?: string) => {
    const events = state.events.filter(
      (e) => e.seq > afterEvent && (!workspace || e.workspace === workspace)
    );
    return {
      events,
      next_cursor: events.length ? events[events.length - 1].seq : afterEvent,
      timed_out: false,
    };
  },

  chatProviders: async (): Promise<{ available: boolean; providers: ProviderStatus[] }> => ({
    available: true,
    providers: [
      { provider: 'demo', env_var: 'DEMO_MODE', configured: true },
      { provider: 'anthropic', env_var: 'ANTHROPIC_API_KEY', configured: false },
      { provider: 'gemini', env_var: 'GEMINI_API_KEY', configured: false },
      { provider: 'openai', env_var: 'OPENAI_API_KEY', configured: false },
    ],
  }),

  chatModels: async (provider: string): Promise<{ provider: string; models: string[] }> => ({
    provider,
    models: ['demo-mcp-assistant'],
  }),

  listChatSessions: async (workspace: string) => ({
    sessions: state.chatSessions.filter((s) => s.workspace === workspace),
  }),

  createChatSession: async (body: { workspace: string; title?: string; provider: string; model: string }) => {
    const now = Date.now();
    const s: ChatSession = {
      id: nextId('chat'),
      workspace: body.workspace,
      title: body.title || 'Demo Assistant',
      provider: body.provider,
      model: body.model,
      created_at_ms: now,
      updated_at_ms: now,
    };
    state.chatSessions.unshift(s);
    state.chatMessages[s.id] = [];
    return s;
  },

  getChatSession: async (id: string) => {
    const session = state.chatSessions.find((s) => s.id === id);
    if (!session) throw new Error('session not found');
    return { session, messages: state.chatMessages[id] ?? [] };
  },

  deleteChatSession: async (id: string) => {
    state.chatSessions = state.chatSessions.filter((s) => s.id !== id);
    delete state.chatMessages[id];
    return { ok: true };
  },

  sendDemoChatTurn: async (
    sessionId: string,
    text: string,
    onEvent: (ev: Record<string, unknown>) => void
  ) => {
    const session = state.chatSessions.find((s) => s.id === sessionId);
    if (!session) return;
    const msgs = state.chatMessages[sessionId] ?? [];
    const now = Date.now();
    msgs.push({
      id: nextId('msg'),
      session_id: sessionId,
      seq: msgs.length + 1,
      role: 'user',
      content: { text },
      created_at_ms: now,
    });

    onEvent({ type: 'tool_call', name: 'inspect_environment', arguments: { workspace: session.workspace } });
    const env = await demoApi.inspectEnvironment(session.workspace, true);
    onEvent({
      type: 'tool_result',
      name: 'inspect_environment',
      result: { active: env.active_executions.length, pending_approvals: env.pending_approvals.length },
    });

    const reply =
      `[Simulated Demo Assistant via in-process MCP]\n\n` +
      `I inspected \`${session.workspace}\`: there are **${env.active_executions.length}** active supervised process(es), ` +
      `**${env.pending_approvals.length}** pending approval(s), and **${env.recent_failures.length}** recent failure(s).\n\n` +
      `When connected to a local \`dscr\` daemon with an API key (\`OPENAI_API_KEY\`, \`ANTHROPIC_API_KEY\`, \`GEMINI_API_KEY\`, etc.), ` +
      `this chat streams live from the \`genai\` crate and executes real MCP tools under your \`policy.toml\` rules.`;

    onEvent({ type: 'text_delta', text: reply });
    msgs.push({
      id: nextId('msg'),
      session_id: sessionId,
      seq: msgs.length + 1,
      role: 'assistant',
      content: { text: reply },
      created_at_ms: Date.now(),
    });
    state.chatMessages[sessionId] = msgs;
    onEvent({ type: 'done' });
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
  }): Promise<PsResponse> => {
    const entries = buildDemoPsEntries();
    let filtered = entries.filter((e) => {
      if (params?.supervised_only && !e.attribution.managed) return false;
      if (params?.pid !== undefined && e.pid !== params.pid) return false;
      if (params?.exec_id && e.attribution.exec_id !== params.exec_id) return false;
      if (params?.op_id && e.attribution.op_id !== params.op_id) return false;
      if (params?.graph_id && e.attribution.graph_id !== params.graph_id) return false;
      if (params?.workspace && e.attribution.workspace !== params.workspace && !e.cwd?.startsWith(params.workspace)) return false;
      if (params?.state && e.state.toLowerCase() !== params.state.toLowerCase()) return false;
      if (params?.search) {
        const q = params.search.toLowerCase();
        if (!e.name.toLowerCase().includes(q) && !e.command.join(' ').toLowerCase().includes(q) && !String(e.pid).includes(q)) {
          return false;
        }
      }
      return true;
    });
    const sortKey = (params?.sort || 'cpu').toLowerCase();
    const desc = params?.order ? params.order === 'desc' : sortKey !== 'pid' && sortKey !== 'name';
    filtered = filtered.slice().sort((a, b) => {
      let cmp = 0;
      if (sortKey === 'cpu') cmp = a.cpu_percent - b.cpu_percent;
      else if (sortKey === 'mem' || sortKey === 'memory' || sortKey === 'rss') cmp = a.rss_bytes - b.rss_bytes;
      else if (sortKey === 'vsz') cmp = a.vsz_bytes - b.vsz_bytes;
      else if (sortKey === 'io') cmp = (a.read_bytes + a.written_bytes) - (b.read_bytes + b.written_bytes);
      else if (sortKey === 'fds') cmp = a.fd_count - b.fd_count;
      else if (sortKey === 'threads') cmp = a.threads - b.threads;
      else if (sortKey === 'name') cmp = a.name.localeCompare(b.name);
      else cmp = a.pid - b.pid;
      return desc ? -cmp : cmp;
    });
    const total = filtered.length;
    if (params?.limit) filtered = filtered.slice(0, params.limit);
    return { captured_at_ms: Date.now(), total, processes: filtered };
  },

  top: async (params?: {
    sort_by?: string;
    limit?: number;
    workspace?: string;
    exec_id?: string;
    supervised_only?: boolean;
  }): Promise<TopResponse> => {
    const all = buildDemoPsEntries();
    const sortBy = (params?.sort_by || 'cpu').toLowerCase();
    const res = await demoApi.ps({
      workspace: params?.workspace,
      exec_id: params?.exec_id,
      supervised_only: params?.supervised_only,
      sort: sortBy,
      order: 'desc',
      limit: params?.limit ?? 25,
    });
    return {
      captured_at_ms: Date.now(),
      sort_by: sortBy,
      system: {
        cpu_count: 8,
        cpu_usage_percent: 34.6,
        load_avg: [1.42, 1.18, 0.96],
        total_memory_bytes: 32 * 1024 * 1024 * 1024,
        used_memory_bytes: 13.8 * 1024 * 1024 * 1024,
        available_memory_bytes: 18.2 * 1024 * 1024 * 1024,
        total_swap_bytes: 8 * 1024 * 1024 * 1024,
        used_swap_bytes: 256 * 1024 * 1024,
        uptime_secs: 184320,
        process_count: all.length,
        supervised_process_count: all.filter((p) => p.attribution.managed).length,
      },
      processes: res.processes,
    };
  },

  getExecutionPids: async (execId: string): Promise<{ exec_id: string; pids: TrackedPidRecord[] }> => {
    const all = buildDemoPsEntries();
    const now = Date.now();
    const matched = all.filter((p) => p.attribution.exec_id === execId);
    return {
      exec_id: execId,
      pids: matched.map((p) => ({
        exec_id: execId,
        op_id: p.attribution.op_id ?? '',
        pid: p.pid,
        ppid: p.ppid ?? null,
        role: p.attribution.role,
        comm: p.name,
        proc_start_time: p.start_time_secs,
        first_seen_ms: now - p.run_time_secs * 1000,
        last_seen_ms: now,
        alive: true,
      })),
    };
  },

  getProc: async (pid: number, includeEnv = false): Promise<ProcSnapshot> => {
    const all = buildDemoPsEntries();
    const entry = all.find((p) => p.pid === pid);
    if (!entry) throw new Error(`process ${pid} not found`);
    const op = entry.attribution.op_id
      ? state.operations.find((o) => o.id === entry.attribution.op_id)
      : undefined;
    return {
      pid: entry.pid,
      captured_at_ms: Date.now(),
      alive: true,
      comm: entry.name,
      command: entry.command,
      exe: entry.exe ?? `/usr/bin/${entry.name}`,
      cwd: entry.cwd ?? WS_MAIN,
      stat: {
        state: entry.state === 'Run' ? 'R' : 'S',
        ppid: entry.ppid ?? 1,
        pgrp: entry.pid,
        session: entry.pid,
        tty_nr: 0,
        utime_ticks: 4120,
        stime_ticks: 980,
        num_threads: entry.threads,
        starttime_ticks: entry.start_time_secs * 100,
        vsize_bytes: entry.vsz_bytes,
        rss_pages: Math.floor(entry.rss_bytes / 4096),
      },
      status: {
        Name: entry.name,
        State: entry.state === 'Run' ? 'R (running)' : 'S (sleeping)',
        Pid: String(entry.pid),
        PPid: String(entry.ppid ?? 1),
        Threads: String(entry.threads),
        VmSize: `${Math.round(entry.vsz_bytes / 1024)} kB`,
        VmRSS: `${Math.round(entry.rss_bytes / 1024)} kB`,
        voluntary_ctxt_switches: '14820',
        nonvoluntary_ctxt_switches: '412',
      },
      io: {
        rchar: entry.read_bytes * 2,
        wchar: entry.written_bytes * 2,
        syscr: 8420,
        syscw: 3190,
        read_bytes: entry.read_bytes,
        write_bytes: entry.written_bytes,
        cancelled_write_bytes: 0,
      },
      limits: [
        { resource: 'Max open files', soft: '1048576', hard: '1048576', units: 'files' },
        { resource: 'Max processes', soft: '126912', hard: '126912', units: 'processes' },
        { resource: 'Max resident set', soft: 'unlimited', hard: 'unlimited', units: 'bytes' },
        { resource: 'Max stack size', soft: '8388608', hard: 'unlimited', units: 'bytes' },
      ],
      cgroup: ['0::/user.slice/user-1000.slice/session-2.scope'],
      oom_score: 12,
      oom_score_adj: 0,
      fd_count: entry.fd_count,
      thread_ids: Array.from({ length: Math.min(entry.threads, 8) }, (_, i) => entry.pid + i),
      environ: includeEnv
        ? {
            PATH: '/usr/local/bin:/usr/bin:/bin',
            HOME: '/home/dev',
            ...(op?.spec.env_overrides ?? {}),
          }
        : null,
      attribution: entry.attribution,
    };
  },

  getExecutionProc: async (execId: string, includeEnv = false): Promise<{ exec_id: string; processes: ProcSnapshot[] }> => {
    const { pids } = await demoApi.getExecutionPids(execId);
    const processes = await Promise.all(pids.map((p) => demoApi.getProc(p.pid, includeEnv)));
    return { exec_id: execId, processes };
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
  }): Promise<LsofResponse> => {
    const all = buildDemoLsofEntries();
    let filtered = all.filter((e) => {
      if (params?.supervised_only && !e.attribution.managed) return false;
      if (params?.pid !== undefined && e.pid !== params.pid) return false;
      if (params?.exec_id && e.attribution.exec_id !== params.exec_id) return false;
      if (params?.op_id && e.attribution.op_id !== params.op_id) return false;
      if (params?.workspace && e.attribution.workspace !== params.workspace) return false;
      if (params?.kind && e.kind !== params.kind) return false;
      if (params?.listening_only && e.socket?.state !== 'LISTEN') return false;
      if (params?.path_contains) {
        const q = params.path_contains.toLowerCase();
        const hit =
          e.target.toLowerCase().includes(q) ||
          (e.socket?.local_addr.toLowerCase().includes(q) ?? false) ||
          (e.socket?.remote_addr?.toLowerCase().includes(q) ?? false);
        if (!hit) return false;
      }
      return true;
    });
    const total = filtered.length;
    if (params?.limit) filtered = filtered.slice(0, params.limit);
    return { captured_at_ms: Date.now(), total, entries: filtered };
  },
};

function buildDemoPsEntries(): PsEntry[] {
  const nowSec = Math.floor(Date.now() / 1000);
  const entries: PsEntry[] = [];
  for (const ex of state.executions) {
    if (ex.state !== 'running' || !ex.pid) continue;
    const op = state.operations.find((o) => o.id === ex.op_id);
    if (!op) continue;
    const attr: PidAttribution = {
      managed: true,
      role: 'root',
      exec_id: ex.id,
      op_id: op.id,
      graph_id: op.graph_id,
      workspace: op.workspace,
      created_by: op.created_by,
      wrapper_id: ex.wrapper_id ?? null,
    };
    const isVite = ex.id === 'exec_01JDEV01';
    const isCargo = ex.id === 'exec_01JPTY01';
    const rss = isVite ? 148 * 1024 * 1024 : isCargo ? 412 * 1024 * 1024 : 96 * 1024 * 1024;
    const cpu = isVite ? 4.2 : isCargo ? 22.8 : 11.4;
    entries.push({
      pid: ex.pid,
      ppid: 1,
      uid: '1000',
      state: isCargo ? 'Run' : 'Sleep',
      cpu_percent: cpu,
      mem_percent: Number(((rss / (32 * 1024 * 1024 * 1024)) * 100).toFixed(2)),
      rss_bytes: rss,
      vsz_bytes: rss * 3,
      read_bytes: isCargo ? 84 * 1024 * 1024 : 18 * 1024 * 1024,
      written_bytes: isCargo ? 26 * 1024 * 1024 : 4 * 1024 * 1024,
      threads: isVite ? 11 : 8,
      fd_count: isVite ? 42 : 28,
      start_time_secs: nowSec - 1800,
      run_time_secs: 1800,
      name: op.spec.command[0] ?? 'process',
      command: op.spec.command,
      cwd: op.spec.cwd,
      exe: `/usr/bin/${op.spec.command[0] ?? 'process'}`,
      listening_ports: isVite
        ? [{ protocol: 'tcp', address: '127.0.0.1', port: 3000, pid: ex.pid }]
        : [],
      attribution: attr,
    });
    if (isVite) {
      entries.push({
        pid: ex.pid + 1,
        ppid: ex.pid,
        uid: '1000',
        state: 'Sleep',
        cpu_percent: 1.9,
        mem_percent: 0.24,
        rss_bytes: 78 * 1024 * 1024,
        vsz_bytes: 290 * 1024 * 1024,
        read_bytes: 12 * 1024 * 1024,
        written_bytes: 2 * 1024 * 1024,
        threads: 6,
        fd_count: 19,
        start_time_secs: nowSec - 1795,
        run_time_secs: 1795,
        name: 'esbuild',
        command: ['esbuild', '--service=0.24.0', '--ping'],
        cwd: op.spec.cwd,
        exe: `${op.spec.cwd}/node_modules/@esbuild/linux-x64/bin/esbuild`,
        listening_ports: [],
        attribution: { ...attr, role: 'child' },
      });
    }
  }
  entries.push({
    pid: 9812,
    ppid: 1,
    uid: '1000',
    state: 'Sleep',
    cpu_percent: 0.6,
    mem_percent: 0.31,
    rss_bytes: 102 * 1024 * 1024,
    vsz_bytes: 420 * 1024 * 1024,
    read_bytes: 6 * 1024 * 1024,
    written_bytes: 12 * 1024 * 1024,
    threads: 4,
    fd_count: 24,
    start_time_secs: nowSec - 14400,
    run_time_secs: 14400,
    name: 'postgres',
    command: ['postgres', '-D', '/var/lib/postgresql/data'],
    cwd: WS_MAIN,
    exe: '/usr/lib/postgresql/16/bin/postgres',
    listening_ports: [{ protocol: 'tcp', address: '127.0.0.1', port: 5432, pid: 9812 }],
    attribution: {
      managed: false,
      role: 'unmanaged_os_process',
    },
  });
  return entries;
}

function buildDemoLsofEntries(): LsofEntry[] {
  const entries: LsofEntry[] = [];
  for (const p of buildDemoPsEntries()) {
    entries.push({
      pid: p.pid,
      comm: p.name,
      fd: '0',
      kind: 'pipe',
      target: `pipe:[${100000 + p.pid}]`,
      flags: '0100000',
      pos: 0,
      socket: null,
      attribution: p.attribution,
    });
    entries.push({
      pid: p.pid,
      comm: p.name,
      fd: '3',
      kind: 'file',
      target: `${p.cwd ?? WS_MAIN}/package.json`,
      flags: '0100000',
      pos: 1024,
      socket: null,
      attribution: p.attribution,
    });
    for (const lp of p.listening_ports) {
      entries.push({
        pid: p.pid,
        comm: p.name,
        fd: '12',
        kind: 'socket',
        target: `socket:[${200000 + lp.port}]`,
        flags: '02004002',
        pos: 0,
        socket: {
          protocol: lp.protocol,
          local_addr: `${lp.address}:${lp.port}`,
          remote_addr: '0.0.0.0:0',
          state: 'LISTEN',
          inode: 200000 + lp.port,
        },
        attribution: p.attribution,
      });
    }
  }
  return entries;
}
