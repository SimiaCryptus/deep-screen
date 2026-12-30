# Deep Screen (`dscr`) — CLI, HTTP/SSE/WS & MCP Reference

## Global Flags

| Flag | Env Var | Default | Description |
| :--- | :--- | :--- | :--- |
| `--data-dir <PATH>` | `DEEP_SCREEN_DATA_DIR` | `~/.local/share/deep-screen` | SQLite DB (`state.db`) and chunked log directory (`logs/`) |
| `--policy <PATH>` | `DEEP_SCREEN_POLICY` | `~/.config/deep-screen/policy.toml` | Declarative TOML authorization policy |
| `--wrappers <PATH>` | `DEEP_SCREEN_WRAPPERS` | `~/.config/deep-screen/wrappers.toml` | Configurable tracing & sandboxing wrappers (`strace`, `perf_trace`, `bpftrace`, `jai`, `jai_strict`, `jai_bare` by default) |
| `--url <URL>` | `DEEP_SCREEN_URL` | `http://127.0.0.1:7890` | Daemon base URL for client subcommands |

## CLI Subcommands

```bash
dscr daemon start [--host 127.0.0.1] [--port 7890]   # Start HTTP/SSE/WS/MCP daemon & embedded Web UI
dscr daemon status                                   # Check daemon health JSON
dscr inspect [workspace] [--include-external=true]   # Environment snapshot (processes, ports, graph, failures)
dscr run [--intent "..."] [-i] [--timeout-ms N] [--wrapper <id>] [--wrapper-arg <arg>] -- <cmd...>
dscr wrappers                                        # List configured tracing wrappers and host availability
dscr ps [--all] [--sys] [--supervised-only]          # List active executions, operations, or ps-style OS summaries
dscr top [--sort-by cpu|memory|io|fds|threads]       # Run a top-like system & process resource query
dscr lsof [--pid PID] [--exec-id ID] [--kind ...]    # Inspect open files, pipes, and sockets (lsof-style)
dscr proc <pid> [--include-env]                      # Inspect detailed /proc/<pid> data with execution attribution
dscr logs <exec_id> [--stderr | --pty | --trace]     # Dump captured logs or trace for an execution
dscr graph <graph_id>                                # Print execution graph JSON
dscr approve <approval_id> [--deny] [--note "..."] [--save-rule]
dscr cancel <op_id>                                  # Cancel pending or running operation
dscr kill <exec_id> [--signal SIGTERM]               # Send OS signal to a supervised execution
dscr token --principal <name> [--session <id>]       # Mint scoped bearer token for an AI agent
dscr mcp [--agent <name>]                            # Run MCP JSON-RPC 2.0 server over stdio
dscr chat [--workspace <path>] [--model <name>]      # Interactive CLI chat via genai + in-process MCP
dscr export [--workspace <path>] [-o audit.json]     # Export portable .dscr-audit.json bundle
```

## REST, SSE, WebSocket & MCP Endpoints

| Method & Path | Description |
| :--- | :--- |
| `GET /api/v1/health` | Daemon status, version, active execution count, `chat_available` |
| `GET /api/v1/workspaces` | Known workspaces |
| `GET /api/v1/presets?workspace=...` | Auto-discovered `package.json`, `Cargo.toml`, and `Makefile` presets |
| `GET /api/v1/environment?workspace=...` | `inspect_environment` snapshot |
| `GET / POST /api/v1/operations` | List or submit operations (supports inline `on_success` / `on_failure`) |
| `GET / DELETE /api/v1/operations/:id` | Inspect or cancel an operation |
| `POST /api/v1/operations/:id/continuations` | Dynamically attach a follow-up operation |
| `POST /api/v1/operations/:id/retry` | Launch a new Execution attempt preserving prior attempts |
| `GET /api/v1/graphs/:id` | Full execution graph snapshot |
| `POST /api/v1/executions/:id/signal` | Send OS signal (`SIGTERM`, `SIGINT`, `SIGKILL`, `SIGHUP`) |
| `POST /api/v1/executions/:id/input` | Write stdin/PTY input |
| `POST /api/v1/executions/:id/control` | Human Takeover (`{"action":"take"}` / `{"action":"release"}`) |
| `GET /api/v1/executions/:id/logs` | Byte-offset or tail log retrieval (`stream=stdout\|stderr\|pty\|trace`) |
| `GET /api/v1/executions/:id/trace` | Dedicated trace retrieval (supports `offset`, `limit`, `tail_bytes`, `download=true`) |
| `GET /api/v1/executions/:id/pids` | Tracked PID tree (root, child, sidecar) for an execution |
| `GET /api/v1/executions/:id/proc` | `/proc` snapshots for all live tracked PIDs of an execution |
| `GET /api/v1/executions/:id/lsof` | Open files, pipes, and sockets for an execution's tracked PIDs |
| `GET /api/v1/proc/:pid` | Detailed `/proc/<pid>` data (stat, status, io, limits, cgroup, fds, threads, redacted env) with attribution |
| `GET /api/v1/ps` | `ps`-style process summaries filterable by `workspace`, `exec_id`, `op_id`, `supervised_only`, `sort` |
| `GET /api/v1/top` | `top`-like host CPU/memory/load summary + top-N processes (`sort_by`, `sample_ms`, `supervised_only`) |
| `GET /api/v1/lsof` | `lsof`-style open file descriptors & TCP/UDP/Unix sockets correlated with Deep Screen executions |
| `GET /api/v1/traces` | List executions with captured traces (filterable by `workspace`, `wrapper_id`) |
| `GET / POST /api/v1/wrappers` | List or configure tracing & sandboxing wrappers (defaults: `strace`, `perf_trace`, `bpftrace`, `jai`, `jai_strict`, `jai_bare`) |
| `GET / PUT / DELETE /api/v1/wrappers/:id` | Inspect, update, or remove a configured wrapper |
| `POST /api/v1/wrappers/reset` | Reset wrapper configuration to built-in defaults |
| `WS /api/v1/executions/:id/attach` | Bidirectional live PTY/log stream + terminal resize |
| `POST /api/v1/events/poll` | Resumable cursor long-poll (`after_event`, `timeout_ms`) |
| `GET /api/v1/events/stream` | Live Server-Sent Events (SSE) operational stream |
| `GET /api/v1/approvals` & `POST /api/v1/approvals/:id/decide` | HITL approval queue and decision endpoint |
| `POST /api/v1/policy/evaluate` | Dry-run policy evaluator |
| `GET /api/v1/chat/providers` & `/api/v1/chat/sessions*` | Optional `genai` chat sessions over in-process MCP |
| `POST /mcp` | MCP 2025-03-26 Streamable HTTP JSON-RPC 2.0 endpoint |
| `GET /api/v1/export` | Export portable `.dscr-audit.json` operational bundle |
