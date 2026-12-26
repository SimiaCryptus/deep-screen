# Deep Screen (`dscr`) — Agent & Human Onboarding

> **Machine-readable quickstart for AI coding agents and developers.**
> Architecture: **Single-Binary Rust-Hosted Web UI + Persistent Process Supervisor + Transactional Dynamic Execution Graph + Policy Broker + Immutable Operational Audit Journal**

Deep Screen solves **operational amnesia** in environments shared by humans and AI agents: instead of inheriting a workspace with mystery processes holding ports, agents and humans inspect and collaborate through one persistent, policy-governed execution daemon.

- **Web UI & Interactive Demo:** `https://deep-screen.cognotik.com/`
- **Local Rust-Hosted Daemon + UI:** `http://127.0.0.1:7890/` (`dscr daemon start`)
- **MCP Server:** Streamable HTTP `POST http://127.0.0.1:7890/mcp` or stdio `dscr mcp --agent <name>`

---

## 1. Install the Native CLI (`dscr`)

```bash
curl -fsSL https://deep-screen.cognotik.com/install.sh | sh
dscr --version
```

Start the local daemon & Rust-hosted Web UI:

```bash
dscr daemon start --port 7890
# Open http://127.0.0.1:7890/
```

---

## 2. Canonical Agent Loop (Inspect → Submit → Continue → Poll)

### Step 1 — Inspect the Workspace Before Acting
Always call `inspect_environment` (or `dscr inspect`) before starting dev servers, builds, or terminating processes:

```bash
dscr inspect /path/to/workspace
```

Returns:
- `active_executions`: Supervised processes, PIDs, child trees, listening TCP/UDP ports, memory, and who started them.
- `pending_operations` & `pending_edges`: Queued follow-up continuations registered by previous sessions.
- `pending_approvals`: Commands awaiting human approval.
- `recent_failures` & `recent_completed`: Recent exit codes and log cursors.
- `external_observed`: Unmanaged OS processes in the workspace (explicitly labeled `unmanaged_os_process`).

### Step 2 — Submit Commands with Explicit `argv` & Intent
Avoid wrapping commands in `sh -c` unless required (arbitrary shells default to `ask` in `policy.toml`):

```bash
dscr run --intent "Run Rust unit tests" -- cargo test
dscr run -i --intent "Interactive watch loop" -- cargo watch -x test
```

### Step 3 — Attach Dynamic Continuations
Attach `on_success`, `on_failure`, `on_settled`, or `on_cancelled` continuations to any operation. Deep Screen evaluates mutations inside serialized SQLite `BEGIN IMMEDIATE` transactions, so attaching a continuation 1ms after completion behaves identically to attaching it before completion.

### Step 4 — Consume Events with a Resumable Cursor
Use `poll_events(after_event, workspace, timeout_ms)` to wait for state transitions without losing intervening history if your session disconnects.

---

## 3. MCP Server Integration

### Option A — Stdio MCP (`dscr mcp`)
```json
{
  "mcpServers": {
    "deep-screen": {
      "command": "dscr",
      "args": ["mcp", "--agent", "claude-code"]
    }
  }
}
```

### Option B — Streamable HTTP MCP (`/mcp`)
Send MCP JSON-RPC 2.0 requests directly to `POST http://127.0.0.1:7890/mcp` with optional `Authorization: Bearer <token>` (minted via `dscr token --principal <agent>`).

### Exposed MCP Tools (9)

| Tool | Purpose |
| :--- | :--- |
| `inspect_environment` | Active supervised processes, bound ports, pending graph, recent failures, and unmanaged OS processes |
| `submit_operation` | Submit a command (piped or interactive PTY) with optional inline `on_success`/`on_failure` continuations |
| `attach_continuation` | Dynamically attach a follow-up operation to an existing op (transactionally safe even if already settled) |
| `poll_events` | Resumable cursor-based long-poll for operational events (`after_event`, `timeout_ms`) |
| `get_execution_logs` | Fetch historical `stdout`, `stderr`, or `pty` output by byte offset or tail |
| `signal_execution` | Send `SIGINT` / `SIGTERM` / `SIGKILL` / `SIGHUP` subject to ownership policy |
| `send_input` | Write stdin/PTY input (returns `423 Locked` if a human has taken interactive control) |
| `cancel_operation` | Cancel a pending or running operation and cascade cancellation to dependent branches |
| `get_graph` | Retrieve full dynamic execution graph (`operations`, `edges`, `executions`) |

---

## 4. Optional Built-In `genai` Chat

If any standard LLM provider key is set in the daemon's environment (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `GROQ_API_KEY`, `DEEPSEEK_API_KEY`, `XAI_API_KEY`, or `OLLAMA_HOST`), the Web UI **Agent Chat** tab and `dscr chat` automatically activate with direct in-process access to all 9 MCP tools under the same `policy.toml` governance.
