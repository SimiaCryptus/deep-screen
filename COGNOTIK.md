# Deep Screen (`dscr`)

**Deep Screen** is a local persistent execution supervisor, dynamic execution graph scheduler, independent authorization broker, and operational audit service for environments shared by humans and AI agents.

## Why Deep Screen?

AI agents inherit a local workspace without inheriting its operational history. When one agent starts a dev server or leaves a process holding a port, the next agent—or human developer—has no idea why it is running or whether it is safe to stop.

Deep Screen solves this by sitting beneath all your agent platforms (via MCP and REST) and providing:

- **`inspect_environment` First:** Active supervised processes, bound listening ports, pending continuations, recent failures, and explicitly labeled unmanaged OS processes.
- **Dynamic Execution Graphs:** Attach `on_success`, `on_failure`, `on_settled`, and `on_cancelled` continuations at runtime—transactionally evaluated even if the upstream process already settled.
- **Decoupled Command Authorization & HITL Approvals:** One `policy.toml` ruleset across every agent platform, with a live Human-in-the-Loop approval queue and secret redaction.
- **Interactive PTY Multiplexing & Human Takeover:** Attach from the embedded `xterm.js` Web UI and take control of an agent-started interactive session at any time.
- **Optional Built-In `genai` Chat:** If LLM provider keys (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, etc.) are present in the daemon environment, open a chat session directly in the Web UI wired to Deep Screen's MCP tools with zero extra configuration.

## Quickstart

```bash
cargo build --release --bin dscr
./target/release/dscr daemon start --port 7890
# Open http://127.0.0.1:7890
```
