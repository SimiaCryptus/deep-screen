# Deep Screen — Wire, Policy & Audit Bundle Formats

## Policy Configuration (`~/.config/deep-screen/policy.toml`)

```toml
[defaults]
agent_execute = "ask"
human_execute = "allow"
agent_signal_own = "allow"
agent_signal_other = "ask"
human_signal_any = "allow"
approval_timeout_secs = 300

[[rules]]
id = "allow-project-tests"
effect = "allow"
principals = ["agent:*"]
command_prefix = [["cargo", "test"], ["npm", "test"]]
```

## Audit Bundle (`dscr-audit/1`)

Exported via `GET /api/v1/export` or `dscr export --out audit.dscr-audit.json`. Contains `schema_version`, `exported_at_ms`, `workspace`, `operations`, `edges`, `executions`, `approvals`, and `events`.

## Wrappers Configuration (`~/.config/deep-screen/wrappers.toml`)

Deep Screen ships with built-in defaults for tracing (`strace`, `perf_trace`, `bpftrace`) and [Stanford SCS `jai`](https://github.com/stanford-scs/jai) sandboxing (`jai` casual, `jai_strict`, `jai_bare`). Override or extend them in `~/.config/deep-screen/wrappers.toml` (or via `/api/v1/wrappers`):

```toml
[[wrappers]]
id = "strace"
name = "strace"
description = "Trace system calls and signals via strace (-f -o <trace_file>)"
binary = "strace"
args = ["-f", "-o", "{trace_file}", "{extra_args}", "--", "{command}"]
mode = "wrap"
output_mode = "file"
enabled = true
allow_extra_args = true
supports_interactive = true

[[wrappers]]
id = "jai_strict"
name = "jai (strict)"
description = "Sandbox command via Stanford SCS jai in strict mode (unprivileged jai user, empty home)"
binary = "jai"
args = ["-m", "strict", "{extra_args}", "--", "{command}"]
mode = "wrap"
output_mode = "none"
enabled = true
allow_extra_args = true
supports_interactive = true
```

Supported template placeholders: `{trace_file}`, `{command}`, `{command_shell}`, `{extra_args}`, `{pid}` (attach mode), `{cwd}`, `{exec_id}`, `{op_id}`.

## Log & Trace Files

Raw process streams are stored in append-only files under `<data_dir>/logs/<exec_id>.{stdout,stderr,pty,trace}` and served via byte-offset pagination (`GET /api/v1/executions/:id/logs?stream=stdout&offset=0&limit=65536` or `GET /api/v1/executions/:id/trace`).
