# Deep Screen — System Architecture

Deep Screen compiles into a single native Rust binary (`dscr`) organized into 8 workspace crates:

- `dscr-core`: Pure domain types, state machines, and request/response DTOs.
- `dscr-store`: SQLite WAL persistence, `BEGIN IMMEDIATE` transaction wrapper, broadcast event bus, and append-only chunked log files.
- `dscr-policy`: TOML rule evaluator, ownership checks, secret redaction, and optional Cedar feature hook.
- `dscr-supervisor`: Piped (`tokio::process`) + PTY (`portable-pty`) spawner, `setsid`/`killpg` teardown, multi-client output ring buffer, Human Takeover lock, startup reconciliation, and `listeners` + `sysinfo` environment introspector.
- `dscr-graph`: Transactional dynamic DAG scheduler and cursor long-poll coordinator.
- `dscr-mcp`: Canonical MCP tool/resource catalog serving Streamable HTTP (`/mcp`), stdio (`dscr mcp`), and in-process calls.
- `dscr-chat`: Optional `genai` multi-provider chat runtime dispatching directly into `dscr-mcp` in-process.
- `dscr-cli`: `clap` CLI, `axum 0.8` HTTP/SSE/WS server, and `build.rs` static embedding of `dist-server/`.
