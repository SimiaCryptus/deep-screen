# Deep Screen (`dscr`)

> Single-binary **Rust-hosted Web UI**, local process supervision daemon, transactional dynamic execution graph scheduler, authorization broker, immutable operational audit journal, MCP server, and optional built-in `genai` chat runtime.

## Features

- **Persistent Process Supervision (`dscr-supervisor`):** Piped (`tokio::process`) and interactive PTY (`portable-pty`) execution with `setsid`/`killpg` process-tree isolation, multi-client broadcast observation, and Human Takeover locking.
- **Transactional Dynamic Execution Graph (`dscr-graph`):** Submit operations with inline or dynamically attached `on_success`, `on_failure`, `on_settled`, `on_cancelled`, and `on_exit_code` edges. Serialized SQLite `BEGIN IMMEDIATE` transactions guarantee race-free evaluation even when attaching continuations milliseconds after completion.
- **Environment Introspection (`inspect_environment`):** Combines supervised operational provenance with live OS process trees (`sysinfo`) and listening TCP/UDP port mapping (`listeners`), clearly separating supervised processes from `unmanaged_os_process` external processes.
- **Independent Authorization & HITL Queue (`dscr-policy`):** Declarative `policy.toml` (`allow` / `ask` / `deny`), ownership semantics, secret redaction (`[REDACTED:sha256:...]`), and Web UI / CLI approval workflows (`dscr approve`).
- **MCP Server (`dscr-mcp`):** Streamable HTTP (`/mcp`) and stdio (`dscr mcp`) exposing 9 operational tools and environment resources.
- **Optional Built-In `genai` Chat (`dscr-chat`):** Automatically activates when standard provider env vars (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `GROQ_API_KEY`, `DEEPSEEK_API_KEY`, `XAI_API_KEY`, `OLLAMA_HOST`) are set, dispatching directly through `dscr-mcp` in-process under full policy and audit governance.

## Build & Run

```bash
# Build embedded Web UI
npm install
npm run build:server

# Build single native Rust binary with embedded UI
cargo build --release --bin dscr

# Start daemon + Web UI on http://127.0.0.1:7890
./target/release/dscr daemon start
```

## Documentation

- [docs/model.md](docs/model.md) — Execution graph semantics & concurrency model
- [docs/format.md](docs/format.md) — REST/SSE/WS/MCP schemas, `policy.toml`, and audit bundle format
- [docs/architecture.md](docs/architecture.md) — Crate boundaries & supervisor lifecycle
- [docs/security.md](docs/security.md) — Threat model, token scoping & LLM privacy boundary
- [docs/onboarding.md](docs/onboarding.md) — Machine-readable quickstart for AI agents
