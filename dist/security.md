# Deep Screen — Security & Threat Model

1. **Authorization ≠ Sandboxing:** Deep Screen enforces command authorization, ownership, and HITL approvals independently of any AI agent platform, while executing approved commands under ordinary OS user permissions.
2. **Loopback & DNS Rebinding Protection:** Binds to `127.0.0.1` by default and validates `Host` headers on mutating endpoints and `/mcp`.
3. **No Implicit Shell Evaluation:** Commands are passed as explicit `argv` vectors to `execvp`, avoiding shell-injection classes unless a shell is explicitly requested (which defaults to `ask`).
4. **Secret Redaction:** Environment keys matching `*_KEY`, `*_TOKEN`, `*_SECRET`, `*_PASSWORD`, `AWS_*`, etc. are hashed to `[REDACTED:sha256:<8hex>]` before persistence in SQLite or return to the UI / LLM.
5. **Opt-In LLM Privacy (`dscr-chat`):** No outbound LLM requests occur unless the user explicitly starts a chat session. Provider API keys remain strictly in the daemon environment and are never exposed to the browser.
6. **Fail-Closed Agent/Human Boundary (Footgun Shield):**
   - `POST /mcp` **never** resolves to a human principal; unauthenticated requests default to `agent:mcp-unauthenticated` (subject to `agent_execute = "ask"`), and invalid `Bearer` tokens return `401 Unauthorized` instead of falling through.
   - Human-only HTTP actions (`/api/v1/approvals/{id}/decide`, `/api/v1/executions/{id}/control`) require either the per-daemon `HttpOnly; SameSite=Strict` `dscr_human_session` cookie (issued only on browser document navigations to the embedded Web UI) or `X-DSCR-Human-Token` (written with `0600` permissions to `<data_dir>/daemon.human.token` for interactive TTY CLI use).
   - `dscr approve` refuses non-TTY invocations by default so automated agent subshells cannot self-approve, and non-TTY `dscr run` defaults to `agent:cli-noninteractive`.
