# Deep Screen (`deep-screen` / `dscr`) — Architecture & Implementation Plan

> **Architecture:** Single-binary **Rust-hosted Web UI** (`axum 0.8` + embedded React/TypeScript/xterm.js frontend), local process supervision daemon, transactional dynamic execution graph scheduler, policy/authorization broker, immutable operational event journal, and optional built-in **`genai`** chat sessions backed directly by the daemon's MCP tools.
>
> **Interfaces:** Local Web UI (`http://127.0.0.1:7890`) · REST + Cursor Long-Poll + SSE + WebSocket · MCP (`rmcp` Streamable HTTP `/mcp` & `dscr mcp` stdio) · Built-in `genai` Chat (`dscr-chat`) · Native CLI (`dscr`).
>
> **Core Thesis:** A durable, dynamically extensible execution graph whose nodes are supervised OS processes and whose edges encode authorized follow-up actions, backed by an immutable operational history shared across humans and AI agents.

---

## Table of Contents

1. [Vision, Problem Statement & Product Boundaries](#1-vision-problem-statement--product-boundaries)
2. [Technical Research & Key Architectural Decisions](#2-technical-research--key-architectural-decisions)
3. [System Architecture & Data Flow](#3-system-architecture--data-flow)
4. [Cargo Workspace & Crate Topology](#4-cargo-workspace--crate-topology)
5. [Core Domain Model & Transactional State Machine](#5-core-domain-model--transactional-state-machine)
6. [Storage Layer: SQLite WAL Journal + Chunked Log Store](#6-storage-layer-sqlite-wal-journal--chunked-log-store)
7. [Process Supervision, PTY Multiplexing & Environment Introspection](#7-process-supervision-pty-multiplexing--environment-introspection)
8. [Authorization, Policy Engine & Human-in-the-Loop Approvals](#8-authorization-policy-engine--human-in-the-loop-approvals)
9. [API Surface: REST, Cursor Polling, WebSocket PTY, MCP & CLI](#9-api-surface-rest-cursor-polling-websocket-pty-mcp--cli)
10. [Optional Built-In Chat Sessions (`genai` + In-Process MCP)](#10-optional-built-in-chat-sessions-genai--in-process-mcp)
11. [Rust-Hosted Web UI Specification](#11-rust-hosted-web-ui-specification)
12. [Security & Threat Model](#12-security--threat-model)
13. [Testing, Quality Gates, Packaging & Cognotik Integration](#13-testing-quality-gates-packaging--cognotik-integration)
14. [Phased Implementation Roadmap](#14-phased-implementation-roadmap)

---

## 1. Vision, Problem Statement & Product Boundaries

### 1.1 The Problem: Operational Amnesia in Shared Human/Agent Environments

Modern agentic development exposes a structural gap between operating systems and AI agents: **agents inherit a local environment without inheriting its operational history.**

An agent starts a dev server, launches a background test suite, or aborts mid-build leaving a process bound to port `3000`. Its conversation ends. When the next agent—or a human developer—enters the workspace, neither the OS nor the new conversation can answer:

- Why is port `3000` occupied, and what command launched it?
- Which agent session (or human) started it, and what were they trying to accomplish?
- Is it safe to terminate, or is a follow-up operation waiting on it?
- Did a previous build fail halfway through, and what was the exact output?

The OS knows *what* is running, not *why* it was started. Conversation transcripts may explain *why*, but they are ephemeral and siloed per platform. **Deep Screen bridges that gap** by acting as the **authoritative local execution supervisor and operational historian** shared across every agent platform and human developer on the machine.

### 1.2 What Deep Screen Is (and Deliberately Is Not)

Deep Screen is intentionally narrow—matching the mechanical boundary of process supervisors (`systemd-run`, `pueue`, `tmux`/`screen`, `sudo`, `journald`) rather than automation platforms:

| Deep Screen **IS** | Deep Screen **IS NOT** |
| :--- | :--- |
| A local **process execution and supervision daemon** (`screen` for agents) | A workflow definition language or YAML CI/CD pipeline engine (not Jenkins/Dagu/Windmill) |
| A **persistent operational memory** (`inspect_environment` + immutable audit journal) | An agent orchestration framework (agents are clients; Deep Screen maintains shared operational state) |
| A **dynamic execution graph** where agents/humans attach continuations at runtime | A static DAG compiler requiring predefined task manifests (`Makefile` / `package.json` stay authoritative for *what* commands mean) |
| An **independent command authorization & HITL approval broker** decoupled from any single agent IDE | A container runtime or OS sandbox manager (authorization ≠ sandboxing; commands run under ordinary OS user permissions) |
| A **clean local Web UI** to launch, observe, attach to, and debug builds/tests even without AI | A distributed cluster job scheduler |

### 1.3 Core Design Principles

1. **`inspect_environment` First:** Entering a workspace should start with situational awareness—active supervised processes, bound ports, pending continuations, recent failures, and explicitly labeled externally observed processes—before mutating state.
2. **Mutable Future, Immutable Past:** Pending operations and continuations in the execution graph can be added, rewired, or cancelled at any time; executed attempts, policy decisions, and emitted events are strictly append-only.
3. **Separate Intent, Lifecycle, and Consequences (Honest Epistemic Boundaries):**
   - **Intent:** Who requested the operation, from which agent/session, declared purpose/tags, workspace, command, and parameters.
   - **Lifecycle:** Timestamps, PID/PGID, child process tree, signals delivered, exit code/signal, who terminated it.
   - **Consequences:** Captured stdout/stderr/PTY streams and observed listening ports. Deep Screen explicitly distinguishes **observed consequences** (process logs, exit status, OS-queried sockets) from **declared/inferred consequences** (artifacts/side effects reported by callers), and marks unmanaged OS processes as `external_observed` rather than guessing attribution.
4. **Operations ≠ Executions:** Retrying a failed operation creates a new `Execution` record linked to the same `Operation`, preserving the first attempt's logs, PID, and failure reason intact.
5. **Single-Binary Rust-Hosted Web UI:** One native binary (`dscr`) serves the HTTP/SSE/WebSocket API, MCP endpoint, and embedded Web UI with zero external runtime dependencies (no Node, Python, Docker, or external DB required to run).

---

## 2. Technical Research & Key Architectural Decisions

Before locking the crate topology and wire protocols, six key Rust systems-engineering tradeoffs were researched and resolved.

### 2.1 Process Execution & PTY Layer: `tokio::process` + `portable-pty`

| Candidate | Platform | Async Integration | Tradeoff & Decision |
| :--- | :--- | :--- | :--- |
| **`tokio::process::Command`** | Linux, macOS, Windows | Native async pipes (`epoll`/`kqueue`/IOCP) | **Primary path for `interactive: false`.** Avoids PTY line-discipline overhead, preserves separate `stdout` and `stderr` streams cleanly, and supports `pre_exec` (`setsid`/`setpgid`) on Unix. |
| **`portable-pty`** (WezTerm) | Linux, macOS, Windows (ConPTY) | Blocking `Read`/`Write` bridged via `tokio::task::spawn_blocking` | **Primary path for `interactive: true`.** Battle-tested cross-platform PTY (Unix98 + Windows ConPTY), clean `PtySize` resize, and cloneable reader/writer handles. |
| **`tokio-pty-process`** | Unix-only | Native Tokio reactor | **Rejected as primary** due to Unix-only constraint and smaller maintenance footprint relative to `portable-pty`. |

**Decision:** Support both modes explicitly via `interactive: bool` on each Operation. Non-interactive operations use `tokio::process::Command` with distinct stdout/stderr pipes; interactive operations allocate a PTY via `portable-pty`, bridge I/O through bounded Tokio channels (`spawn_blocking`), and support live resize and multi-client attach via `xterm.js`.

### 2.2 Process Tree Isolation & Daemon Restart Survival

A classic supervisor pitfall is deciding what happens to child processes when the daemon itself restarts or crashes:

- **Tier 1 (MVP — Direct Supervision + Reconciliation):**
  - On Unix, spawn every supervised child in its own session/process group via `setsid()` (via `CommandExt::pre_exec` / `rustix` or `libc`). This decouples the child from the daemon's controlling terminal so signals sent to the daemon do not accidentally cascade, and lets Deep Screen cleanly terminate entire process trees with `killpg(-pgid, SIGTERM)` → grace period → `SIGKILL`.
  - On Windows, assign each execution to a Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` disabled when detached, or enabled for managed teardown).
  - Persist `(pid, pgid, process_start_time_ticks)` in SQLite. If the daemon restarts, a startup reconciliation pass verifies live processes against `(pid, start_time)` (preventing PID-reuse misidentification), marks vanished processes as `lost_during_restart`, and marks still-running processes as `orphaned_alive` (still inspectable and killable by PID/PGID, though stdout/stderr pipes from the prior daemon instance are closed).
- **Tier 2 (Full Restart Survival — `dscr-shim` + Cgroups v2 / `pidfd`):**
  - Modeled on Podman/CRI-O's **`conmon`** architecture: an optional tiny per-execution sentinel (`dscr --shim <exec_id>`) owns the child's stdio/PTY file descriptors, appends directly to the execution's log file, writes exit status to a sidecar status file, and exposes a per-execution Unix domain socket for live attach/resize/signal.
  - On Linux, optionally place each execution into a transient user cgroup scope (`systemd-run --user --scope` or user-delegated cgroup v2 subtree) and monitor via `pidfd_open` (`rustix::process::pidfd_open`) to eliminate PID-recycling races entirely.
  - When `dscr` daemon restarts, it reconnects to active `dscr-shim` sockets with **zero dropped output and zero interrupted processes**.

### 2.3 Environment & Port Introspection: `listeners` + `sysinfo`

- `sysinfo` provides fast, cross-platform process enumeration (PID, PPID, cmdline, cwd, start time, CPU/RSS memory) to reconstruct supervised child process trees and discover external processes in a workspace.
- `sysinfo` does **not** map open sockets to PIDs. For listening TCP/UDP ports, use **`listeners`** (lightweight cross-platform wrapper returning PID + local socket + protocol) with optional fallback to **`netstat2`** when full TCP connection state (`LISTEN`, `ESTABLISHED`, `TIME_WAIT`) is needed.
- On Linux, direct `/proc/<pid>/cwd` and `/proc/<pid>/fd` inspection can enrich workspace attribution with low overhead.

### 2.4 Durable Event Journal & Log Storage: SQLite WAL + Append-Only Log Files

- **Metadata, Graph, Policy Decisions & Event Index → SQLite (`rusqlite` with `bundled` feature, WAL mode):**
  - Single-writer `BEGIN IMMEDIATE` transactions give **strict serializability** for the graph concurrency problem (Section 5.3) with zero external DB setup.
  - Monotonic `seq INTEGER PRIMARY KEY AUTOINCREMENT` on `events` provides exact, resumable cursor semantics (`after_event`).
- **Process Output Streams → Append-Only Chunked Files on Disk:**
  - Storing gigabytes of verbose compiler/test output inside SQLite WAL pages degrades checkpoint performance and bloats database backups.
  - Instead, stream raw bytes into per-execution append-only log files (`logs/<exec_id>.stdout`, `.stderr`, `.pty`) alongside a lightweight binary/SQLite chunk index `(exec_id, stream, seq, byte_offset, byte_len, ts_ms)`.
  - This yields O(1) seek for historical range queries, zero-copy tailing, safe log retention/pruning without vacuuming the audit database, and optional line-level search.

### 2.5 Authorization Engine: Declarative TOML Rules + Optional `cedar-policy`

- **Layer 1 (Default — Ergonomic TOML Policy):** Human-readable `~/.config/deep-screen/policy.toml` and optional per-workspace `.deep-screen/policy.toml` (explicitly trusted by the human before loading) supporting `allow`, `deny`, and `ask` (HITL approval) rules over principal, command argv patterns, cwd prefix, interactive flag, and ownership (`self` vs. `other_agent` vs. `human`).
- **Layer 2 (Advanced — Embedded `cedar-policy`):** For power users and enterprise/multi-agent setups, support optional **Cedar** (`.cedar`) policies via the pure-Rust `cedar-policy` crate—sub-millisecond in-process evaluation, non-Turing-complete (guaranteed termination), formal ABAC/RBAC over `(Principal, Action, Resource, Context)`.
- **Decision Precedence:** Explicit `deny` > `ask` (HITL queue) > explicit `allow` > default `ask` (or configurable default `deny` for untrusted agent tokens).

### 2.6 MCP Integration: Official `rmcp` Crate (Streamable HTTP + Stdio)

- Use the official Rust MCP SDK **`rmcp`** (`features = ["server", "transport-streamable-http-server", "transport-io"]`).
- Mount `rmcp::transport::streamable_http_server::tower::StreamableHttpService` directly on the `axum 0.8` router at `/mcp`, leveraging its built-in loopback host validation and origin checks (DNS rebinding protection).
- Also provide `dscr mcp` (stdio transport) which connects to the running local daemon over Unix socket / loopback HTTP—so MCP clients that only speak stdio (Claude Desktop, Cursor, Antigravity, etc.) share the exact same persistent daemon state without spawning duplicate daemons.

### 2.7 Optional Built-In LLM Chat: `genai` Crate Over In-Process MCP

- Mirroring `Tools/tools/Temple8/crates/temple8-agent`, integrate the provider-neutral **`genai` (`0.7`)** Rust crate (supporting OpenAI, Anthropic, Gemini, Groq, DeepSeek, xAI, and local Ollama) inside a dedicated `dscr-chat` crate.
- **Zero extra integration:** `dscr-chat` reflects the exact tool catalog and `schemars` JSON schemas defined in `dscr-mcp` into `genai::chat::Tool` definitions and dispatches `ToolCall` invocations directly through `dscr-mcp`'s in-process handler.
- **Zero-config opt-in:** Provider availability is auto-detected from standard environment variables (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `GROQ_API_KEY`, `DEEPSEEK_API_KEY`, `XAI_API_KEY`, `OLLAMA_HOST`). If no credentials are configured, the chat surface stays unobtrusively dormant and zero outbound LLM requests are ever made.
- **Identical governance:** Each chat session receives a first-class `Principal` (`agent:dscr-chat:<session_id>`), so every command it proposes goes through the exact same `dscr-policy` evaluation, HITL approval queue, ownership rules, and immutable audit journal as external agents.

---

## 3. System Architecture & Data Flow

```text
┌─────────────────────────────────────────────────────────────────────────────┐
│                                  CLIENTS                                    │
│  ┌──────────────┐  ┌───────────────────┐  ┌──────────────┐  ┌────────────┐ │
│  │ AI Agents    │  │ AI Agents / Tools │  │ Human Dev    │  │ Human Dev  │ │
│  │ (MCP stdio   │  │ (REST + Cursor    │  │ (Browser UI  │  │ (dscr CLI) │ │
│  │  or /mcp)    │  │  Long-Poll / SSE) │  │  xterm.js)   │  │            │ │
│  └──────┬───────┘  └─────────┬─────────┘  └──────┬───────┘  └─────┬──────┘ │
└─────────┼────────────────────┼───────────────────┼────────────────┼────────┘
          │                    │                   │                │
          ▼                    ▼                   ▼                ▼
┌─────────────────────────────────────────────────────────────────────────────┐
│                   dscr Daemon (Single Native Rust Binary)                   │
│                                                                             │
│  ┌───────────────────────────────────────────────────────────────────────┐  │
│  │ Interface Layer (axum 0.8 + tower-http + rmcp + embedded dist-server/)│  │
│  │  • Static Web UI (include_bytes! via build.rs)                        │  │
│  │  • REST /api/v1/* + Cursor Long-Poll + SSE + WebSocket PTY Attach     │  │
│  │  • MCP Streamable HTTP (/mcp) + Unix Domain Socket IPC (SO_PEERCRED)  │  │
│  │  • Optional Built-In Chat (dscr-chat / genai ──▶ in-process dscr-mcp) │  │
│  └───────────────────────────────────┬───────────────────────────────────┘  │
│                                      ▼                                      │
│  ┌────────────────────┐    ┌─────────────────────┐    ┌──────────────────┐  │
│  │ Authorization &    │    │ Dynamic Execution   │    │ Environment      │  │
│  │ Policy Broker      │───▶│ Graph Scheduler     │◀──▶│ Introspector     │  │
│  │ (dscr-policy)      │    │ (dscr-graph)        │    │ (listeners +     │  │
│  │ • TOML + Cedar     │    │ • Tx graph mutations│    │  sysinfo)        │  │
│  │ • Principal tokens │    │ • Condition eval    │    │ • Port → PID map │  │
│  │ • HITL Approval Q  │    │ • Immediate eval on │    │ • Child trees    │  │
│  │ • Ownership rules  │    │   completed deps    │    │ • External procs │  │
│  └─────────┬──────────┘    └──────────┬──────────┘    └──────────────────┘  │
│            │                          │                                     │
│            │                          ▼                                     │
│            │               ┌─────────────────────┐                          │
│            │               │ Process Supervisor  │                          │
│            │               │ (dscr-supervisor)   │                          │
│            │               │ • tokio::process    │                          │
│            │               │ • portable-pty      │                          │
│            │               │ • setsid / killpg   │                          │
│            │               │ • Optional dscr-shim│                          │
│            │               └──────────┬──────────┘                          │
│            ▼                          ▼                                     │
│  ┌───────────────────────────────────────────────────────────────────────┐  │
│  │ Durable Storage & Event Bus (dscr-store)                              │  │
│  │  • SQLite (WAL, BEGIN IMMEDIATE): ops, execs, edges, approvals, events│  │
│  │  • Append-only log files: logs/<exec_id>.{stdout,stderr,pty}          │  │
│  │  • In-memory tokio::sync::broadcast wakeups for SSE & Long-Poll       │  │
│  └───────────────────────────────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────────────────────┘
```

### Alignment with Cognotik Tools Architecture

Following `Tools/docs/standards.md` and `Tools/docs/rust-wasm-pwa-cli-best-practices.md`:

- **Hosting Model:** Deep Screen is a **Flavor B (Rust-Hosted Studio)** tool without a WASM execution mode, because its core purpose is native OS process supervision and socket inspection.
- **Embedded Web UI:** Root-level Vite 6 + React 19 + TypeScript 5.8 + Tailwind v4 + `xterm.js` built into `dist-server/` (no Service Worker) and embedded directly into the `dscr` Rust binary via `build.rs` (`include_bytes!()`).
- **Portal Showcase (`tools.cognotik.com`):** Optionally ships a lightweight static **Read-Only Audit Bundle Viewer / Interactive Demo** (`dist/`) that lets visitors explore exported `.dscr-audit.json` operational histories and try a simulated execution graph in the browser, while automatically pairing with a local `dscr` daemon (`http://127.0.0.1:7890`) if running.

---

## 4. Cargo Workspace & Crate Topology

```text
Tools/tools/deep-screen/
├── Cargo.toml                        # Workspace root (edition 2021, resolver = "2")
├── build.rs                          # Embeds dist-server/ into dscr binary
├── package.json                      # Vite 6 + React 19 + TS 5.8 + Tailwind v4 + xterm.js
├── vite.config.ts                    # dist-server/ (embedded daemon UI) + optional dist/ (viewer)
├── tsconfig.json
├── theme.themecad.js                 # ThemeCAD OKLab/OKLCH palette (light + dark themes)
├── entry.json                        # Cognotik Tools portal manifest sidecar
├── logo.svg                          # 512x512 Deep Screen emblem
├── README.md                         # Developer README (install, CLI, MCP setup, architecture)
├── COGNOTIK.md                       # Portal overview for tools.cognotik.com
├── LICENSE                           # MIT OR Apache-2.0
├── idea.md                           # Original conceptual exploration
├── plan.md                           # This architecture & implementation plan
├── install.sh                        # Cross-platform installer for `dscr`
├── docs/
│   ├── model.md                      # Execution graph semantics, state machine & concurrency model
│   ├── format.md                     # REST/SSE/WS schemas, policy.toml, audit bundle & log format
│   ├── architecture.md               # Crate boundaries, supervisor lifecycle & shim design
│   ├── security.md                   # Threat model, token scoping, authorization vs. sandboxing
│   └── onboarding.md                 # Machine-readable quickstart & MCP tool reference for AI agents
├── crates/
│   ├── dscr-core/                    # Pure domain types: Principal, Operation, Execution, Edge, Event,
│   │                                 #   EnvironmentSnapshot, PolicyDecision, DTOs, error types
│   ├── dscr-store/                   # SQLite WAL persistence (rusqlite bundled), schema migrations,
│   │                                 #   atomic graph transactions, chunked append-only log files,
│   │                                 #   event bus wakeup notifications
│   ├── dscr-policy/                  # Declarative policy.toml loader + evaluator, ownership rules,
│   │                                 #   env secret redactor, optional `cedar-policy` backend,
│   │                                 #   HITL approval request lifecycle
│   ├── dscr-supervisor/              # OS process lifecycle: tokio::process + portable-pty, setsid/killpg,
│   │                                 #   PTY multiplex hub (multi-reader + exclusive writer lock),
│   │                                 #   listeners + sysinfo env introspector, optional dscr-shim
│   ├── dscr-graph/                   # Transactional dynamic DAG scheduler: mutation validation (cycle
│   │                                 #   detection), dependency evaluator, retry/cancel propagation,
│   │                                 #   concurrency limits & timeout watchdog
│   ├── dscr-mcp/                     # Official `rmcp` MCP server: tool definitions, resource providers
│   │                                 #   (environment, logs, graph), Streamable HTTP & stdio bridge
│   ├── dscr-chat/                    # Optional `genai` multi-provider chat runtime: env key discovery,
│   │                                 #   streaming tool-call loop directly over `dscr-mcp`, session persistence
│   └── dscr-cli/                     # Binary `dscr`: clap CLI, axum 0.8 HTTP/SSE/WS server, UDS IPC,
│                                     #   embedded UI router, daemon lifecycle & shim entrypoint
├── src/                              # React 19 + TS + Tailwind v4 + xterm.js Web UI
│   ├── main.tsx
│   ├── api/                          # Typed REST, SSE, Cursor Poll, and WebSocket PTY client
│   ├── components/
│   │   ├── TopBar.tsx                # Cognotik standard header + theme switcher + AboutModal
│   │   ├── EnvironmentView.tsx       # Active processes, listening ports, external vs supervised
│   │   ├── GraphView.tsx             # Interactive live DAG viewer & continuation editor
│   │   ├── TerminalView.tsx          # xterm.js PTY attach + ANSI streaming log viewer
│   │   ├── ApprovalQueue.tsx         # Pending HITL approvals with diff/policy explanation
│   │   ├── AuditTimeline.tsx         # Filterable immutable event & intent journal
│   │   ├── ChatPanel.tsx             # Optional `genai` chat sessions with inline tool & approval cards
│   │   └── QuickLaunch.tsx           # Human-first build/test launcher (presets + ad-hoc)
├── scripts/
│   └── check.mjs                     # Fail-at-end unified quality gate (Rust + Web + Clippy + Tests)
├── e2e/                              # @cognotik/e2e-demo-kit Playwright narrated demo suite
└── .github/workflows/
    ├── ci.yml                        # Linux/macOS/Windows cargo test + clippy + web build
    └── release.yml                   # Cross-compiled `dscr` binaries + checksums
```

### Core Rust Dependencies (Workspace)

| Purpose | Crate(s) | Notes |
| :--- | :--- | :--- |
| Async runtime | `tokio` (`full`), `tokio-util`, `tokio-stream` | Core event loop, `CancellationToken`, broadcast/mpsc channels |
| HTTP / SSE / WS | `axum` (`0.8`, `ws`), `tower-http` (`cors`, `trace`) | Serves API, `/mcp`, WebSocket PTY, and embedded static UI |
| MCP Server | `rmcp` (`server`, `transport-streamable-http-server`, `transport-io`), `schemars` | Official Rust MCP SDK |
| Built-in LLM Chat | `genai` (`0.7`) | Optional multi-provider LLM client (OpenAI, Anthropic, Gemini, Groq, DeepSeek, xAI, Ollama) |
| Storage | `rusqlite` (`bundled`) | Zero external libsqlite dependency; WAL mode |
| PTY & OS Process | `portable-pty`, `rustix` (Unix), `windows-sys` (Windows) | Cross-platform PTY + `setsid`/`killpg`/`pidfd`/Job Objects |
| Introspection | `sysinfo`, `listeners` | Process trees + PID-to-listening-port mapping |
| Policy | `toml`, `globset`, `regex`, optional `cedar-policy` | Fast TOML rules + optional Cedar ABAC/RBAC |
| CLI & Logging | `clap` (`derive`), `tracing`, `tracing-subscriber`, `serde`, `serde_json`, `ulid`, `chrono` | ULIDs for time-sortable execution/operation IDs |

---

## 5. Core Domain Model & Transactional State Machine

### 5.1 Primary Entities

1. **`Principal`** (Who is acting)
   - `id`: e.g. `human:andrew`, `agent:claude-code:sess_01J...`, `agent:antigravity:sess_01J...`, `cli:local`
   - `kind`: `Human | Agent | System`
   - `agent_platform`: optional string (`claude-code`, `cursor`, `antigravity`, `custom`)
   - `session_id`: optional opaque caller session identifier
   - `scopes`: capability list (`inspect`, `execute`, `signal_own`, `signal_any`, `approve`, `admin`)

2. **`Operation`** (A requested action & node in the dynamic graph — *mutable while pending*)
   - `id`: ULID (`op_01J...`)
   - `workspace`: canonical absolute path (e.g. `/home/andrew/code/my-app`)
   - `intent`: `{ summary: String, tags: Vec<String>, parent_conversation: Option<String> }`
   - `spec`: `{ command: Vec<String>, cwd: PathBuf, env_overrides: BTreeMap<String, String>, interactive: bool, timeout_ms: Option<u64>, max_retries: u32, pty_size: Option<(u16, u16)> }`
   - `created_by`: `PrincipalId`
   - `graph_id`: groups connected operations into a visualizable workspace graph
   - `state`: `Pending | AwaitingApproval | Ready | Running | Succeeded | Failed | Cancelled | Denied`
   - `revision`: monotonically increasing integer (`u64`) for optimistic concurrency control

3. **`DependencyEdge`** (Condition under which a downstream Operation becomes eligible)
   - `id`: ULID (`edge_01J...`)
   - `from_op_id` → `to_op_id`
   - `condition`: `OnSuccess | OnFailure | OnSettled | OnExitCode(i32) | OnCancelled`
   - `join_mode` (on `to_op_id`): `All` (AND — default) or `Any` (OR — e.g. "wait until either finishes")

4. **`Execution`** (One concrete OS process attempt for an Operation — *immutable once settled*)
   - `id`: ULID (`exec_01J...`)
   - `op_id`: foreign key to `Operation`
   - `attempt`: `1, 2, ...`
   - `pid`: `Option<u32>`, `pgid`: `Option<u32>`, `process_start_time`: `Option<u64>`
   - `state`: `Starting | Running | Succeeded | Failed | Killed | TimedOut | LostDuringRestart | OrphanedAlive`
   - `exit_code`: `Option<i32>`, `exit_signal`: `Option<String>`
   - `started_at`, `ended_at`
   - `terminated_by`: `Option<PrincipalId>`
   - `log_paths`: `{ stdout, stderr, pty }`
   - `observed_ports`: `Vec<ListeningPort>` (periodically sampled + on-demand)

5. **`ApprovalRequest`** (HITL authorization record)
   - `id`: ULID (`apr_01J...`)
   - `op_id`: target operation (or `action`: `Execute | Signal | Cancel | AttachWrite`)
   - `matched_rule`: policy rule ID & human-readable reason
   - `status`: `Pending | Approved | Rejected | Expired`
   - `decided_by`: `Option<PrincipalId>`, `decided_at`, `note`: `Option<String>`
   - `grant_scope`: `Once | Session | WorkspaceRule` (allows human to approve once or promote to a persistent rule)

6. **`Event`** (Immutable append-only operational journal entry)
   - `seq`: `INTEGER PRIMARY KEY AUTOINCREMENT` (global monotonic cursor)
   - `ts_ms`: Unix epoch milliseconds
   - `workspace`: canonical path (indexed for workspace-scoped polling)
   - `graph_id`, `op_id`, `exec_id`: nullable foreign keys
   - `actor`: `PrincipalId`
   - `kind`:
     - `operation.created`, `operation.mutated`, `operation.cancelled`, `operation.approved`, `operation.denied`
     - `dependency.added`, `dependency.removed`
     - `execution.started`, `execution.output` (coalesced chunk metadata), `execution.port_bound`, `execution.port_released`
     - `execution.succeeded`, `execution.failed`, `execution.timed_out`, `execution.signalled`, `execution.orphaned`
     - `pty.attached`, `pty.detached`, `pty.control_taken`
   - `payload_json`: structured JSON body

### 5.2 Operation Lifecycle State Machine

```text
                    ┌──────────────────┐
         submit     │                  │  policy = deny
     ──────────────▶│     Pending      ├──────────────────▶ [Denied]
                    │ (waiting on deps)│
                    └────────┬─────────┘
                             │ deps satisfied
                             ▼
                    ┌──────────────────┐  policy = ask
                    │ Policy Evaluate  ├──────────────────▶ [AwaitingApproval]
                    └────────┬─────────┘                      │          │
                             │ policy = allow         approve │          │ reject/expire
                             ▼                                ▼          ▼
                    ┌──────────────────┐◀─────────────────────┘      [Denied]
                    │      Ready       │
                    └────────┬─────────┘
                             │ supervisor spawns Execution
                             ▼
                    ┌──────────────────┐
                    │     Running      │───(cancel / kill)──▶ [Cancelled]
                    └────┬────────┬────┘
              exit == 0  │        │ exit != 0 / timeout
                         ▼        ▼
                   [Succeeded]  [Failed] ──(retries left)──▶ [Ready] (new Execution attempt)
```

*Note:* Any `Pending`, `AwaitingApproval`, or `Ready` operation can also transition to `Cancelled` (which cascades `Cancelled` to downstream `OnSuccess` dependents unless they have an `OnCancelled` / `OnSettled` edge).

### 5.3 Solving the Dynamic Graph Concurrency Problem

Consider the race from `idea.md`: Agent A starts `build`, Agent B attaches `test` (`on_success`), Agent C attaches `deploy` (`on_success`), and `build` finishes at the exact same millisecond.

**Invariant:** Every graph mutation (`create_op`, `add_edge`, `remove_edge`, `cancel_op`, `approve_op`) and every execution settlement (`record_execution_exit`) executes inside a **single serialized SQLite `BEGIN IMMEDIATE` transaction** in `dscr-graph`:

1. **Cycle Check:** `add_edge(u → v)` runs a fast DFS from `v` within the transaction; cycles are rejected with `409 Conflict (CycleDetected)`.
2. **Immediate Evaluation Against Recorded Outcome:** When `add_edge(from_op → to_op, cond)` commits:
   - If `from_op` is **already settled** (`Succeeded`, `Failed`, `Cancelled`, `Denied`), the transaction immediately evaluates `cond` against `from_op`'s recorded outcome.
   - If satisfied (and all/any other incoming edges of `to_op` are satisfied), `to_op` transitions to `Ready` (or `AwaitingApproval`) **in the exact same transaction**.
   - If unsatisfiable (e.g., attaching `OnSuccess` to an already `Failed` op, with `join_mode = All`), `to_op` is immediately marked `Cancelled` with reason `upstream_condition_impossible` (or rejected with `409` if caller sets `reject_if_impossible: true`).
3. **Exactly-Once Dispatch:** Only the transaction that transitions an Operation from `Pending`/`AwaitingApproval` → `Ready` emits an `operation.ready` event and hands the `op_id` to the supervisor dispatch queue. No follow-up operation can ever be missed or double-scheduled.
4. **Optimistic Concurrency:** Mutations may pass `expected_revision` so concurrent agents editing the same pending subgraph detect conflicts cleanly.

---

## 6. Storage Layer: SQLite WAL Journal + Chunked Log Store

### 6.1 Directory Layout

Default XDG-compliant data directory (overridable via `--data-dir` or `DEEP_SCREEN_DATA_DIR`):

```text
~/.local/share/deep-screen/
├── state.db                  # SQLite WAL database (metadata, graph, approvals, events)
├── state.db-wal
├── state.db-shm
├── daemon.sock               # Unix domain socket (0600 permissions) for CLI/stdio-MCP IPC
├── daemon.pid                # Lockfile + active port/PID metadata
├── auth.tokens.json          # Hashed (SHA-256) principal API tokens (0600 permissions)
└── logs/
    ├── exec_01J....stdout    # Raw append-only stdout byte stream
    ├── exec_01J....stderr    # Raw append-only stderr byte stream
    └── exec_01J....pty       # Raw append-only PTY byte stream (ANSI preserved)
```

### 6.2 Core SQLite Schema (Summary)

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

CREATE TABLE operations (
    id              TEXT PRIMARY KEY,
    graph_id        TEXT NOT NULL,
    workspace       TEXT NOT NULL,
    created_by      TEXT NOT NULL,
    intent_json     TEXT NOT NULL,
    spec_json       TEXT NOT NULL,
    join_mode       TEXT NOT NULL DEFAULT 'all', -- 'all' | 'any'
    state           TEXT NOT NULL,
    revision        INTEGER NOT NULL DEFAULT 1,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL
);

CREATE TABLE dependency_edges (
    id              TEXT PRIMARY KEY,
    from_op_id      TEXT NOT NULL REFERENCES operations(id),
    to_op_id        TEXT NOT NULL REFERENCES operations(id),
    condition       TEXT NOT NULL, -- 'on_success' | 'on_failure' | 'on_settled' | 'on_cancelled' | 'on_exit_code:N'
    created_at_ms   INTEGER NOT NULL,
    UNIQUE(from_op_id, to_op_id, condition)
);

CREATE TABLE executions (
    id              TEXT PRIMARY KEY,
    op_id           TEXT NOT NULL REFERENCES operations(id),
    attempt         INTEGER NOT NULL,
    pid             INTEGER,
    pgid            INTEGER,
    proc_start_time INTEGER,
    state           TEXT NOT NULL,
    exit_code       INTEGER,
    exit_signal     TEXT,
    terminated_by   TEXT,
    stdout_bytes    INTEGER NOT NULL DEFAULT 0,
    stderr_bytes    INTEGER NOT NULL DEFAULT 0,
    pty_bytes       INTEGER NOT NULL DEFAULT 0,
    started_at_ms   INTEGER NOT NULL,
    ended_at_ms     INTEGER
);

CREATE TABLE approvals (
    id              TEXT PRIMARY KEY,
    op_id           TEXT NOT NULL REFERENCES operations(id),
    action          TEXT NOT NULL,
    requested_by    TEXT NOT NULL,
    matched_rule    TEXT NOT NULL,
    reason          TEXT NOT NULL,
    status          TEXT NOT NULL, -- 'pending' | 'approved' | 'rejected' | 'expired'
    decided_by      TEXT,
    decided_at_ms   INTEGER,
    note            TEXT,
    created_at_ms   INTEGER NOT NULL
);

CREATE TABLE events (
    seq             INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_ms           INTEGER NOT NULL,
    workspace       TEXT NOT NULL,
    graph_id        TEXT,
    op_id           TEXT,
    exec_id         TEXT,
    actor           TEXT NOT NULL,
    kind            TEXT NOT NULL,
    payload_json    TEXT NOT NULL
);

CREATE INDEX idx_events_workspace_seq ON events(workspace, seq);
CREATE INDEX idx_events_op_seq ON events(op_id, seq);
CREATE INDEX idx_ops_workspace_state ON operations(workspace, state);
CREATE INDEX idx_execs_op ON executions(op_id, attempt);

-- Optional built-in `genai` chat sessions (Section 10)
CREATE TABLE chat_sessions (
    id              TEXT PRIMARY KEY,
    workspace       TEXT NOT NULL,
    title           TEXT NOT NULL,
    provider        TEXT NOT NULL,
    model           TEXT NOT NULL,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL
);

CREATE TABLE chat_messages (
    id              TEXT PRIMARY KEY,
    session_id      TEXT NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,
    seq             INTEGER NOT NULL,
    role            TEXT NOT NULL, -- 'system' | 'user' | 'assistant' | 'tool'
    content_json    TEXT NOT NULL,
    tool_calls_json TEXT,
    tool_call_id    TEXT,
    linked_op_id    TEXT,
    created_at_ms   INTEGER NOT NULL
);

CREATE INDEX idx_chat_messages_session_seq ON chat_messages(session_id, seq);
```

### 6.3 Retention & Export

- **Audit Records (`operations`, `executions`, `approvals`, `events`):** Retained indefinitely by default (lightweight kilobytes per execution), supporting full historical queries across weeks of agent sessions.
- **Raw Log Files (`logs/`):** Configurable retention policy (e.g., max total size `2 GiB` or age `30 days`, LRU eviction of oldest settled executions' raw log files while keeping a head+tail summary and full event metadata in SQLite).
- **Portable Audit Bundle Export:** `dscr export --workspace <path> --out audit.dscr-audit.json` packages the graph, executions, decisions, events, and bounded log excerpts into a single JSON file for bug reports, post-mortems, or viewing in the static Cognotik portal viewer.

---

## 7. Process Supervision, PTY Multiplexing & Environment Introspection

### 7.1 Dual-Mode Process Spawner (`dscr-supervisor`)

| Mode | Trigger | Stream Handling | Use Cases |
| :--- | :--- | :--- | :--- |
| **Piped** | `interactive: false` (default) | Separate `stdout` and `stderr` pipes via `tokio::process::Command`; UTF-8 lossy line/chunk framing | Builds (`cargo build`, `npm test`), linters, migrations, background dev servers |
| **PTY** | `interactive: true` | Single merged terminal stream via `portable-pty`; ANSI/VT100 preserved; `PtySize { rows, cols }` resize supported | Interactive CLIs, REPLs, TUI test runners, `ssh`, installers, human-takeover debugging |

**Process Tree & Signal Semantics:**
- Every process runs in a fresh process group (`setsid()` on Unix).
- **Graceful Termination (`stop` / `cancel`):** Send `SIGTERM` to the entire process group (`-pgid`), wait `grace_ms` (default `5000ms`), then escalate to `SIGKILL` to `-pgid`.
- **Direct Signal (`signal`):** Authorized callers can send `SIGINT`, `SIGTERM`, `SIGHUP`, `SIGUSR1`, `SIGUSR2`, or `SIGKILL` to either the lead PID or full process group.
- **No Shell Injection by Default:** Commands are submitted as explicit `argv: Vec<String>` (e.g. `["npm", "test"]`) and executed directly via `execvp`—never silently wrapped in `sh -c` unless the caller explicitly invokes a shell (which policy rules can scrutinize or gate with `ask`).

### 7.2 Multi-Client PTY Multiplexing & Human Takeover

Multiple clients (the originating agent, another observing agent, and a human in the Web UI or `dscr attach`) can **observe** the same live process simultaneously:

- Each live execution maintains a **ring buffer** (e.g., last 256 KiB of output) + file offset pointer + `tokio::sync::broadcast` channel.
- **Read-only attach** is available to any principal with `inspect` permission; on connect, the server replays recent history (from ring buffer / log file tail) and streams live chunks seamlessly.
- **Write (stdin/PTY input) arbitration:**
  - By default, the originating principal holds write access (if authorized).
  - A **human** can click **"Take Control"** in the Web UI (or run `dscr attach --take-control <exec_id>`), which atomically transfers the PTY write lock to the human, pauses agent stdin writes (returning `423 Locked` with `controlled_by: "human:..."`), and emits a `pty.control_taken` event so the agent knows a human intervened.
  - The human can release control back when done.

### 7.3 Environment Introspection (`inspect_environment`)

`inspect_environment(workspace, include_external: true)` aggregates live OS truth with Deep Screen's operational memory:

1. **Active Supervised Executions:** All `Running` / `Starting` executions for `workspace`, enriched with live child PIDs (`sysinfo`), CPU/RSS memory, and bound listening TCP/UDP ports (`listeners` matched against the execution's PID + descendant PIDs).
2. **Pending Graph & Intent:** All `Pending` / `AwaitingApproval` / `Ready` operations and their dependency edges—showing *what previous agents planned to happen next*.
3. **Recent Failures & Settled Runs:** Last N completed/failed executions with exit codes, durations, and log cursors.
4. **Externally Observed Processes (Clearly Labeled):** Processes whose `cwd` is under `workspace` or that hold listening ports in common dev ranges, **not** launched by Deep Screen. Returned under a separate `external_observed` array with `attribution: "unmanaged_os_process"` so agents never confuse external processes with Deep Screen-supervised ones.

---

## 8. Authorization, Policy Engine & Human-in-the-Loop Approvals

### 8.1 Core Principle: Authorization ≠ Sandboxing

Deep Screen decouples **who is allowed to request what command** from the AI agent platform itself. Instead of re-configuring allowlists in Claude Code, Cursor, Codex, and Antigravity separately—or trusting an agent framework's in-process confirmation dialog—all agents route execution through Deep Screen's single, auditable policy engine.

### 8.2 Policy Configuration (`policy.toml`)

Loaded from `~/.config/deep-screen/policy.toml` (global) and optionally merged with `<workspace>/.deep-screen/policy.toml` (only if the workspace path is listed in global `trusted_workspace_policies`, preventing untrusted repos from weakening policy!).

```toml
[defaults]
agent_execute = "ask"        # "allow" | "ask" | "deny"
human_execute = "allow"
agent_signal_own = "allow"
agent_signal_other = "ask"   # Agent B terminating Agent A's server requires human OK
human_signal_any = "allow"
approval_timeout_secs = 300

[[rules]]
id = "allow-read-only-git"
effect = "allow"
principals = ["agent:*"]
command_prefix = [["git", "status"], ["git", "diff"], ["git", "log"]]

[[rules]]
id = "allow-project-builds"
effect = "allow"
principals = ["agent:*"]
workspaces = ["/home/andrew/code/**"]
command_prefix = [["cargo", "test"], ["cargo", "check"], ["npm", "test"], ["npm", "run", "build"]]

[[rules]]
id = "ask-shell-invocations"
effect = "ask"
principals = ["agent:*"]
command_prefix = [["sh", "-c"], ["bash", "-c"], ["zsh", "-c"]]
reason = "Arbitrary shell invocation requires human review"

[[rules]]
id = "deny-destructive-fs"
effect = "deny"
principals = ["agent:*"]
command_regex = "^rm\\s+.*-rf\\s+(/|~|\\$HOME)"
reason = "Recursive root/home deletion is prohibited"
```

### 8.3 Optional Cedar Policy Backend (`--features cedar`)

When `policy.cedar` is present, `dscr-policy` evaluates Cedar policies over typed entities (`DeepScreen::Principal`, `DeepScreen::Operation`, `DeepScreen::Workspace`, `DeepScreen::Execution`) with rich context (`argv`, `cwd`, `interactive`, `is_owner`, `active_exec_count`). Cedar's non-Turing-complete semantics guarantee sub-millisecond, bounded evaluation.

### 8.4 Human-in-the-Loop (HITL) Approval Flow

When policy evaluates to `ask`:
1. The Operation enters `AwaitingApproval` and an `ApprovalRequest` record is created.
2. An `operation.awaiting_approval` event fires immediately—updating the Web UI Approval Queue badge, triggering an optional desktop notification, and unblocking any polling agent with the `approval_id`.
3. The human reviews the exact `argv`, `cwd`, `env_overrides`, `intent`, requesting `principal`, and `matched_rule` in the Web UI or via `dscr approve <id>` / `dscr deny <id>`.
4. The human can choose: **Approve Once**, **Approve for This Session**, or **Approve & Save Rule** (appending a scoped rule to `policy.toml`).
5. On approval, the transaction transitions the Operation to `Ready` and dispatches it immediately.

### 8.5 Secret Redaction

Before persisting `env_overrides` or returning environment metadata in audit logs/UI, `dscr-policy` automatically redacts values for keys matching configurable secret patterns (`*_KEY`, `*_TOKEN`, `*_SECRET`, `*_PASSWORD`, `AWS_*`, `GITHUB_TOKEN`, etc.), storing only `[REDACTED:sha256:<8chars>]` in the audit DB while passing the real value exclusively to the spawned child process's environment.

---

## 9. API Surface: REST, Cursor Polling, WebSocket PTY, MCP & CLI

### 9.1 REST, Cursor Long-Poll, SSE & WebSocket (`/api/v1/*`)

| Method & Endpoint | Purpose |
| :--- | :--- |
| `GET /api/v1/health` | Daemon status, version, uptime, active execution count |
| `GET /api/v1/environment?workspace=<path>&include_external=true` | **`inspect_environment`**: active supervised runs, bound ports, pending graph, recent failures, externally observed processes |
| `POST /api/v1/operations` | Submit a new Operation (with optional inline `on_success` / `on_failure` / `depends_on` continuations) |
| `GET /api/v1/operations` / `GET /api/v1/operations/:id` | List/inspect operations & their executions |
| `POST /api/v1/operations/:id/continuations` | Dynamically attach follow-up Operation(s) & DependencyEdge(s) to an existing op (transactionally safe even if already settled) |
| `DELETE /api/v1/operations/:id` | Cancel a pending or running operation (cascading per edge rules) |
| `POST /api/v1/operations/:id/retry` | Create a new Execution attempt for a failed/cancelled operation |
| `GET /api/v1/graphs/:graph_id` | Retrieve full DAG topology (nodes, edges, latest execution status) |
| `POST /api/v1/executions/:id/signal` | Send OS signal (`SIGINT`, `SIGTERM`, `SIGKILL`, etc.) subject to ownership policy |
| `POST /api/v1/executions/:id/input` | Send bytes to stdin/PTY (when not human-locked) |
| `GET /api/v1/executions/:id/logs?stream=stdout&offset=0&limit=65536` | Seekable historical log retrieval with byte cursor |
| `WS /api/v1/executions/:id/attach` | Bidirectional live PTY/log stream + resize (`{type:"resize",cols,rows}`) + human control takeover |
| `POST /api/v1/events/poll` | **Resumable cursor long-poll**: `{ after_event, workspace?, op_id?, timeout_ms, limit }` |
| `GET /api/v1/events/stream?after_event=N&workspace=...` | Server-Sent Events (SSE) live stream for Web UI & streaming clients |
| `GET /api/v1/approvals` / `POST /api/v1/approvals/:id/decide` | List pending HITL approvals; approve or reject |
| `POST /api/v1/policy/evaluate` | Dry-run policy check ("would this command be allowed?") |
| `GET /api/v1/chat/providers` | Discover configured `genai` providers & default models from daemon env vars |
| `GET / POST /api/v1/chat/sessions` | List or create persistent workspace chat sessions |
| `GET / DELETE /api/v1/chat/sessions/:id` | Fetch message history or delete a chat session |
| `POST /api/v1/chat/sessions/:id/messages` | Append user message and stream SSE response (`text_delta`, `tool_call`, `tool_result`, `approval_required`, `done`) |
| `POST /api/v1/chat/sessions/:id/cancel` | Cancel an in-flight streaming LLM / tool turn |
| `GET /api/v1/export?workspace=...` | Export portable `.dscr-audit.json` operational bundle |

### 9.2 MCP Server (`dscr-mcp` via `rmcp`)

Exposed over **Streamable HTTP** at `http://127.0.0.1:7890/mcp` and **stdio** via `dscr mcp` (which proxies to the running daemon over `daemon.sock`).

**MCP Tools:**
1. `inspect_environment` — Workspace situational awareness (active processes, bound ports, pending continuations, recent failures, external processes).
2. `submit_operation` — Submit a command with declared `intent`, `workspace`, `cwd`, `interactive`, `depends_on`, and optional inline `on_success` / `on_failure` continuations.
3. `attach_continuation` — Mutate an existing graph by attaching a follow-up operation (`on_success`, `on_failure`, `on_settled`, `on_exit_code`).
4. `poll_events` — Resumable cursor-based long-poll (`after_event`, `timeout_ms`, optional `workspace`/`op_id` filter).
5. `get_execution_logs` — Fetch bounded/paginated historical `stdout`, `stderr`, or `pty` output by byte offset or tail lines.
6. `signal_execution` — Send signal / stop / kill a supervised execution (subject to ownership & policy).
7. `send_input` — Write input to an interactive execution (fails cleanly if a human took control).
8. `cancel_operation` — Cancel a pending or running operation.
9. `get_graph` — Inspect the full execution graph (nodes, edges, intent, states).

**MCP Resources:**
- `deepscreen://environment/<encoded-workspace>` — Live environment snapshot JSON
- `deepscreen://execution/<exec_id>/logs` — Execution output stream
- `deepscreen://graph/<graph_id>` — Execution graph JSON

### 9.3 Native CLI (`dscr`)

```bash
dscr daemon start [--port 7890] [--open]   # Start daemon & optionally open Web UI
dscr daemon status | stop                  # Manage local daemon
dscr inspect [workspace]                   # Print active processes, ports, pending ops & recent failures
dscr run [--intent "..."] [-i] -- npm test # Submit & stream an execution (also works without AI)
dscr ps [--all]                            # List active / recent executions
dscr attach <exec_id> [--take-control]     # Attach local terminal to a live PTY or log stream
dscr logs <exec_id> [-f] [--stderr]        # Tail or dump historical logs
dscr graph <graph_id>                      # Render ASCII/JSON execution graph
dscr approve [approval_id]                 # Interactive HITL approval prompt
dscr cancel <op_id> | dscr kill <exec_id>  # Stop operations / executions
dscr token create --principal agent:claude # Mint scoped bearer token for an agent
dscr mcp                                   # Run MCP stdio bridge to the local daemon
dscr chat [--workspace .] [--model ...]    # Optional interactive CLI chat via genai + MCP tools
dscr export --out audit.dscr-audit.json    # Export portable audit bundle
```

---

## 10. Optional Built-In Chat Sessions (`genai` + In-Process MCP)

When the user already has LLM provider credentials in their environment (e.g. `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `GROQ_API_KEY`, `DEEPSEEK_API_KEY`, `XAI_API_KEY`, or `OLLAMA_HOST`), Deep Screen lets them open a chat session directly inside the Web UI (or `dscr chat`) and collaborate with an AI assistant that has immediate access to the daemon's MCP tools—**with zero external MCP client configuration.**

### 10.1 Provider Discovery & Graceful Degradation

`dscr-chat::discover_providers()` checks the daemon's environment at startup (and on demand via `GET /api/v1/chat/providers`):

| Provider | Environment Variable | Default Model |
| :--- | :--- | :--- |
| `openai` | `OPENAI_API_KEY` | `gpt-4o-mini` (user-selectable) |
| `anthropic` | `ANTHROPIC_API_KEY` | `claude-sonnet-4-5` (user-selectable) |
| `gemini` | `GEMINI_API_KEY` | `gemini-2.5-flash` (user-selectable) |
| `groq` | `GROQ_API_KEY` | `llama-3.3-70b-versatile` |
| `deepseek` | `DEEPSEEK_API_KEY` | `deepseek-chat` |
| `xai` | `XAI_API_KEY` | `grok-3-mini` |
| `ollama` | `OLLAMA_HOST` | `llama3.2` |

- **No keys present:** `GET /api/v1/chat/providers` returns all `configured: false`; the Web UI omits the Chat tab from primary focus (showing only a subtle setup hint in Settings/About) and makes zero outbound network calls.
- **Keys never leave the daemon:** Credentials are read strictly from the daemon's local process environment by `genai::Client`, never sent to the browser, never stored in SQLite, and never included in diagnostics exports.

### 10.2 Zero-Drift In-Process MCP Bridge

Instead of maintaining two separate tool stacks, `dscr-chat` reuses `dscr-mcp` directly:

1. **Schema Reflection:** `dscr-mcp` exposes its canonical tool registry (`Vec<McpToolSpec>` generated via `schemars`). `dscr-chat` converts those specs 1:1 into `genai::chat::Tool` definitions on every `ChatRequest`.
2. **Scoped Principal Identity:** Each chat session executes as `Principal { id: "agent:dscr-chat:<session_id>", kind: Agent, agent_platform: Some("deep-screen-chat"), session_id: Some(session_id) }`.
3. **Policy & Approval Parity:** Every `submit_operation`, `attach_continuation`, `signal_execution`, or `send_input` tool call runs through `dscr-policy` and `dscr-graph`. If a rule returns `ask`, the tool returns a structured `awaiting_approval` payload (with `approval_id`), and `dscr-chat` emits an `approval_required` SSE event so the UI renders an inline **Approve / Deny** card directly in the conversation thread.
4. **Workspace Grounding:** Starting a session automatically injects a fresh `inspect_environment(workspace)` summary into the system prompt so the assistant immediately sees running dev servers, occupied ports, pending continuations, and recent failures.
5. **Streaming Bounded Loop:** `dscr-chat` streams via `genai::Client::exec_chat_stream(...)`, forwarding `ChatStreamEvent::Chunk` and `ChatStreamEvent::ToolCallChunk` over SSE, executing tool calls up to a configurable `max_tool_turns` (default `12`), and supporting mid-turn cancellation via `CancellationToken`.
6. **Deep Provenance Linking:** Every `chat_messages` row that invokes an execution records `linked_op_id`, enabling one-click navigation between the Chat thread, the **Live Execution Graph**, and the **Terminal & Log Inspector**.

---

## 11. Rust-Hosted Web UI Specification

Built with **React 19 + TypeScript 5.8 + Vite 6 + Tailwind v4 + `xterm.js` + ThemeCAD** (`theme.themecad.js`), compiled to `dist-server/` and embedded inside the `dscr` binary.

### 11.1 Cognotik Standard Chrome
- **Top Navigation Bar (`<header class="topbar">`):** Deep Screen emblem + title, workspace selector dropdown, daemon connection/health pill, pending approval badge, ThemeCAD theme switcher (Light/Dark + `prefers-color-scheme`), Docs menu (linking to `docs/onboarding.md`, `docs/model.md`, `docs/format.md`), Cognotik Tools portal link (`https://tools.cognotik.com`), and standardized `<dialog>` **About Modal** (version, license, local-first statement, live log level, Copy Diagnostics button).

### 11.2 Six Primary Views (Five Core + Optional Chat)

1. **Environment Dashboard (`EnvironmentView`):**
   - Workspace-grouped cards showing **Active Supervised Executions** (command, intent, requesting agent/session badge, elapsed time, CPU/RAM, clickable `localhost:<port>` links, quick Stop/Attach buttons).
   - **Pending Continuations** panel ("what's queued to run next").
   - **Externally Observed Processes** collapsible section clearly tagged `Unmanaged OS Process`.
   - **Quick-Launch Bar:** Human-first command runner & saved workspace presets (e.g., detected `Makefile` targets / `package.json` scripts / `Cargo.toml` commands) so developers can build & test projects comfortably from the UI without AI.

2. **Live Execution Graph (`GraphView`):**
   - Interactive layered DAG visualization of `Operation` nodes and `DependencyEdge` transitions (`on_success` green, `on_failure` red, `on_settled` slate).
   - Nodes display state, intent summary, attempt count, and principal avatar.
   - Click any node to inspect attempts, attach a new follow-up command directly from the UI, retry, or cancel a pending branch.

3. **Terminal & Log Inspector (`TerminalView`):**
   - **Interactive (`interactive: true`):** Full `xterm.js` canvas with fit/resize addon, read-only observer mode by default, and a prominent **"Take Control" / "Release Control"** toggle that arbitrates PTY write ownership with live status indicator.
   - **Piped (`interactive: false`):** Virtualized ANSI-colored log viewer with separate `stdout` / `stderr` / `merged` tabs, search/filter, auto-follow toggle, and raw log download.

4. **Approval Queue & Policy Inspector (`ApprovalQueue`):**
   - Live inbox of `AwaitingApproval` requests showing requesting agent, declared intent, exact `argv`, `cwd`, redacted `env_overrides`, and the triggered policy rule.
   - One-click **Approve Once**, **Approve for Session**, **Approve & Add Rule**, or **Deny (with reason)**.
   - Built-in **Policy Dry-Run Tester** to verify how `policy.toml` / Cedar evaluates any hypothetical `(principal, command, cwd)`.

5. **Operational Audit Timeline (`AuditTimeline`):**
   - Filterable, reverse-chronological feed of the immutable `events` journal (filter by workspace, principal/agent session, event kind, or time range).
   - One-click **Export Audit Bundle (`.dscr-audit.json`)**.

6. **Built-In Agent Chat (`ChatPanel` — Optional, Auto-Enabled When Provider Keys Exist):**
   - Workspace-scoped multi-session chat drawer/tab powered by `dscr-chat` (`genai`) with provider & model selector populated from `GET /api/v1/chat/providers`.
   - Streams markdown responses alongside collapsible **MCP Tool Call / Result** cards (showing exact `argv`, exit status, and links straight into `GraphView` / `TerminalView`).
   - Renders inline **HITL Approval Cards** whenever a chat tool call hits an `ask` policy rule, letting the user approve or deny without leaving the conversation.
   - Completely hidden/dormant if no provider keys are configured in the daemon environment.

---

## 12. Security & Threat Model

1. **Loopback-Only by Default:** HTTP server binds strictly to `127.0.0.1:7890` (never `0.0.0.0` unless explicitly opted in with TLS/auth warning).
2. **DNS Rebinding & CSRF Protection:** Strict `Host` header validation (`localhost`, `127.0.0.1`, `[::1]`) and `Origin` header enforcement on both `/api/v1/*` and `/mcp` (using `rmcp`'s built-in protection + custom `tower` middleware).
3. **Principal Authentication:**
   - **Local CLI & stdio MCP (`daemon.sock`):** Verified via OS Unix domain socket permissions (`0600`) and peer credentials (`SO_PEERCRED` on Linux / `LOCAL_PEERCRED` on macOS) confirming same UID.
   - **HTTP Agents & REST Clients:** Scoped bearer tokens (`dscr_tok_...`), stored hashed (SHA-256) in `auth.tokens.json`, binding each request to a concrete `Principal` (e.g. `agent:claude-code`).
   - **Local Web UI:** Bootstrapped with a per-daemon CSRF/session cookie minted via `dscr daemon start --open` (or one-time login URL printed to terminal) so arbitrary browser tabs on other origins cannot invoke commands on `127.0.0.1:7890`.
4. **Untrusted Workspace Policy Guard:** `<workspace>/.deep-screen/policy.toml` is **ignored** unless the workspace directory is explicitly allowlisted in the user's global `~/.config/deep-screen/config.toml`—preventing a malicious git repo from granting agents unrestricted execution.
5. **No Implicit Shell Evaluation:** `argv` arrays are executed directly; shell metacharacters are not interpreted unless an explicit shell binary is requested and permitted by policy.
6. **LLM Privacy & Secret Boundary (`dscr-chat`):** Outbound LLM calls are strictly opt-in (triggered only when a user sends a chat message). Provider API keys stay inside the daemon process environment and are never returned to the browser. Policy secret redaction runs *before* tool results or environment snapshots are returned to the LLM so sensitive env vars are never sent to external model providers.

---

## 13. Testing, Quality Gates, Packaging & Cognotik Integration

### 13.1 Automated Test Suite

- **Unit & Property Tests (`cargo test`):**
  - `dscr-graph`: Cycle detection, concurrent post-completion continuation attachment (stress-tested across Tokio tasks racing `record_execution_exit` vs. `add_edge`), `All`/`Any` join modes, retry preservation of prior executions, cancellation cascades.
  - `dscr-policy`: TOML rule precedence (`deny > ask > allow`), glob/regex matching, ownership enforcement, secret redaction, Cedar backend parity.
  - `dscr-store`: SQLite WAL migrations, monotonic cursor pagination, chunked log file seek/read/retention.
  - `dscr-supervisor`: Piped stdout/stderr separation, `setsid`/`killpg` full process-tree teardown (verifying grandchild processes do not leak), `portable-pty` interactive I/O + resize + human takeover lock, `listeners` port detection on a test TCP listener.
  - `dscr-mcp`: Full JSON-RPC tool invocation & resource read tests over both Streamable HTTP and stdio.
  - `dscr-chat`: Provider env discovery tests, mock tool-call loop tests verifying 1:1 schema reflection from `dscr-mcp`, policy `ask` → inline approval pause/resume, secret redaction before LLM handoff, and session persistence.
- **Web UI Tests:** Vitest unit tests for graph layout/API client + TypeScript strict typecheck (`tsc --noEmit`).
- **E2E Narrated Demo Suite (`e2e/`):** Following `Tools/docs/e2e-demo-standard.md` (`@cognotik/e2e-demo-kit`), Playwright tests launching a real `dscr` daemon in an isolated temp data dir and demonstrating:
  1. Starting a dev server & inspecting environment + listening ports.
  2. Submitting a dynamic build → test → diagnostics graph and watching live transitions.
  3. Triggering an `ask` policy rule and approving it in the Web UI Approval Queue.
  4. Attaching to an interactive PTY in `xterm.js` and performing Human Takeover.

### 13.2 Unified Quality Gate (`scripts/check.mjs`)

Fail-at-end script running:
1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. `npm run typecheck && npm run lint && npm run build:server`
5. Smoke test of the compiled single binary (`dscr --version`, headless daemon health + `inspect_environment` + `run` roundtrip).

### 13.3 Distribution & Portal Integration

- **Single-Binary Releases:** GitHub Actions matrix (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`) + `install.sh` curl installer.
- **Cognotik Portal Sidecar (`entry.json`, `COGNOTIK.md`, `logo.svg`):** Registered under `Tools/tools/deep-screen/` with full `docs/` suite (`model.md`, `format.md`, `architecture.md`, `security.md`, `onboarding.md`).

---

## 14. Phased Implementation Roadmap

### Phase 1 — Core Engine, Storage & Piped Supervision (MVP Daemon)
- Scaffold Cargo workspace (`dscr-core`, `dscr-store`, `dscr-policy`, `dscr-supervisor`, `dscr-graph`, `dscr-cli`).
- Implement SQLite WAL schema, chunked append-only log files, and monotonic `events` journal.
- Implement piped process supervision (`tokio::process`, `setsid`/`killpg`, timeout watchdog) and startup reconciliation.
- Implement transactional `dscr-graph` (operations, executions, dependency edges, cycle checks, immediate post-completion evaluation).
- Implement `dscr-policy` TOML rules, secret redaction, and HITL approval queue.
- Expose REST API, cursor long-poll (`/api/v1/events/poll`), SSE, and core `dscr` CLI (`daemon`, `run`, `ps`, `logs`, `inspect`, `approve`, `cancel`).

### Phase 2 — Environment Introspection, PTY Multiplexing & MCP Server
- Add `listeners` + `sysinfo` environment introspector (`inspect_environment` with supervised vs. `external_observed` distinction and port mapping).
- Add `portable-pty` interactive execution mode, multi-client broadcast hub, WebSocket `/attach` endpoint, resize, and human takeover locking.
- Implement `dscr-mcp` using official `rmcp` crate (Streamable HTTP `/mcp` + `dscr mcp` stdio proxy).
- Add scoped bearer token management (`dscr token`) and Unix socket `SO_PEERCRED` auth.

### Phase 3 — Rust-Hosted Web UI, Built-In `genai` Chat & Developer Experience
- Build React 19 + TypeScript + Tailwind v4 + ThemeCAD Web UI (`EnvironmentView`, `GraphView`, `TerminalView` with `xterm.js`, `ApprovalQueue`, `AuditTimeline`, `QuickLaunch` with Makefile/package.json target discovery).
- Implement `dscr-chat` (`genai` `0.7`) with automatic env-var provider discovery, SQLite chat session persistence, in-process `dscr-mcp` tool dispatch, streaming SSE endpoint, `dscr chat` CLI, and `ChatPanel` with inline tool-call and HITL approval cards.
- Wire `build.rs` to embed `dist-server/` into `dscr` with zero external runtime assets.
- Add Cognotik standard TopBar, AboutModal, Docs menu, and `.dscr-audit.json` export.

### Phase 4 — Full Restart Survival (`dscr-shim`), Cedar Policy & Polish
- Implement optional per-execution `dscr-shim` sentinel + Linux cgroup v2 / `pidfd` integration so supervised processes survive daemon upgrades/restarts with zero dropped output.
- Add optional `--features cedar` (`cedar-policy`) backend for advanced ABAC/RBAC rules.
- Complete `docs/` suite (`model.md`, `format.md`, `architecture.md`, `security.md`, `onboarding.md`), `scripts/check.mjs`, GitHub Actions release pipeline, `install.sh`, and Playwright E2E narrated demo suite.
