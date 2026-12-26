# Deep Screen — Security & Threat Model

1. **Authorization ≠ Sandboxing:** Deep Screen enforces command authorization, ownership, and HITL approvals independently of any AI agent platform, while executing approved commands under ordinary OS user permissions.
2. **Loopback & DNS Rebinding Protection:** Binds to `127.0.0.1` by default and validates `Host` headers on mutating endpoints and `/mcp`.
3. **No Implicit Shell Evaluation:** Commands are passed as explicit `argv` vectors to `execvp`, avoiding shell-injection classes unless a shell is explicitly requested (which defaults to `ask`).
4. **Secret Redaction:** Environment keys matching `*_KEY`, `*_TOKEN`, `*_SECRET`, `*_PASSWORD`, `AWS_*`, etc. are hashed to `[REDACTED:sha256:<8hex>]` before persistence in SQLite or return to the UI / LLM.
5. **Opt-In LLM Privacy (`dscr-chat`):** No outbound LLM requests occur unless the user explicitly starts a chat session. Provider API keys remain strictly in the daemon environment and are never exposed to the browser.
6. **One-Time Password (OTP) Browser Auto-Login & Cookie Exchange:**
   - `dscr daemon start` prints a starting link containing a 256-bit CSPRNG one-time password (`http://127.0.0.1:7890/?otp=dscr_otp_...`).
   - Navigating to the link atomically consumes the OTP, mints a fresh `HttpOnly; SameSite=Strict` `dscr_human_session` cookie key, and redirects to `/` (stripping the OTP from the URL). Reusing the OTP fails, and bare `GET /` requests never receive a session cookie.
   - Interactive TTY CLI commands (`dscr approve`, `dscr run`) authenticate via `X-DSCR-Human-Token` written with `0600` permissions to `<data_dir>/daemon.human.token`, and `dscr approve` refuses non-TTY invocations by default.
7. **Scoped MCP Agent Keys (UI-Coined & Server Auto-Assigned):**
   - Root users can coin scoped agent keys in the Web UI (`POST /api/v1/tokens`) with optional standing preauthorization rules bound strictly to that agent principal, and revoke keys at any time (`DELETE /api/v1/tokens/{id}`).
   - New agents connecting to `POST /mcp` without a key are automatically assigned a fresh 256-bit key and unique principal (`agent:<hint>:auto_...`), returned via `Mcp-Session-Id`, `X-DSCR-Agent-Key`, and `_meta.dscr_agent_key`, so command approvals and isolation are enforced securely without spoofable identity headers.
   - `POST /mcp` never resolves to a human principal, and invalid or revoked keys return `401 Unauthorized`.
8. **Strict Command & Execution Isolation:**
   - Only the root human user and the executing agent (`op.created_by == principal.id`) can view, poll events for, read logs from, attach to, send input to, signal, cancel, retry, or attach continuations to an operation or execution.
   - All `/api/v1/*` endpoints (except `/api/v1/health` and `/api/v1/auth/*`) fail closed with `401 Unauthorized` when unauthenticated, and root-only endpoints (approvals, PTY control, token coining, policy management, export, built-in chat) reject agents with `403 Forbidden`.
