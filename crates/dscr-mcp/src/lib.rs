use dscr_core::{
    AttachContinuationRequest, EdgeCondition, Intent, JoinMode, LogStream, LsofQuery,
    PollEventsRequest, Principal, PsQuery, RequestPreauthorizationRequest, SubmitOperationRequest,
    TopQuery, WrapperRequest,
};
use dscr_graph::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolSpec {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolCallOutcome {
    pub content: Value,
    pub is_error: bool,
    pub linked_op_id: Option<String>,
    pub approval_id: Option<String>,
}

/// Canonical tool definitions shared by MCP (HTTP/stdio) and `dscr-chat` (`genai`).
pub fn tool_specs() -> Vec<McpToolSpec> {
    vec![
        McpToolSpec {
            name: "inspect_environment".into(),
            description: "Inspect active supervised executions, listening ports, pending execution graph operations, pending approvals, recent failures, and externally observed OS processes in a workspace.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "workspace": { "type": "string", "description": "Canonical workspace directory path" },
                    "include_external": { "type": "boolean", "description": "Include unmanaged OS processes in workspace", "default": true }
                },
                "required": ["workspace"]
            }),
        },
        McpToolSpec {
            name: "submit_operation".into(),
            description: "Submit a command execution (with optional interactive PTY and inline on_success/on_failure continuations) subject to Deep Screen policy.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "array", "items": { "type": "string" }, "description": "Command argv array (no implicit shell)" },
                    "cwd": { "type": "string", "description": "Working directory" },
                    "workspace": { "type": "string", "description": "Workspace root path" },
                    "intent_summary": { "type": "string", "description": "Why this operation is being run" },
                    "interactive": { "type": "boolean", "default": false },
                    "timeout_ms": { "type": "integer" },
                    "max_retries": { "type": "integer", "default": 0 },
                    "graph_id": { "type": "string" },
                    "env_overrides": { "type": "object", "additionalProperties": { "type": "string" } },
                    "wrapper": {
                        "type": "object",
                        "description": "Optional single wrapper (shorthand for wrappers: [...])",
                        "properties": {
                            "id": { "type": "string", "description": "Configured wrapper id (e.g. strace, perf_trace, bpftrace, jai, jai_strict, jai_bare)" },
                            "args": { "type": "array", "items": { "type": "string" }, "description": "Optional extra wrapper arguments" }
                        },
                        "required": ["id"]
                    },
                    "wrappers": {
                        "type": "array",
                        "description": "Optional ordered list of non-exclusive wrappers applied outermost-to-innermost (e.g. [{\"id\":\"strace\"}, {\"id\":\"jai_strict\"}])",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "args": { "type": "array", "items": { "type": "string" } }
                            },
                            "required": ["id"]
                        }
                    },
                    "on_success_command": { "type": "array", "items": { "type": "string" } },
                    "on_failure_command": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["command"]
            }),
        },
        McpToolSpec {
            name: "attach_continuation".into(),
            description: "Attach a follow-up operation to an existing operation (transactionally evaluated even if the upstream operation already completed).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "from_op_id": { "type": "string" },
                    "condition": { "type": "string", "enum": ["on_success", "on_failure", "on_settled", "on_cancelled"] },
                    "command": { "type": "array", "items": { "type": "string" } },
                    "intent_summary": { "type": "string" },
                    "interactive": { "type": "boolean", "default": false }
                },
                "required": ["from_op_id", "condition", "command"]
            }),
        },
        McpToolSpec {
            name: "poll_events".into(),
            description: "Resumable cursor-based long-poll for operational events after a sequence number.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "after_event": { "type": "integer", "default": 0 },
                    "workspace": { "type": "string" },
                    "op_id": { "type": "string" },
                    "timeout_ms": { "type": "integer", "default": 5000 },
                    "limit": { "type": "integer", "default": 100 }
                }
            }),
        },
        McpToolSpec {
            name: "get_execution_logs".into(),
            description: "Read historical stdout, stderr, pty, or trace logs for an execution by byte offset or tail.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "exec_id": { "type": "string" },
                    "stream": { "type": "string", "enum": ["stdout", "stderr", "pty", "trace"], "default": "stdout" },
                    "offset": { "type": "integer" },
                    "tail_bytes": { "type": "integer", "default": 16384 },
                    "limit": { "type": "integer", "default": 32768 }
                },
                "required": ["exec_id"]
            }),
        },
        McpToolSpec {
            name: "list_wrappers".into(),
            description: "List configured execution tracing wrappers (such as strace, perf_trace, bpftrace) and whether each binary is available on this host.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
        },
        McpToolSpec {
            name: "get_execution_trace".into(),
            description: "Read captured wrapper trace output (strace, perf trace, bpftrace, etc.) for an execution separately from stdout/stderr.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "exec_id": { "type": "string" },
                    "offset": { "type": "integer" },
                    "tail_bytes": { "type": "integer", "default": 32768 },
                    "limit": { "type": "integer", "default": 65536 }
                },
                "required": ["exec_id"]
            }),
        },
        McpToolSpec {
            name: "signal_execution".into(),
            description: "Send an OS signal (SIGINT, SIGTERM, SIGKILL, SIGHUP) to a supervised execution, subject to ownership policy.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "exec_id": { "type": "string" },
                    "signal": { "type": "string", "default": "SIGTERM" }
                },
                "required": ["exec_id"]
            }),
        },
        McpToolSpec {
            name: "send_input".into(),
            description: "Write text/bytes to stdin or PTY of a running execution (blocked if a human has taken control).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "exec_id": { "type": "string" },
                    "input": { "type": "string" }
                },
                "required": ["exec_id", "input"]
            }),
        },
        McpToolSpec {
            name: "cancel_operation".into(),
            description: "Cancel a pending or running operation and cascade cancellation to dependent operations.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "op_id": { "type": "string" }
                },
                "required": ["op_id"]
            }),
        },
        McpToolSpec {
            name: "get_graph".into(),
            description: "Retrieve the full dynamic execution graph (operations, dependency edges, and execution attempts).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "graph_id": { "type": "string" }
                },
                "required": ["graph_id"]
            }),
        },
        McpToolSpec {
            name: "wait_for_operation".into(),
            description: "Wait until an operation settles (including waiting through human approval and process execution) or timeout elapses, returning final status, exit code, and optional stdout/stderr tail.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "op_id": { "type": "string", "description": "Operation ID to watch" },
                    "timeout_ms": { "type": "integer", "default": 60000, "description": "Max milliseconds to wait (capped at 300000)" },
                    "include_logs": { "type": "boolean", "default": true },
                    "max_log_bytes": { "type": "integer", "default": 16384 }
                },
                "required": ["op_id"]
            }),
        },
        McpToolSpec {
            name: "request_preauthorization".into(),
            description: "Request a standing preauthorization (allow) policy scoped to this agent principal and workspace. The policy remains pending and is NOT applied until explicitly approved by the root human user.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "workspace": { "type": "string", "description": "Workspace directory path for this preauthorization" },
                    "command_prefix": {
                        "type": "array",
                        "items": { "type": "array", "items": { "type": "string" } },
                        "description": "One or more argv command prefixes to preauthorize (e.g. [[\"cargo\", \"test\"], [\"cargo\", \"clippy\"]])"
                    },
                    "command_regex": { "type": "string", "description": "Optional regex matching allowed commands" },
                    "interactive": { "type": "boolean", "description": "Optional interactive PTY filter (omit for any)" },
                    "require_wrapper": { "type": "string", "description": "Optional sandboxing/tracing wrapper id (e.g. jai, jai_strict) to require for matching commands" },
                    "reason": { "type": "string", "description": "Why this preauthorization is needed" }
                },
                "required": ["reason"]
            }),
        },
        McpToolSpec {
            name: "list_preauthorization_requests".into(),
            description: "List preauthorization policy requests submitted by this agent and their approval status (pending, approved, rejected).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pending_only": { "type": "boolean", "default": false }
                }
            }),
        },
        McpToolSpec {
            name: "inspect_proc".into(),
            description: "Inspect detailed /proc/<pid> data (stat, status, io, limits, cgroup, fds, threads, and optional redacted environ for own supervised executions) correlated with Deep Screen executions. Agents may read unmanaged host processes (without environ) and their own supervised processes; other principals' managed processes are isolated.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pid": { "type": "integer", "description": "OS process ID" },
                    "include_env": { "type": "boolean", "default": false, "description": "Include secret-redacted process environment variables (humans or own supervised processes only)" }
                },
                "required": ["pid"]
            }),
        },
        McpToolSpec {
            name: "get_execution_pids".into(),
            description: "List all tracked PIDs (root, child, sidecar) observed for an execution, connecting executions to /proc, ps, top, and lsof.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "exec_id": { "type": "string" }
                },
                "required": ["exec_id"]
            }),
        },
        McpToolSpec {
            name: "ps".into(),
            description: "Query ps-style process summaries correlated with Deep Screen execution/operation attribution.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "workspace": { "type": "string" },
                    "exec_id": { "type": "string" },
                    "op_id": { "type": "string" },
                    "graph_id": { "type": "string" },
                    "pid": { "type": "integer" },
                    "state": { "type": "string" },
                    "search": { "type": "string" },
                    "supervised_only": { "type": "boolean", "default": false },
                    "sort": { "type": "string", "enum": ["pid", "cpu", "mem", "rss", "vsz", "io", "fds", "threads", "start_time", "name"] },
                    "order": { "type": "string", "enum": ["asc", "desc"] },
                    "limit": { "type": "integer", "default": 100 }
                }
            }),
        },
        McpToolSpec {
            name: "top".into(),
            description: "Run a top-like query returning host CPU/memory/load summary and top resource-consuming processes correlated with Deep Screen executions.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "sort_by": { "type": "string", "enum": ["cpu", "memory", "rss", "io", "fds", "threads"], "default": "cpu" },
                    "limit": { "type": "integer", "default": 25 },
                    "workspace": { "type": "string" },
                    "exec_id": { "type": "string" },
                    "supervised_only": { "type": "boolean", "default": false },
                    "sample_ms": { "type": "integer", "default": 150 }
                }
            }),
        },
        McpToolSpec {
            name: "lsof".into(),
            description: "Inspect open file descriptors, pipes, and TCP/UDP/Unix sockets (lsof-style) correlated with Deep Screen executions.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pid": { "type": "integer" },
                    "exec_id": { "type": "string" },
                    "op_id": { "type": "string" },
                    "workspace": { "type": "string" },
                    "kind": { "type": "string", "enum": ["file", "socket", "pipe", "anon_inode", "device", "other"] },
                    "path_contains": { "type": "string" },
                    "listening_only": { "type": "boolean", "default": false },
                    "supervised_only": { "type": "boolean", "default": false },
                    "limit": { "type": "integer", "default": 200 }
                }
            }),
        },
    ]
}

pub async fn invoke_tool(
    engine: &Arc<Engine>,
    principal: &Principal,
    name: &str,
    args: &Value,
) -> McpToolCallOutcome {
    match name {
        "inspect_environment" => {
            let ws = args
                .get("workspace")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    std::env::current_dir()
                        .unwrap_or_else(|_| PathBuf::from("."))
                        .to_string_lossy()
                        .into_owned()
                });
            let include_external = args
                .get("include_external")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            match engine.inspect_environment(principal, &ws, include_external) {
                Ok(snap) => McpToolCallOutcome {
                    content: serde_json::to_value(snap).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "submit_operation" => {
            let command: Vec<String> = args
                .get("command")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if command.is_empty() {
                return err_outcome("command must be a non-empty array of strings");
            }
            let cwd = args.get("cwd").and_then(Value::as_str).map(PathBuf::from);
            let workspace = args
                .get("workspace")
                .and_then(Value::as_str)
                .map(str::to_string);
            let intent_summary = args
                .get("intent_summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let interactive = args
                .get("interactive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let timeout_ms = args.get("timeout_ms").and_then(Value::as_u64);
            let max_retries = args.get("max_retries").and_then(Value::as_u64).unwrap_or(0) as u32;
            let graph_id = args
                .get("graph_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let env_overrides: BTreeMap<String, String> = args
                .get("env_overrides")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default();

            let wrappers = parse_wrappers_arg(args);
            let wrapper = wrappers.first().cloned();

            let on_success = args
                .get("on_success_command")
                .and_then(Value::as_array)
                .map(|arr| {
                    Box::new(SubmitOperationRequest {
                        command: arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect(),
                        cwd: cwd.clone(),
                        workspace: workspace.clone(),
                        env_overrides: BTreeMap::new(),
                        interactive: false,
                        timeout_ms,
                        max_retries: 0,
                        pty_size: None,
                        locks: vec![],
                        allocate_port_envs: vec![],
                        wrapper: None,
                        wrappers: vec![],
                        intent: Intent {
                            summary: format!("on_success continuation for {}", command.join(" ")),
                            ..Default::default()
                        },
                        graph_id: graph_id.clone(),
                        join_mode: JoinMode::All,
                        depends_on: vec![],
                        on_success: None,
                        on_failure: None,
                        reject_if_impossible: false,
                    })
                });
            let on_failure = args
                .get("on_failure_command")
                .and_then(Value::as_array)
                .map(|arr| {
                    Box::new(SubmitOperationRequest {
                        command: arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect(),
                        cwd: cwd.clone(),
                        workspace: workspace.clone(),
                        env_overrides: BTreeMap::new(),
                        interactive: false,
                        timeout_ms,
                        max_retries: 0,
                        pty_size: None,
                        locks: vec![],
                        allocate_port_envs: vec![],
                        wrapper: None,
                        wrappers: vec![],
                        intent: Intent {
                            summary: format!("on_failure continuation for {}", command.join(" ")),
                            ..Default::default()
                        },
                        graph_id: graph_id.clone(),
                        join_mode: JoinMode::All,
                        depends_on: vec![],
                        on_success: None,
                        on_failure: None,
                        reject_if_impossible: false,
                    })
                });

            let req = SubmitOperationRequest {
                command,
                cwd,
                workspace,
                env_overrides,
                interactive,
                timeout_ms,
                max_retries,
                pty_size: None,
                locks: vec![],
                allocate_port_envs: vec![],
                wrapper,
                wrappers,
                intent: Intent {
                    summary: intent_summary,
                    ..Default::default()
                },
                graph_id,
                join_mode: JoinMode::All,
                depends_on: vec![],
                on_success,
                on_failure,
                reject_if_impossible: false,
            };
            match engine.submit_operation(principal, req) {
                Ok(res) => {
                    let op_id = res.operation.id.clone();
                    let apr_id = res.approval.as_ref().map(|a| a.id.clone());
                    McpToolCallOutcome {
                        content: serde_json::to_value(res).unwrap_or(Value::Null),
                        is_error: false,
                        linked_op_id: Some(op_id),
                        approval_id: apr_id,
                    }
                }
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "attach_continuation" => {
            let from_op_id = match args.get("from_op_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("from_op_id is required"),
            };
            let cond_str = args
                .get("condition")
                .and_then(Value::as_str)
                .unwrap_or("on_success");
            let condition = match EdgeCondition::parse(cond_str) {
                Ok(c) => c,
                Err(e) => return err_outcome(e.to_string()),
            };
            let command: Vec<String> = args
                .get("command")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if command.is_empty() {
                return err_outcome("command is required");
            }
            let req = AttachContinuationRequest {
                condition,
                operation: SubmitOperationRequest {
                    command,
                    cwd: None,
                    workspace: None,
                    env_overrides: BTreeMap::new(),
                    interactive: args
                        .get("interactive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    timeout_ms: None,
                    max_retries: 0,
                    pty_size: None,
                    locks: vec![],
                    allocate_port_envs: vec![],
                    wrapper: parse_wrappers_arg(args).first().cloned(),
                    wrappers: parse_wrappers_arg(args),
                    intent: Intent {
                        summary: args
                            .get("intent_summary")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        ..Default::default()
                    },
                    graph_id: None,
                    join_mode: JoinMode::All,
                    depends_on: vec![],
                    on_success: None,
                    on_failure: None,
                    reject_if_impossible: false,
                },
                expected_revision: None,
                reject_if_impossible: false,
            };
            match engine.attach_continuation(principal, from_op_id, req) {
                Ok(res) => McpToolCallOutcome {
                    linked_op_id: Some(res.operation.id.clone()),
                    approval_id: res.approval.as_ref().map(|a| a.id.clone()),
                    content: serde_json::to_value(res).unwrap_or(Value::Null),
                    is_error: false,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "poll_events" => {
            let req = PollEventsRequest {
                after_event: args.get("after_event").and_then(Value::as_i64).unwrap_or(0),
                workspace: args
                    .get("workspace")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                op_id: args
                    .get("op_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                timeout_ms: args
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(5000),
                limit: args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize,
            };
            match engine.poll_events(principal, req).await {
                Ok(resp) => McpToolCallOutcome {
                    content: serde_json::to_value(resp).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "get_execution_logs" => {
            let exec_id = match args.get("exec_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("exec_id is required"),
            };
            if let Err(e) = engine.get_execution_for_principal(principal, exec_id) {
                return err_outcome(e.to_string());
            }
            let stream = LogStream::parse(
                args.get("stream")
                    .and_then(Value::as_str)
                    .unwrap_or("stdout"),
            );
            let res = if let Some(off) = args.get("offset").and_then(Value::as_u64) {
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(32768) as usize;
                engine.store.logs().read_range(exec_id, stream, off, limit)
            } else {
                let tail = args
                    .get("tail_bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(16384) as usize;
                engine.store.logs().read_tail(exec_id, stream, tail)
            };
            match res {
                Ok(chunk) => McpToolCallOutcome {
                    content: json!({
                        "exec_id": exec_id,
                        "stream": stream.as_str(),
                        "offset": chunk.offset,
                        "next_offset": chunk.next_offset,
                        "total_bytes": chunk.total_bytes,
                        "text": String::from_utf8_lossy(&chunk.data),
                    }),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "list_wrappers" => McpToolCallOutcome {
            content: json!({ "wrappers": engine.wrappers().list() }),
            is_error: false,
            linked_op_id: None,
            approval_id: None,
        },
        "get_execution_trace" => {
            let exec_id = match args.get("exec_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("exec_id is required"),
            };
            let (exec, _op) = match engine.get_execution_for_principal(principal, exec_id) {
                Ok(pair) => pair,
                Err(e) => return err_outcome(e.to_string()),
            };
            let res = if let Some(off) = args.get("offset").and_then(Value::as_u64) {
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(65536) as usize;
                engine
                    .store
                    .logs()
                    .read_range(exec_id, LogStream::Trace, off, limit)
            } else {
                let tail = args
                    .get("tail_bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(32768) as usize;
                engine
                    .store
                    .logs()
                    .read_tail(exec_id, LogStream::Trace, tail)
            };
            match res {
                Ok(chunk) => McpToolCallOutcome {
                    content: json!({
                        "exec_id": exec_id,
                        "op_id": exec.op_id,
                        "wrapper_id": exec.wrapper_id,
                        "has_trace": exec.wrapper_id.is_some() || chunk.total_bytes > 0,
                        "offset": chunk.offset,
                        "next_offset": chunk.next_offset,
                        "total_bytes": chunk.total_bytes,
                        "text": String::from_utf8_lossy(&chunk.data),
                    }),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "signal_execution" => {
            let exec_id = match args.get("exec_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("exec_id is required"),
            };
            let sig = args
                .get("signal")
                .and_then(Value::as_str)
                .unwrap_or("SIGTERM");
            match engine.signal_execution(principal, exec_id, sig) {
                Ok(()) => McpToolCallOutcome {
                    content: json!({ "ok": true, "exec_id": exec_id, "signal": sig }),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "send_input" => {
            let exec_id = match args.get("exec_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("exec_id is required"),
            };
            if let Err(e) = engine.get_execution_for_principal(principal, exec_id) {
                return err_outcome(e.to_string());
            }
            let input = args.get("input").and_then(Value::as_str).unwrap_or("");
            match engine
                .supervisor
                .write_input(
                    exec_id,
                    &principal.id,
                    principal.is_human(),
                    input.as_bytes().to_vec(),
                )
                .await
            {
                Ok(()) => McpToolCallOutcome {
                    content: json!({ "ok": true, "bytes_written": input.len() }),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "cancel_operation" => {
            let op_id = match args.get("op_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("op_id is required"),
            };
            match engine.cancel_operation(principal, op_id) {
                Ok(op) => McpToolCallOutcome {
                    content: serde_json::to_value(op).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: Some(op_id.to_string()),
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "get_graph" => {
            let graph_id = match args.get("graph_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("graph_id is required"),
            };
            match engine.get_graph_for_principal(principal, graph_id) {
                Ok(g) => McpToolCallOutcome {
                    content: serde_json::to_value(g).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "wait_for_operation" => {
            let op_id = match args.get("op_id").and_then(Value::as_str) {
                Some(s) => s,
                None => return err_outcome("op_id is required"),
            };
            if let Err(e) = engine.get_operation_for_principal(principal, op_id) {
                return err_outcome(e.to_string());
            }
            let timeout_ms = args
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(60_000)
                .min(300_000);
            let include_logs = args
                .get("include_logs")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let max_log_bytes = args
                .get("max_log_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(16_384) as usize;
            match wait_for_operation_settlement(
                engine,
                op_id,
                timeout_ms,
                include_logs,
                max_log_bytes,
                None,
            )
            .await
            {
                Ok(val) => McpToolCallOutcome {
                    content: val,
                    is_error: false,
                    linked_op_id: Some(op_id.to_string()),
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "request_preauthorization" => {
            let command_prefix: Vec<Vec<String>> = args
                .get("command_prefix")
                .and_then(Value::as_array)
                .map(|outer| {
                    outer
                        .iter()
                        .filter_map(Value::as_array)
                        .map(|inner| {
                            inner
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        })
                        .collect()
                })
                .unwrap_or_default();
            let req = RequestPreauthorizationRequest {
                workspace: args
                    .get("workspace")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                command_prefix,
                command_regex: args
                    .get("command_regex")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                interactive: args.get("interactive").and_then(Value::as_bool),
                require_wrapper: args
                    .get("require_wrapper")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                reason: args
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            };
            match engine.request_preauthorization(principal, req) {
                Ok(preq) => McpToolCallOutcome {
                    content: serde_json::to_value(preq).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "list_preauthorization_requests" => {
            let pending_only = args
                .get("pending_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match engine.store.list_policy_requests(pending_only) {
                Ok(list) => {
                    let filtered: Vec<_> = list
                        .into_iter()
                        .filter(|r| principal.can_access(&r.requested_by))
                        .collect();
                    McpToolCallOutcome {
                        content: json!({ "requests": filtered }),
                        is_error: false,
                        linked_op_id: None,
                        approval_id: None,
                    }
                }
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "inspect_proc" => {
            let Some(pid) = args.get("pid").and_then(Value::as_u64).map(|v| v as u32) else {
                return err_outcome("pid is required");
            };
            let include_env = args
                .get("include_env")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match engine.inspect_proc(principal, pid, include_env) {
                Ok(snap) => McpToolCallOutcome {
                    content: serde_json::to_value(snap).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "get_execution_pids" => {
            let Some(exec_id) = args.get("exec_id").and_then(Value::as_str) else {
                return err_outcome("exec_id is required");
            };
            match engine.get_execution_pids(principal, exec_id) {
                Ok(pids) => McpToolCallOutcome {
                    content: json!({ "exec_id": exec_id, "pids": pids }),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "ps" => {
            let q: PsQuery = serde_json::from_value(args.clone()).unwrap_or_default();
            match engine.query_ps(principal, &q) {
                Ok(resp) => McpToolCallOutcome {
                    content: serde_json::to_value(resp).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "top" => {
            let q: TopQuery = serde_json::from_value(args.clone()).unwrap_or_default();
            let eng = engine.clone();
            let p = principal.clone();
            match tokio::task::spawn_blocking(move || eng.query_top(&p, &q)).await {
                Ok(Ok(resp)) => McpToolCallOutcome {
                    content: serde_json::to_value(resp).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Ok(Err(e)) => err_outcome(e.to_string()),
                Err(e) => err_outcome(e.to_string()),
            }
        }
        "lsof" => {
            let q: LsofQuery = serde_json::from_value(args.clone()).unwrap_or_default();
            match engine.query_lsof(principal, &q) {
                Ok(resp) => McpToolCallOutcome {
                    content: serde_json::to_value(resp).unwrap_or(Value::Null),
                    is_error: false,
                    linked_op_id: None,
                    approval_id: None,
                },
                Err(e) => err_outcome(e.to_string()),
            }
        }
        other => err_outcome(format!("unknown MCP tool: {other}")),
    }
}

/// Race-free event-driven wait for an operation to reach a settled state (or timeout/cancel).
pub async fn wait_for_operation_settlement(
    engine: &Arc<Engine>,
    op_id: &str,
    timeout_ms: u64,
    include_logs: bool,
    max_log_bytes: usize,
    cancel: Option<&tokio_util::sync::CancellationToken>,
) -> dscr_core::DscrResult<Value> {
    let mut rx = engine.store.subscribe_events();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let mut timed_out = false;
    let mut cancelled = false;

    loop {
        let op = engine.store.get_operation(op_id)?;
        if op.state.is_settled() {
            break;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            timed_out = true;
            break;
        }
        if let Some(tok) = cancel {
            tokio::select! {
                _ = tok.cancelled() => {
                    cancelled = true;
                    break;
                }
                res = tokio::time::timeout(remaining, rx.recv()) => {
                    match res {
                        Ok(Ok(ev)) if ev.op_id.as_deref() == Some(op_id) => continue,
                        Ok(Ok(_)) => continue,
                        Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                        _ => {
                            timed_out = true;
                            break;
                        }
                    }
                }
            }
        } else {
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                    continue
                }
                _ => {
                    timed_out = true;
                    break;
                }
            }
        }
    }

    let op = engine.store.get_operation(op_id)?;
    let execs = engine.store.list_executions_for_op(op_id)?;
    let latest_exec = execs.last().cloned();
    let (stdout, stderr, pty, trace) = if include_logs {
        if let Some(ref ex) = latest_exec {
            let s_out = engine
                .store
                .logs()
                .read_tail(&ex.id, LogStream::Stdout, max_log_bytes)
                .map(|c| String::from_utf8_lossy(&c.data).into_owned())
                .unwrap_or_default();
            let s_err = engine
                .store
                .logs()
                .read_tail(&ex.id, LogStream::Stderr, max_log_bytes)
                .map(|c| String::from_utf8_lossy(&c.data).into_owned())
                .unwrap_or_default();
            let s_pty = engine
                .store
                .logs()
                .read_tail(&ex.id, LogStream::Pty, max_log_bytes)
                .map(|c| String::from_utf8_lossy(&c.data).into_owned())
                .unwrap_or_default();
            let s_trace = engine
                .store
                .logs()
                .read_tail(&ex.id, LogStream::Trace, max_log_bytes)
                .map(|c| String::from_utf8_lossy(&c.data).into_owned())
                .unwrap_or_default();
            (s_out, s_err, s_pty, s_trace)
        } else {
            (String::new(), String::new(), String::new(), String::new())
        }
    } else {
        (String::new(), String::new(), String::new(), String::new())
    };

    Ok(json!({
        "operation": op,
        "latest_execution": latest_exec,
        "stdout": stdout,
        "stderr": stderr,
        "pty": pty,
        "trace": trace,
        "timed_out": timed_out,
        "cancelled": cancelled,
    }))
}

fn parse_single_wrapper(val: &Value) -> Option<WrapperRequest> {
    if let Some(obj) = val.as_object() {
        let id = obj.get("id").and_then(Value::as_str)?.trim().to_string();
        if id.is_empty() {
            return None;
        }
        let extra_args = obj
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        return Some(WrapperRequest {
            id,
            args: extra_args,
        });
    }
    if let Some(id) = val.as_str() {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            return Some(WrapperRequest {
                id: trimmed.to_string(),
                args: vec![],
            });
        }
    }
    None
}

fn parse_wrappers_arg(args: &Value) -> Vec<WrapperRequest> {
    let mut out = Vec::new();
    if let Some(arr) = args.get("wrappers").and_then(Value::as_array) {
        for item in arr {
            if let Some(w) = parse_single_wrapper(item) {
                if !out.iter().any(|existing: &WrapperRequest| existing.id == w.id) {
                    out.push(w);
                }
            }
        }
    }
    if let Some(w_val) = args.get("wrapper") {
        if let Some(w) = parse_single_wrapper(w_val) {
            if !out.iter().any(|existing: &WrapperRequest| existing.id == w.id) {
                out.push(w);
            }
        }
    }
    out
}

fn err_outcome(msg: impl Into<String>) -> McpToolCallOutcome {
    McpToolCallOutcome {
        content: json!({ "error": msg.into() }),
        is_error: true,
        linked_op_id: None,
        approval_id: None,
    }
}

/// Handle a single MCP JSON-RPC 2.0 request (used by both Streamable HTTP `/mcp` and `dscr mcp` stdio).
pub async fn handle_jsonrpc(
    engine: &Arc<Engine>,
    principal: &Principal,
    req: Value,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(json!({}));

    // Notifications have no id and expect no response
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false }
            },
            "serverInfo": {
                "name": "deep-screen",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_specs() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let outcome = invoke_tool(engine, principal, name, &args).await;
            let text = serde_json::to_string_pretty(&outcome.content).unwrap_or_default();
            Ok(json!({
                "content": [{ "type": "text", "text": text }],
                "isError": outcome.is_error
            }))
        }
        "resources/list" => {
            let workspaces = engine.store.list_workspaces().unwrap_or_default();
            let resources: Vec<Value> = workspaces
                .into_iter()
                .map(|ws| {
                    json!({
                        "uri": format!("deepscreen://environment/{ws}"),
                        "name": format!("Environment: {ws}"),
                        "mimeType": "application/json"
                    })
                })
                .collect();
            Ok(json!({ "resources": resources }))
        }
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            if let Some(ws) = uri.strip_prefix("deepscreen://environment/") {
                match engine.inspect_environment(principal, ws, true) {
                    Ok(snap) => Ok(json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": serde_json::to_string_pretty(&snap).unwrap_or_default()
                        }]
                    })),
                    Err(e) => Err((-32000, e.to_string())),
                }
            } else {
                Err((-32602, format!("unsupported resource uri: {uri}")))
            }
        }
        other => Err((-32601, format!("method not found: {other}"))),
    };

    let resp = match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "result": res
        }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "error": { "code": code, "message": message }
        }),
    };
    Some(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dscr_policy::{PolicyConfig, PolicyEngine};
    use dscr_store::Store;

    #[tokio::test]
    async fn wait_for_operation_wakes_on_approval_and_returns_logs() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path()).unwrap());
        let policy = Arc::new(PolicyEngine::new(PolicyConfig::default(), None));
        let engine = Engine::new(store, policy);
        let agent = Principal::agent("dscr-chat", Some("s1".into()));
        let human = Principal::human("andrew");

        // Agent submits `echo auto-notified` -> defaults to `ask` (awaiting_approval)
        let out = invoke_tool(
            &engine,
            &agent,
            "submit_operation",
            &json!({
                "command": ["echo", "auto-notified"],
                "cwd": dir.path().to_string_lossy(),
                "workspace": dir.path().to_string_lossy(),
                "intent_summary": "test auto wake on approval"
            }),
        )
        .await;
        assert!(!out.is_error);
        let op_id = out.linked_op_id.expect("op_id");
        let apr_id = out.approval_id.expect("approval_id");

        // Spawn human approval 80ms later while waiter is already listening
        let eng2 = engine.clone();
        let apr2 = apr_id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            eng2.decide_approval(&human, &apr2, true, None, false, None)
                .unwrap();
        });

        let settled = wait_for_operation_settlement(&engine, &op_id, 5000, true, 4096, None)
            .await
            .unwrap();
        assert_eq!(settled["timed_out"], json!(false));
        assert_eq!(settled["operation"]["state"], json!("succeeded"));
        assert!(settled["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("auto-notified"));
    }
}
