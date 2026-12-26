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

## Log Files

Raw process streams are stored in append-only files under `<data_dir>/logs/<exec_id>.{stdout,stderr,pty}` and served via byte-offset pagination (`GET /api/v1/executions/:id/logs?stream=stdout&offset=0&limit=65536`).
