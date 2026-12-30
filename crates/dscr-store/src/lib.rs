pub mod logs;

use dscr_core::{
    new_id, now_ms, ApprovalRequest, ApprovalStatus, AuditBundle, AuthTokenRecord,
    ChatMessageRecord, ChatSession, DependencyEdge, DscrError, DscrResult, EdgeCondition, Event,
    Execution, ExecutionState, ExecutionSummary, GraphSnapshot, Intent, JoinMode, LogStream,
    Operation, OperationSpec, OperationState, PidAttribution, PolicyRequest, Principal,
    PrincipalKind, TrackedPidRecord,
};
use logs::LogStore;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokio::sync::broadcast;

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

CREATE TABLE IF NOT EXISTS operations (
    id              TEXT PRIMARY KEY,
    graph_id        TEXT NOT NULL,
    workspace       TEXT NOT NULL,
    created_by      TEXT NOT NULL,
    intent_json     TEXT NOT NULL,
    spec_json       TEXT NOT NULL,
    join_mode       TEXT NOT NULL DEFAULT 'all',
    state           TEXT NOT NULL,
    revision        INTEGER NOT NULL DEFAULT 1,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS dependency_edges (
    id              TEXT PRIMARY KEY,
    from_op_id      TEXT NOT NULL REFERENCES operations(id),
    to_op_id        TEXT NOT NULL REFERENCES operations(id),
    condition       TEXT NOT NULL,
    created_at_ms   INTEGER NOT NULL,
    UNIQUE(from_op_id, to_op_id, condition)
);

CREATE TABLE IF NOT EXISTS executions (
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
    wrapper_id      TEXT,
    wrapper_ids_json TEXT,
    trace_bytes     INTEGER NOT NULL DEFAULT 0,
    started_at_ms   INTEGER NOT NULL,
    ended_at_ms     INTEGER
);

CREATE TABLE IF NOT EXISTS approvals (
    id              TEXT PRIMARY KEY,
    op_id           TEXT NOT NULL REFERENCES operations(id),
    action          TEXT NOT NULL,
    requested_by    TEXT NOT NULL,
    matched_rule    TEXT NOT NULL,
    reason          TEXT NOT NULL,
    status          TEXT NOT NULL,
    decided_by      TEXT,
    decided_at_ms   INTEGER,
    note            TEXT,
    created_at_ms   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS policy_requests (
    id                  TEXT PRIMARY KEY,
    requested_by        TEXT NOT NULL,
    workspace           TEXT NOT NULL,
    command_prefix_json TEXT NOT NULL,
    command_regex       TEXT,
    interactive         INTEGER,
    require_wrapper     TEXT,
    reason              TEXT NOT NULL,
    status              TEXT NOT NULL,
    decided_by          TEXT,
    decided_at_ms       INTEGER,
    note                TEXT,
    applied_rule_id     TEXT,
    created_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS events (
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

CREATE TABLE IF NOT EXISTS auth_tokens (
    token_hash      TEXT PRIMARY KEY,
    id              TEXT,
    token_prefix    TEXT,
    principal_id    TEXT NOT NULL,
    kind            TEXT NOT NULL,
    agent_platform  TEXT,
    session_id      TEXT,
    label           TEXT,
    source          TEXT NOT NULL DEFAULT 'cli',
    scopes_json     TEXT NOT NULL,
    created_at_ms   INTEGER NOT NULL,
    revoked_at_ms   INTEGER
);

CREATE TABLE IF NOT EXISTS chat_sessions (
    id              TEXT PRIMARY KEY,
    workspace       TEXT NOT NULL,
    title           TEXT NOT NULL,
    provider        TEXT NOT NULL,
    model           TEXT NOT NULL,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS chat_messages (
    id              TEXT PRIMARY KEY,
    session_id      TEXT NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,
    seq             INTEGER NOT NULL,
    role            TEXT NOT NULL,
    content_json    TEXT NOT NULL,
    tool_calls_json TEXT,
    tool_call_id    TEXT,
    linked_op_id    TEXT,
    created_at_ms   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS execution_pids (
    exec_id         TEXT NOT NULL REFERENCES executions(id) ON DELETE CASCADE,
    op_id           TEXT NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    pid             INTEGER NOT NULL,
    ppid            INTEGER,
    role            TEXT NOT NULL,
    comm            TEXT NOT NULL DEFAULT '',
    proc_start_time INTEGER,
    first_seen_ms   INTEGER NOT NULL,
    last_seen_ms    INTEGER NOT NULL,
    alive           INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (exec_id, pid)
);

CREATE INDEX IF NOT EXISTS idx_events_workspace_seq ON events(workspace, seq);
CREATE INDEX IF NOT EXISTS idx_events_op_seq ON events(op_id, seq);
CREATE INDEX IF NOT EXISTS idx_ops_workspace_state ON operations(workspace, state);
CREATE INDEX IF NOT EXISTS idx_execs_op ON executions(op_id, attempt);
CREATE INDEX IF NOT EXISTS idx_chat_messages_session_seq ON chat_messages(session_id, seq);
CREATE INDEX IF NOT EXISTS idx_execution_pids_pid ON execution_pids(pid, last_seen_ms);
CREATE INDEX IF NOT EXISTS idx_execution_pids_op ON execution_pids(op_id);
"#;

pub struct Store {
    data_dir: PathBuf,
    conn: Mutex<Connection>,
    logs: LogStore,
    event_tx: broadcast::Sender<Event>,
}

impl Store {
    pub fn open(data_dir: impl AsRef<Path>) -> DscrResult<Self> {
        let data_dir = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(&data_dir)
            .map_err(|e| DscrError::Storage(format!("create data_dir: {e}")))?;
        let db_path = data_dir.join("state.db");
        let conn = Connection::open(&db_path)
            .map_err(|e| DscrError::Storage(format!("open sqlite {}: {e}", db_path.display())))?;
        conn.execute_batch(SCHEMA_SQL)
            .map_err(|e| DscrError::Storage(format!("init schema: {e}")))?;
        // Backward-compatible migrations for existing state.db files
        for alter in [
            "ALTER TABLE auth_tokens ADD COLUMN id TEXT",
            "ALTER TABLE auth_tokens ADD COLUMN token_prefix TEXT",
            "ALTER TABLE auth_tokens ADD COLUMN label TEXT",
            "ALTER TABLE auth_tokens ADD COLUMN source TEXT NOT NULL DEFAULT 'cli'",
            "ALTER TABLE auth_tokens ADD COLUMN revoked_at_ms INTEGER",
            "ALTER TABLE executions ADD COLUMN wrapper_id TEXT",
            "ALTER TABLE executions ADD COLUMN wrapper_ids_json TEXT",
            "ALTER TABLE executions ADD COLUMN trace_bytes INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE policy_requests ADD COLUMN require_wrapper TEXT",
        ] {
            let _ = conn.execute(alter, []);
        }
        let logs = LogStore::new(data_dir.join("logs"))?;
        let (event_tx, _) = broadcast::channel(2048);
        Ok(Self {
            data_dir,
            conn: Mutex::new(conn),
            logs,
            event_tx,
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn logs(&self) -> &LogStore {
        &self.logs
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Event> {
        self.event_tx.subscribe()
    }

    pub fn publish_events(&self, events: &[Event]) {
        for ev in events {
            let _ = self.event_tx.send(ev.clone());
        }
    }

    /// Run a serialized IMMEDIATE SQLite transaction. Any events returned in `emitted` are broadcast after commit.
    pub fn with_tx<F, R>(&self, f: F) -> DscrResult<R>
    where
        F: FnOnce(&rusqlite::Transaction<'_>, &mut Vec<Event>) -> DscrResult<R>,
    {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DscrError::Storage("db mutex poisoned".into()))?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| DscrError::Storage(format!("begin tx: {e}")))?;
        let mut emitted = Vec::new();
        let res = f(&tx, &mut emitted)?;
        tx.commit()
            .map_err(|e| DscrError::Storage(format!("commit tx: {e}")))?;
        drop(conn);
        self.publish_events(&emitted);
        Ok(res)
    }

    pub fn with_conn<F, R>(&self, f: F) -> DscrResult<R>
    where
        F: FnOnce(&Connection) -> DscrResult<R>,
    {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DscrError::Storage("db mutex poisoned".into()))?;
        f(&conn)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_event_tx(
        tx: &rusqlite::Transaction<'_>,
        emitted: &mut Vec<Event>,
        workspace: &str,
        graph_id: Option<&str>,
        op_id: Option<&str>,
        exec_id: Option<&str>,
        actor: &str,
        kind: &str,
        payload: Value,
    ) -> DscrResult<Event> {
        let ts_ms = now_ms();
        let payload_json = serde_json::to_string(&payload)
            .map_err(|e| DscrError::Storage(format!("serialize event: {e}")))?;
        tx.execute(
            "INSERT INTO events (ts_ms, workspace, graph_id, op_id, exec_id, actor, kind, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                ts_ms,
                workspace,
                graph_id,
                op_id,
                exec_id,
                actor,
                kind,
                payload_json
            ],
        )
        .map_err(|e| DscrError::Storage(format!("insert event: {e}")))?;
        let seq = tx.last_insert_rowid();
        let ev = Event {
            seq,
            ts_ms,
            workspace: workspace.to_string(),
            graph_id: graph_id.map(str::to_string),
            op_id: op_id.map(str::to_string),
            exec_id: exec_id.map(str::to_string),
            actor: actor.to_string(),
            kind: kind.to_string(),
            payload,
        };
        emitted.push(ev.clone());
        Ok(ev)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn emit_event(
        &self,
        workspace: &str,
        graph_id: Option<&str>,
        op_id: Option<&str>,
        exec_id: Option<&str>,
        actor: &str,
        kind: &str,
        payload: Value,
    ) -> DscrResult<Event> {
        self.with_tx(|tx, emitted| {
            Self::append_event_tx(
                tx, emitted, workspace, graph_id, op_id, exec_id, actor, kind, payload,
            )
        })
    }

    pub fn latest_event_seq(&self) -> DscrResult<i64> {
        self.with_conn(|conn| {
            conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))
                .map_err(|e| DscrError::Storage(format!("latest_event_seq: {e}")))
        })
    }

    pub fn query_events(
        &self,
        after_seq: i64,
        workspace: Option<&str>,
        op_id: Option<&str>,
        limit: usize,
    ) -> DscrResult<Vec<Event>> {
        self.with_conn(|conn| {
            let mut sql = String::from(
                "SELECT seq, ts_ms, workspace, graph_id, op_id, exec_id, actor, kind, payload_json
                 FROM events WHERE seq > ?1",
            );
            let mut idx = 2;
            if workspace.is_some() {
                sql.push_str(&format!(" AND workspace = ?{idx}"));
                idx += 1;
            }
            if op_id.is_some() {
                sql.push_str(&format!(" AND op_id = ?{idx}"));
                idx += 1;
            }
            sql.push_str(&format!(" ORDER BY seq ASC LIMIT ?{idx}"));

            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| DscrError::Storage(format!("prepare query_events: {e}")))?;

            let rows = match (workspace, op_id) {
                (Some(ws), Some(op)) => {
                    stmt.query_map(params![after_seq, ws, op, limit as i64], map_event)
                }
                (Some(ws), None) => stmt.query_map(params![after_seq, ws, limit as i64], map_event),
                (None, Some(op)) => stmt.query_map(params![after_seq, op, limit as i64], map_event),
                (None, None) => stmt.query_map(params![after_seq, limit as i64], map_event),
            }
            .map_err(|e| DscrError::Storage(format!("query_events: {e}")))?;

            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(format!("row event: {e}")))?);
            }
            Ok(out)
        })
    }

    pub fn get_operation(&self, op_id: &str) -> DscrResult<Operation> {
        self.with_conn(|conn| Self::get_operation_conn(conn, op_id))
    }

    pub fn get_operation_conn(conn: &Connection, op_id: &str) -> DscrResult<Operation> {
        conn.query_row(
            "SELECT id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms
             FROM operations WHERE id = ?1",
            params![op_id],
            map_operation,
        )
        .optional()
        .map_err(|e| DscrError::Storage(format!("get_operation: {e}")))?
        .ok_or_else(|| DscrError::NotFound(format!("operation {op_id}")))
    }

    pub fn list_operations(
        &self,
        workspace: Option<&str>,
        limit: usize,
    ) -> DscrResult<Vec<Operation>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            if let Some(ws) = workspace {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms
                         FROM operations WHERE workspace = ?1 ORDER BY created_at_ms DESC LIMIT ?2",
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                let rows = stmt
                    .query_map(params![ws, limit as i64], map_operation)
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                for r in rows {
                    out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
                }
            } else {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms
                         FROM operations ORDER BY created_at_ms DESC LIMIT ?1",
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                let rows = stmt
                    .query_map(params![limit as i64], map_operation)
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                for r in rows {
                    out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
                }
            }
            Ok(out)
        })
    }

    pub fn list_workspaces(&self) -> DscrResult<Vec<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare("SELECT DISTINCT workspace FROM operations ORDER BY workspace ASC")
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
            }
            Ok(out)
        })
    }

    pub fn get_execution(&self, exec_id: &str) -> DscrResult<Execution> {
        self.with_conn(|conn| Self::get_execution_conn(conn, exec_id))
    }

    pub fn get_execution_conn(conn: &Connection, exec_id: &str) -> DscrResult<Execution> {
        conn.query_row(
            "SELECT id, op_id, attempt, pid, pgid, proc_start_time, state, exit_code, exit_signal, terminated_by, stdout_bytes, stderr_bytes, pty_bytes, wrapper_id, wrapper_ids_json, trace_bytes, started_at_ms, ended_at_ms
             FROM executions WHERE id = ?1",
            params![exec_id],
            map_execution,
        )
        .optional()
        .map_err(|e| DscrError::Storage(format!("get_execution: {e}")))?
        .ok_or_else(|| DscrError::NotFound(format!("execution {exec_id}")))
    }

    pub fn list_executions_for_op(&self, op_id: &str) -> DscrResult<Vec<Execution>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, op_id, attempt, pid, pgid, proc_start_time, state, exit_code, exit_signal, terminated_by, stdout_bytes, stderr_bytes, pty_bytes, wrapper_id, wrapper_ids_json, trace_bytes, started_at_ms, ended_at_ms
                     FROM executions WHERE op_id = ?1 ORDER BY attempt ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map(params![op_id], map_execution)
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
            }
            Ok(out)
        })
    }

    pub fn list_active_executions(
        &self,
        workspace: Option<&str>,
    ) -> DscrResult<Vec<(Execution, Operation)>> {
        self.with_conn(|conn| {
            let sql = if workspace.is_some() {
                "SELECT e.id, e.op_id, e.attempt, e.pid, e.pgid, e.proc_start_time, e.state, e.exit_code, e.exit_signal, e.terminated_by, e.stdout_bytes, e.stderr_bytes, e.pty_bytes, e.wrapper_id, e.wrapper_ids_json, e.trace_bytes, e.started_at_ms, e.ended_at_ms,
                        o.id, o.graph_id, o.workspace, o.created_by, o.intent_json, o.spec_json, o.join_mode, o.state, o.revision, o.created_at_ms, o.updated_at_ms
                 FROM executions e JOIN operations o ON e.op_id = o.id
                 WHERE e.state IN ('starting', 'running', 'orphaned_alive') AND o.workspace = ?1
                 ORDER BY e.started_at_ms DESC"
            } else {
                "SELECT e.id, e.op_id, e.attempt, e.pid, e.pgid, e.proc_start_time, e.state, e.exit_code, e.exit_signal, e.terminated_by, e.stdout_bytes, e.stderr_bytes, e.pty_bytes, e.wrapper_id, e.wrapper_ids_json, e.trace_bytes, e.started_at_ms, e.ended_at_ms,
                        o.id, o.graph_id, o.workspace, o.created_by, o.intent_json, o.spec_json, o.join_mode, o.state, o.revision, o.created_at_ms, o.updated_at_ms
                 FROM executions e JOIN operations o ON e.op_id = o.id
                 WHERE e.state IN ('starting', 'running', 'orphaned_alive')
                 ORDER BY e.started_at_ms DESC"
            };
            let mut stmt = conn.prepare(sql).map_err(|e| DscrError::Storage(e.to_string()))?;
            let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(Execution, Operation)> {
                let exec = map_execution_offset(r, 0)?;
                let op = map_operation_offset(r, 18)?;
                Ok((exec, op))
            };
            let rows = if let Some(ws) = workspace {
                stmt.query_map(params![ws], mapper)
            } else {
                stmt.query_map([], mapper)
            }
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
            }
            Ok(out)
        })
    }

    pub fn list_recent_execution_summaries(
        &self,
        workspace: &str,
        failed_only: bool,
        limit: usize,
    ) -> DscrResult<Vec<ExecutionSummary>> {
        self.with_conn(|conn| {
            let state_clause = if failed_only {
                "e.state IN ('failed', 'killed', 'timed_out', 'lost_during_restart')"
            } else {
                "e.state IN ('succeeded', 'failed', 'killed', 'timed_out', 'lost_during_restart')"
            };
            let sql = format!(
                "SELECT e.id, e.op_id, o.graph_id, o.spec_json, o.intent_json, o.created_by, e.state, e.exit_code, e.started_at_ms, e.ended_at_ms, e.stdout_bytes, e.stderr_bytes, e.wrapper_id, e.wrapper_ids_json, e.trace_bytes
                 FROM executions e JOIN operations o ON e.op_id = o.id
                 WHERE o.workspace = ?1 AND {state_clause}
                 ORDER BY e.started_at_ms DESC LIMIT ?2"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map(params![workspace, limit as i64], |r| {
                    let spec_json: String = r.get(3)?;
                    let intent_json: String = r.get(4)?;
                    let spec: OperationSpec = serde_json::from_str(&spec_json).unwrap_or(OperationSpec {
                        command: vec![],
                        cwd: PathBuf::new(),
                        env_overrides: Default::default(),
                        interactive: false,
                        timeout_ms: None,
                        max_retries: 0,
                        pty_size: None,
                        locks: vec![],
                        allocate_port_envs: vec![],
                        wrapper: None,
                        wrappers: vec![],
                    });
                    let intent: Intent = serde_json::from_str(&intent_json).unwrap_or_default();
                    let state_str: String = r.get(6)?;
                    let wrapper_id: Option<String> = r.get(12)?;
                    let wrapper_ids_json: Option<String> = r.get(13)?;
                    let wrapper_ids = parse_wrapper_ids(wrapper_ids_json, wrapper_id.as_deref());
                    Ok(ExecutionSummary {
                        exec_id: r.get(0)?,
                        op_id: r.get(1)?,
                        graph_id: r.get(2)?,
                        command: spec.command,
                        intent_summary: intent.summary,
                        created_by: r.get(5)?,
                        state: ExecutionState::parse(&state_str),
                        exit_code: r.get(7)?,
                        started_at_ms: r.get(8)?,
                        ended_at_ms: r.get(9)?,
                        stdout_bytes: r.get::<_, i64>(10)? as u64,
                        stderr_bytes: r.get::<_, i64>(11)? as u64,
                        wrapper_id,
                        wrapper_ids,
                        trace_bytes: r.get::<_, i64>(14)? as u64,
                    })
                })
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
            }
            Ok(out)
        })
    }

    pub fn list_traces(
        &self,
        workspace: Option<&str>,
        wrapper_id: Option<&str>,
        limit: usize,
    ) -> DscrResult<Vec<ExecutionSummary>> {
        self.with_conn(|conn| {
            let mut sql = String::from(
                "SELECT e.id, e.op_id, o.graph_id, o.spec_json, o.intent_json, o.created_by, e.state, e.exit_code, e.started_at_ms, e.ended_at_ms, e.stdout_bytes, e.stderr_bytes, e.wrapper_id, e.wrapper_ids_json, e.trace_bytes
                 FROM executions e JOIN operations o ON e.op_id = o.id
                 WHERE (e.wrapper_id IS NOT NULL OR e.trace_bytes > 0)",
            );
            let mut idx = 1;
            if workspace.is_some() {
                sql.push_str(&format!(" AND o.workspace = ?{idx}"));
                idx += 1;
            }
            if wrapper_id.is_some() {
                sql.push_str(&format!(
                    " AND (e.wrapper_id = ?{idx} OR COALESCE(e.wrapper_ids_json, '') LIKE '%\"' || ?{idx} || '\"%')"
                ));
                idx += 1;
            }
            sql.push_str(&format!(" ORDER BY e.started_at_ms DESC LIMIT ?{idx}"));

            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ExecutionSummary> {
                let spec_json: String = r.get(3)?;
                let intent_json: String = r.get(4)?;
                let spec: OperationSpec =
                    serde_json::from_str(&spec_json).unwrap_or(OperationSpec {
                        command: vec![],
                        cwd: PathBuf::new(),
                        env_overrides: Default::default(),
                        interactive: false,
                        timeout_ms: None,
                        max_retries: 0,
                        pty_size: None,
                        locks: vec![],
                        allocate_port_envs: vec![],
                        wrapper: None,
                        wrappers: vec![],
                    });
                let intent: Intent = serde_json::from_str(&intent_json).unwrap_or_default();
                let state_str: String = r.get(6)?;
                let wrapper_id: Option<String> = r.get(12)?;
                let wrapper_ids_json: Option<String> = r.get(13)?;
                let wrapper_ids = parse_wrapper_ids(wrapper_ids_json, wrapper_id.as_deref());
                Ok(ExecutionSummary {
                    exec_id: r.get(0)?,
                    op_id: r.get(1)?,
                    graph_id: r.get(2)?,
                    command: spec.command,
                    intent_summary: intent.summary,
                    created_by: r.get(5)?,
                    state: ExecutionState::parse(&state_str),
                    exit_code: r.get(7)?,
                    started_at_ms: r.get(8)?,
                    ended_at_ms: r.get(9)?,
                    stdout_bytes: r.get::<_, i64>(10)? as u64,
                    stderr_bytes: r.get::<_, i64>(11)? as u64,
                    wrapper_id,
                    wrapper_ids,
                    trace_bytes: r.get::<_, i64>(14)? as u64,
                })
            };

            let rows = match (workspace, wrapper_id) {
                (Some(ws), Some(wid)) => stmt.query_map(params![ws, wid, limit as i64], mapper),
                (Some(ws), None) => stmt.query_map(params![ws, limit as i64], mapper),
                (None, Some(wid)) => stmt.query_map(params![wid, limit as i64], mapper),
                (None, None) => stmt.query_map(params![limit as i64], mapper),
            }
            .map_err(|e| DscrError::Storage(e.to_string()))?;

            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
            }
            Ok(out)
        })
    }

    pub fn update_execution_bytes(
        &self,
        exec_id: &str,
        stream: LogStream,
        total_bytes: u64,
    ) -> DscrResult<()> {
        let col = match stream {
            LogStream::Stdout => "stdout_bytes",
            LogStream::Stderr => "stderr_bytes",
            LogStream::Pty => "pty_bytes",
            LogStream::Trace => "trace_bytes",
        };
        let sql = format!("UPDATE executions SET {col} = ?1 WHERE id = ?2");
        self.with_conn(|conn| {
            conn.execute(&sql, params![total_bytes as i64, exec_id])
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(())
        })
    }

    pub fn get_graph(&self, graph_id: &str) -> DscrResult<GraphSnapshot> {
        self.with_conn(|conn| {
            let mut op_stmt = conn
                .prepare(
                    "SELECT id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms
                     FROM operations WHERE graph_id = ?1 ORDER BY created_at_ms ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let operations: Vec<Operation> = op_stmt
                .query_map(params![graph_id], map_operation)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<_, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            if operations.is_empty() {
                return Err(DscrError::NotFound(format!("graph {graph_id}")));
            }
            let mut edge_stmt = conn
                .prepare(
                    "SELECT e.id, e.from_op_id, e.to_op_id, e.condition, e.created_at_ms
                     FROM dependency_edges e
                     JOIN operations o ON e.from_op_id = o.id
                     WHERE o.graph_id = ?1",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let edges: Vec<DependencyEdge> = edge_stmt
                .query_map(params![graph_id], map_edge)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<_, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mut exec_stmt = conn
                .prepare(
                    "SELECT ex.id, ex.op_id, ex.attempt, ex.pid, ex.pgid, ex.proc_start_time, ex.state, ex.exit_code, ex.exit_signal, ex.terminated_by, ex.stdout_bytes, ex.stderr_bytes, ex.pty_bytes, ex.wrapper_id, ex.wrapper_ids_json, ex.trace_bytes, ex.started_at_ms, ex.ended_at_ms
                     FROM executions ex
                     JOIN operations o ON ex.op_id = o.id
                     WHERE o.graph_id = ?1 ORDER BY ex.started_at_ms ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let executions: Vec<Execution> = exec_stmt
                .query_map(params![graph_id], map_execution)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<_, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(GraphSnapshot {
                graph_id: graph_id.to_string(),
                operations,
                edges,
                executions,
            })
        })
    }

    pub fn list_ready_operations(&self) -> DscrResult<Vec<Operation>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms
                     FROM operations WHERE state = 'ready' ORDER BY created_at_ms ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let ops = stmt
                .query_map([], map_operation)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(ops)
        })
    }

    pub fn list_graph_ids_recent(
        &self,
        workspace: Option<&str>,
        limit: usize,
    ) -> DscrResult<Vec<String>> {
        self.with_conn(|conn| {
            if let Some(ws) = workspace {
                let mut stmt = conn
                    .prepare(
                        "SELECT graph_id FROM operations WHERE workspace = ?1
                         GROUP BY graph_id ORDER BY MAX(updated_at_ms) DESC LIMIT ?2",
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                let rows = stmt
                    .query_map(params![ws, limit as i64], |r| r.get(0))
                    .map_err(|e| DscrError::Storage(e.to_string()))?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                Ok(rows)
            } else {
                let mut stmt = conn
                    .prepare(
                        "SELECT graph_id FROM operations
                         GROUP BY graph_id ORDER BY MAX(updated_at_ms) DESC LIMIT ?1",
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                let rows = stmt
                    .query_map(params![limit as i64], |r| r.get(0))
                    .map_err(|e| DscrError::Storage(e.to_string()))?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                Ok(rows)
            }
        })
    }

    pub fn list_pending_ops_and_edges(
        &self,
        workspace: &str,
    ) -> DscrResult<(Vec<Operation>, Vec<DependencyEdge>)> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms
                     FROM operations WHERE workspace = ?1 AND state IN ('pending', 'awaiting_approval', 'ready')
                     ORDER BY created_at_ms ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let ops: Vec<Operation> = stmt
                .query_map(params![workspace], map_operation)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<_, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;

            let mut estmt = conn
                .prepare(
                    "SELECT e.id, e.from_op_id, e.to_op_id, e.condition, e.created_at_ms
                     FROM dependency_edges e
                     JOIN operations o ON e.to_op_id = o.id
                     WHERE o.workspace = ?1 AND o.state IN ('pending', 'awaiting_approval', 'ready')",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let edges: Vec<DependencyEdge> = estmt
                .query_map(params![workspace], map_edge)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<_, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok((ops, edges))
        })
    }

    pub fn list_approvals(&self, pending_only: bool) -> DscrResult<Vec<ApprovalRequest>> {
        self.with_conn(|conn| {
            let sql = if pending_only {
                "SELECT id, op_id, action, requested_by, matched_rule, reason, status, decided_by, decided_at_ms, note, created_at_ms
                 FROM approvals WHERE status = 'pending' ORDER BY created_at_ms ASC"
            } else {
                "SELECT id, op_id, action, requested_by, matched_rule, reason, status, decided_by, decided_at_ms, note, created_at_ms
                 FROM approvals ORDER BY created_at_ms DESC LIMIT 200"
            };
            let mut stmt = conn.prepare(sql).map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], map_approval)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(rows)
        })
    }

    pub fn get_approval(&self, id: &str) -> DscrResult<ApprovalRequest> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, op_id, action, requested_by, matched_rule, reason, status, decided_by, decided_at_ms, note, created_at_ms
                 FROM approvals WHERE id = ?1",
                params![id],
                map_approval,
            )
            .optional()
            .map_err(|e| DscrError::Storage(e.to_string()))?
            .ok_or_else(|| DscrError::NotFound(format!("approval {id}")))
        })
    }

    // --- Preauthorization Policy Requests ---

    pub fn list_policy_requests(&self, pending_only: bool) -> DscrResult<Vec<PolicyRequest>> {
        self.with_conn(|conn| {
            let sql = if pending_only {
                "SELECT id, requested_by, workspace, command_prefix_json, command_regex, interactive, require_wrapper, reason, status, decided_by, decided_at_ms, note, applied_rule_id, created_at_ms
                 FROM policy_requests WHERE status = 'pending' ORDER BY created_at_ms ASC"
            } else {
                "SELECT id, requested_by, workspace, command_prefix_json, command_regex, interactive, require_wrapper, reason, status, decided_by, decided_at_ms, note, applied_rule_id, created_at_ms
                 FROM policy_requests ORDER BY created_at_ms DESC LIMIT 200"
            };
            let mut stmt = conn.prepare(sql).map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], map_policy_request)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(rows)
        })
    }

    pub fn get_policy_request(&self, id: &str) -> DscrResult<PolicyRequest> {
        self.with_conn(|conn| Self::get_policy_request_conn(conn, id))
    }

    pub fn get_policy_request_conn(conn: &Connection, id: &str) -> DscrResult<PolicyRequest> {
        conn.query_row(
            "SELECT id, requested_by, workspace, command_prefix_json, command_regex, interactive, require_wrapper, reason, status, decided_by, decided_at_ms, note, applied_rule_id, created_at_ms
             FROM policy_requests WHERE id = ?1",
            params![id],
            map_policy_request,
        )
        .optional()
        .map_err(|e| DscrError::Storage(e.to_string()))?
        .ok_or_else(|| DscrError::NotFound(format!("policy request {id}")))
    }

    // --- Auth Tokens ---

    pub fn store_token(&self, raw_token: &str, principal: &Principal) -> DscrResult<()> {
        let _ = self.store_token_with_meta(raw_token, principal, None, "cli")?;
        Ok(())
    }

    pub fn store_token_with_meta(
        &self,
        raw_token: &str,
        principal: &Principal,
        label: Option<String>,
        source: &str,
    ) -> DscrResult<AuthTokenRecord> {
        let id = new_id("tok");
        let hash = hash_token(raw_token);
        let prefix_len = raw_token.len().min(16);
        let token_prefix = format!("{}…", &raw_token[..prefix_len]);
        let scopes_json = serde_json::to_string(&principal.scopes)
            .map_err(|e| DscrError::Storage(e.to_string()))?;
        let kind_str = match principal.kind {
            PrincipalKind::Human => "human",
            PrincipalKind::Agent => "agent",
            PrincipalKind::System => "system",
        };
        let created_at_ms = now_ms();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO auth_tokens (token_hash, id, token_prefix, principal_id, kind, agent_platform, session_id, label, source, scopes_json, created_at_ms, revoked_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL)",
                params![
                    hash,
                    id,
                    token_prefix,
                    principal.id,
                    kind_str,
                    principal.agent_platform,
                    principal.session_id,
                    label,
                    source,
                    scopes_json,
                    created_at_ms
                ],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(())
        })?;
        Ok(AuthTokenRecord {
            id,
            token_prefix,
            principal_id: principal.id.clone(),
            kind: principal.kind.clone(),
            agent_platform: principal.agent_platform.clone(),
            session_id: principal.session_id.clone(),
            label,
            source: source.to_string(),
            scopes: principal.scopes.clone(),
            created_at_ms,
            revoked_at_ms: None,
        })
    }

    pub fn lookup_token(&self, raw_token: &str) -> DscrResult<Option<Principal>> {
        let hash = hash_token(raw_token);
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT principal_id, kind, agent_platform, session_id, scopes_json
                 FROM auth_tokens
                 WHERE token_hash = ?1 AND revoked_at_ms IS NULL",
                params![hash],
                |r| {
                    let kind_str: String = r.get(1)?;
                    let kind = match kind_str.as_str() {
                        "human" => PrincipalKind::Human,
                        "system" => PrincipalKind::System,
                        _ => PrincipalKind::Agent,
                    };
                    let scopes_json: String = r.get(4)?;
                    let scopes: Vec<String> =
                        serde_json::from_str(&scopes_json).unwrap_or_default();
                    Ok(Principal {
                        id: r.get(0)?,
                        kind,
                        agent_platform: r.get(2)?,
                        session_id: r.get(3)?,
                        scopes,
                    })
                },
            )
            .optional()
            .map_err(|e| DscrError::Storage(e.to_string()))
        })
    }

    pub fn list_tokens(&self) -> DscrResult<Vec<AuthTokenRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT COALESCE(id, substr(token_hash, 1, 16)), COALESCE(token_prefix, 'dscr_tok_…'),
                            principal_id, kind, agent_platform, session_id, label,
                            COALESCE(source, 'cli'), scopes_json, created_at_ms, revoked_at_ms
                     FROM auth_tokens
                     ORDER BY created_at_ms DESC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| {
                    let kind_str: String = r.get(3)?;
                    let kind = match kind_str.as_str() {
                        "human" => PrincipalKind::Human,
                        "system" => PrincipalKind::System,
                        _ => PrincipalKind::Agent,
                    };
                    let scopes_json: String = r.get(8)?;
                    let scopes: Vec<String> = serde_json::from_str(&scopes_json).unwrap_or_default();
                    Ok(AuthTokenRecord {
                        id: r.get(0)?,
                        token_prefix: r.get(1)?,
                        principal_id: r.get(2)?,
                        kind,
                        agent_platform: r.get(4)?,
                        session_id: r.get(5)?,
                        label: r.get(6)?,
                        source: r.get(7)?,
                        scopes,
                        created_at_ms: r.get(9)?,
                        revoked_at_ms: r.get(10)?,
                    })
                })
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
            }
            Ok(out)
        })
    }

    pub fn revoke_token(&self, token_id: &str) -> DscrResult<bool> {
        let ts = now_ms();
        self.with_conn(|conn| {
            let changed = conn
                .execute(
                    "UPDATE auth_tokens SET revoked_at_ms = ?1
                     WHERE (id = ?2 OR substr(token_hash, 1, 16) = ?2) AND revoked_at_ms IS NULL",
                    params![ts, token_id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(changed > 0)
        })
    }

    // --- Chat Sessions ---

    pub fn create_chat_session(&self, session: &ChatSession) -> DscrResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO chat_sessions (id, workspace, title, provider, model, created_at_ms, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    session.id,
                    session.workspace,
                    session.title,
                    session.provider,
                    session.model,
                    session.created_at_ms,
                    session.updated_at_ms
                ],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(())
        })
    }

    pub fn list_chat_sessions(&self, workspace: Option<&str>) -> DscrResult<Vec<ChatSession>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            let map = |r: &rusqlite::Row<'_>| {
                Ok(ChatSession {
                    id: r.get(0)?,
                    workspace: r.get(1)?,
                    title: r.get(2)?,
                    provider: r.get(3)?,
                    model: r.get(4)?,
                    created_at_ms: r.get(5)?,
                    updated_at_ms: r.get(6)?,
                })
            };
            if let Some(ws) = workspace {
                let mut stmt = conn
                    .prepare("SELECT id, workspace, title, provider, model, created_at_ms, updated_at_ms FROM chat_sessions WHERE workspace = ?1 ORDER BY updated_at_ms DESC")
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                for r in stmt.query_map(params![ws], map).map_err(|e| DscrError::Storage(e.to_string()))? {
                    out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
                }
            } else {
                let mut stmt = conn
                    .prepare("SELECT id, workspace, title, provider, model, created_at_ms, updated_at_ms FROM chat_sessions ORDER BY updated_at_ms DESC")
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                for r in stmt.query_map([], map).map_err(|e| DscrError::Storage(e.to_string()))? {
                    out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
                }
            }
            Ok(out)
        })
    }

    pub fn get_chat_session(&self, id: &str) -> DscrResult<ChatSession> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, workspace, title, provider, model, created_at_ms, updated_at_ms FROM chat_sessions WHERE id = ?1",
                params![id],
                |r| {
                    Ok(ChatSession {
                        id: r.get(0)?,
                        workspace: r.get(1)?,
                        title: r.get(2)?,
                        provider: r.get(3)?,
                        model: r.get(4)?,
                        created_at_ms: r.get(5)?,
                        updated_at_ms: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(|e| DscrError::Storage(e.to_string()))?
            .ok_or_else(|| DscrError::NotFound(format!("chat session {id}")))
        })
    }

    pub fn delete_chat_session(&self, id: &str) -> DscrResult<()> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM chat_sessions WHERE id = ?1", params![id])
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(())
        })
    }

    pub fn append_chat_message(&self, msg: &ChatMessageRecord) -> DscrResult<()> {
        let content_json =
            serde_json::to_string(&msg.content).map_err(|e| DscrError::Storage(e.to_string()))?;
        let tc_json = msg
            .tool_calls
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| DscrError::Storage(e.to_string()))?;
        self.with_conn(|conn| {
            let max_seq: i64 = conn
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) FROM chat_messages WHERE session_id = ?1",
                    params![msg.session_id],
                    |r| r.get(0),
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let seq = if msg.seq > max_seq {
                msg.seq
            } else {
                max_seq + 1
            };
            conn.execute(
                "INSERT INTO chat_messages (id, session_id, seq, role, content_json, tool_calls_json, tool_call_id, linked_op_id, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    msg.id,
                    msg.session_id,
                    seq,
                    msg.role,
                    content_json,
                    tc_json,
                    msg.tool_call_id,
                    msg.linked_op_id,
                    msg.created_at_ms
                ],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            conn.execute(
                "UPDATE chat_sessions SET updated_at_ms = ?1 WHERE id = ?2",
                params![msg.created_at_ms, msg.session_id],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(())
        })
    }

    pub fn list_chat_messages(&self, session_id: &str) -> DscrResult<Vec<ChatMessageRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, session_id, seq, role, content_json, tool_calls_json, tool_call_id, linked_op_id, created_at_ms
                     FROM chat_messages WHERE session_id = ?1 ORDER BY seq ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map(params![session_id], |r| {
                    let content_str: String = r.get(4)?;
                    let tc_str: Option<String> = r.get(5)?;
                    Ok(ChatMessageRecord {
                        id: r.get(0)?,
                        session_id: r.get(1)?,
                        seq: r.get(2)?,
                        role: r.get(3)?,
                        content: serde_json::from_str(&content_str).unwrap_or(Value::Null),
                        tool_calls: tc_str.and_then(|s| serde_json::from_str(&s).ok()),
                        tool_call_id: r.get(6)?,
                        linked_op_id: r.get(7)?,
                        created_at_ms: r.get(8)?,
                    })
                })
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| DscrError::Storage(e.to_string()))?);
            }
            Ok(out)
        })
    }

    // --- Tracked Execution PIDs ---

    pub fn upsert_execution_pid(&self, rec: &TrackedPidRecord) -> DscrResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO execution_pids (exec_id, op_id, pid, ppid, role, comm, proc_start_time, first_seen_ms, last_seen_ms, alive)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(exec_id, pid) DO UPDATE SET
                   ppid = COALESCE(excluded.ppid, execution_pids.ppid),
                   comm = CASE WHEN excluded.comm != '' THEN excluded.comm ELSE execution_pids.comm END,
                   proc_start_time = COALESCE(excluded.proc_start_time, execution_pids.proc_start_time),
                   last_seen_ms = MAX(execution_pids.last_seen_ms, excluded.last_seen_ms),
                   alive = excluded.alive",
                params![
                    rec.exec_id,
                    rec.op_id,
                    rec.pid as i64,
                    rec.ppid.map(|v| v as i64),
                    rec.role,
                    rec.comm,
                    rec.proc_start_time.map(|v| v as i64),
                    rec.first_seen_ms,
                    rec.last_seen_ms,
                    if rec.alive { 1i64 } else { 0i64 },
                ],
            )
            .map_err(|e| DscrError::Storage(format!("upsert_execution_pid: {e}")))?;
            Ok(())
        })
    }

    pub fn mark_execution_pids_dead(
        &self,
        exec_id: &str,
        still_alive_pids: &[u32],
        ts_ms: i64,
    ) -> DscrResult<()> {
        self.with_conn(|conn| {
            if still_alive_pids.is_empty() {
                conn.execute(
                    "UPDATE execution_pids SET alive = 0, last_seen_ms = MAX(last_seen_ms, ?1) WHERE exec_id = ?2 AND alive = 1",
                    params![ts_ms, exec_id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            } else {
                let mut stmt = conn
                    .prepare("SELECT pid FROM execution_pids WHERE exec_id = ?1 AND alive = 1")
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                let current: Vec<u32> = stmt
                    .query_map(params![exec_id], |r| r.get::<_, i64>(0).map(|v| v as u32))
                    .map_err(|e| DscrError::Storage(e.to_string()))?
                    .collect::<Result<_, _>>()
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                drop(stmt);
                for pid in current {
                    if !still_alive_pids.contains(&pid) {
                        conn.execute(
                            "UPDATE execution_pids SET alive = 0, last_seen_ms = MAX(last_seen_ms, ?1) WHERE exec_id = ?2 AND pid = ?3",
                            params![ts_ms, exec_id, pid as i64],
                        )
                        .map_err(|e| DscrError::Storage(e.to_string()))?;
                    }
                }
            }
            Ok(())
        })
    }

    pub fn list_execution_pids(&self, exec_id: &str) -> DscrResult<Vec<TrackedPidRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT exec_id, op_id, pid, ppid, role, comm, proc_start_time, first_seen_ms, last_seen_ms, alive
                     FROM execution_pids WHERE exec_id = ?1 ORDER BY first_seen_ms ASC, pid ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map(params![exec_id], map_tracked_pid)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(rows)
        })
    }

    pub fn list_operation_pids(&self, op_id: &str) -> DscrResult<Vec<TrackedPidRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT exec_id, op_id, pid, ppid, role, comm, proc_start_time, first_seen_ms, last_seen_ms, alive
                     FROM execution_pids WHERE op_id = ?1 ORDER BY first_seen_ms ASC, pid ASC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map(params![op_id], map_tracked_pid)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(rows)
        })
    }

    pub fn lookup_pid_attribution(&self, pid: u32) -> DscrResult<Option<PidAttribution>> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT p.role, p.exec_id, p.op_id, o.graph_id, o.workspace, o.created_by, e.wrapper_id, e.wrapper_ids_json
                 FROM execution_pids p
                 JOIN operations o ON p.op_id = o.id
                 JOIN executions e ON p.exec_id = e.id
                 WHERE p.pid = ?1
                 ORDER BY p.alive DESC, p.last_seen_ms DESC
                 LIMIT 1",
                params![pid as i64],
                |r| {
                    let wrapper_id: Option<String> = r.get(6)?;
                    let wrapper_ids_json: Option<String> = r.get(7)?;
                    let wrapper_ids = parse_wrapper_ids(wrapper_ids_json, wrapper_id.as_deref());
                    Ok(PidAttribution {
                        managed: true,
                        role: r.get(0)?,
                        exec_id: Some(r.get(1)?),
                        op_id: Some(r.get(2)?),
                        graph_id: Some(r.get(3)?),
                        workspace: Some(r.get(4)?),
                        created_by: Some(r.get(5)?),
                        wrapper_id,
                        wrapper_ids,
                    })
                },
            )
            .optional()
            .map_err(|e| DscrError::Storage(format!("lookup_pid_attribution: {e}")))
        })
    }

    pub fn list_active_tracked_pid_attributions(&self) -> DscrResult<Vec<(u32, PidAttribution)>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT p.pid, p.role, p.exec_id, p.op_id, o.graph_id, o.workspace, o.created_by, e.wrapper_id, e.wrapper_ids_json
                     FROM execution_pids p
                     JOIN operations o ON p.op_id = o.id
                     JOIN executions e ON p.exec_id = e.id
                     WHERE p.alive = 1 OR e.state IN ('starting', 'running', 'orphaned_alive')
                     ORDER BY p.last_seen_ms DESC",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| {
                    let pid = r.get::<_, i64>(0)? as u32;
                    let wrapper_id: Option<String> = r.get(7)?;
                    let wrapper_ids_json: Option<String> = r.get(8)?;
                    let wrapper_ids = parse_wrapper_ids(wrapper_ids_json, wrapper_id.as_deref());
                    let attr = PidAttribution {
                        managed: true,
                        role: r.get(1)?,
                        exec_id: Some(r.get(2)?),
                        op_id: Some(r.get(3)?),
                        graph_id: Some(r.get(4)?),
                        workspace: Some(r.get(5)?),
                        created_by: Some(r.get(6)?),
                        wrapper_id,
                        wrapper_ids,
                    };
                    Ok((pid, attr))
                })
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok(rows)
        })
    }

    // --- Export ---

    pub fn export_audit_bundle(&self, workspace: Option<&str>) -> DscrResult<AuditBundle> {
        let operations = self.list_operations(workspace, 5000)?;
        let approvals = self.list_approvals(false)?;
        let events = self.query_events(0, workspace, None, 10_000)?;
        let (edges, executions) = self.with_conn(|conn| {
            let mut estmt = conn
                .prepare("SELECT id, from_op_id, to_op_id, condition, created_at_ms FROM dependency_edges")
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let edges: Vec<DependencyEdge> = estmt
                .query_map([], map_edge)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<_, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;

            let mut xstmt = conn
                .prepare(
                    "SELECT id, op_id, attempt, pid, pgid, proc_start_time, state, exit_code, exit_signal, terminated_by, stdout_bytes, stderr_bytes, pty_bytes, wrapper_id, wrapper_ids_json, trace_bytes, started_at_ms, ended_at_ms
                     FROM executions ORDER BY started_at_ms DESC LIMIT 5000",
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            let execs: Vec<Execution> = xstmt
                .query_map([], map_execution)
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .collect::<Result<_, _>>()
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            Ok((edges, execs))
        })?;
        Ok(AuditBundle {
            schema_version: "dscr-audit/1".into(),
            exported_at_ms: now_ms(),
            workspace: workspace.map(str::to_string),
            operations,
            edges,
            executions,
            approvals,
            events,
        })
    }
}

pub fn hash_token(raw: &str) -> String {
    let mut h = Sha256::new();
    h.update(raw.as_bytes());
    hex::encode(h.finalize())
}

pub fn map_operation(r: &rusqlite::Row<'_>) -> rusqlite::Result<Operation> {
    map_operation_offset(r, 0)
}

pub fn map_operation_offset(r: &rusqlite::Row<'_>, off: usize) -> rusqlite::Result<Operation> {
    let intent_json: String = r.get(off + 4)?;
    let spec_json: String = r.get(off + 5)?;
    let join_str: String = r.get(off + 6)?;
    let state_str: String = r.get(off + 7)?;
    Ok(Operation {
        id: r.get(off)?,
        graph_id: r.get(off + 1)?,
        workspace: r.get(off + 2)?,
        created_by: r.get(off + 3)?,
        intent: serde_json::from_str(&intent_json).unwrap_or_default(),
        spec: serde_json::from_str(&spec_json).unwrap_or(OperationSpec {
            command: vec![],
            cwd: PathBuf::new(),
            env_overrides: Default::default(),
            interactive: false,
            timeout_ms: None,
            max_retries: 0,
            pty_size: None,
            locks: vec![],
            allocate_port_envs: vec![],
            wrapper: None,
            wrappers: vec![],
        }),
        join_mode: JoinMode::parse(&join_str),
        state: OperationState::parse(&state_str),
        revision: r.get::<_, i64>(off + 8)? as u64,
        created_at_ms: r.get(off + 9)?,
        updated_at_ms: r.get(off + 10)?,
    })
}

pub fn map_edge(r: &rusqlite::Row<'_>) -> rusqlite::Result<DependencyEdge> {
    let cond_str: String = r.get(3)?;
    Ok(DependencyEdge {
        id: r.get(0)?,
        from_op_id: r.get(1)?,
        to_op_id: r.get(2)?,
        condition: EdgeCondition::parse(&cond_str).unwrap_or(EdgeCondition::OnSuccess),
        created_at_ms: r.get(4)?,
    })
}

pub fn map_execution(r: &rusqlite::Row<'_>) -> rusqlite::Result<Execution> {
    map_execution_offset(r, 0)
}

fn parse_wrapper_ids(json: Option<String>, legacy_id: Option<&str>) -> Vec<String> {
    if let Some(raw) = json {
        if let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) {
            if !list.is_empty() {
                return list;
            }
        }
    }
    legacy_id
        .map(|s| vec![s.to_string()])
        .unwrap_or_default()
}

pub fn map_execution_offset(r: &rusqlite::Row<'_>, off: usize) -> rusqlite::Result<Execution> {
    let state_str: String = r.get(off + 6)?;
    let wrapper_id: Option<String> = r.get(off + 13)?;
    let wrapper_ids_json: Option<String> = r.get(off + 14)?;
    let wrapper_ids = parse_wrapper_ids(wrapper_ids_json, wrapper_id.as_deref());
    Ok(Execution {
        id: r.get(off)?,
        op_id: r.get(off + 1)?,
        attempt: r.get::<_, i64>(off + 2)? as u32,
        pid: r.get::<_, Option<i64>>(off + 3)?.map(|v| v as u32),
        pgid: r.get::<_, Option<i64>>(off + 4)?.map(|v| v as u32),
        proc_start_time: r.get::<_, Option<i64>>(off + 5)?.map(|v| v as u64),
        state: ExecutionState::parse(&state_str),
        exit_code: r.get(off + 7)?,
        exit_signal: r.get(off + 8)?,
        terminated_by: r.get(off + 9)?,
        stdout_bytes: r.get::<_, i64>(off + 10)? as u64,
        stderr_bytes: r.get::<_, i64>(off + 11)? as u64,
        pty_bytes: r.get::<_, i64>(off + 12)? as u64,
        wrapper_id,
        wrapper_ids,
        trace_bytes: r.get::<_, i64>(off + 15)? as u64,
        started_at_ms: r.get(off + 16)?,
        ended_at_ms: r.get(off + 17)?,
    })
}

pub fn map_approval(r: &rusqlite::Row<'_>) -> rusqlite::Result<ApprovalRequest> {
    let status_str: String = r.get(6)?;
    Ok(ApprovalRequest {
        id: r.get(0)?,
        op_id: r.get(1)?,
        action: r.get(2)?,
        requested_by: r.get(3)?,
        matched_rule: r.get(4)?,
        reason: r.get(5)?,
        status: ApprovalStatus::parse(&status_str),
        decided_by: r.get(7)?,
        decided_at_ms: r.get(8)?,
        note: r.get(9)?,
        created_at_ms: r.get(10)?,
    })
}

pub fn map_policy_request(r: &rusqlite::Row<'_>) -> rusqlite::Result<PolicyRequest> {
    let prefix_json: String = r.get(3)?;
    let interactive_int: Option<i64> = r.get(5)?;
    let status_str: String = r.get(8)?;
    Ok(PolicyRequest {
        id: r.get(0)?,
        requested_by: r.get(1)?,
        workspace: r.get(2)?,
        command_prefix: serde_json::from_str(&prefix_json).unwrap_or_default(),
        command_regex: r.get(4)?,
        interactive: interactive_int.map(|v| v != 0),
        require_wrapper: r.get(6)?,
        reason: r.get(7)?,
        status: ApprovalStatus::parse(&status_str),
        decided_by: r.get(9)?,
        decided_at_ms: r.get(10)?,
        note: r.get(11)?,
        applied_rule_id: r.get(12)?,
        created_at_ms: r.get(13)?,
    })
}

pub fn map_tracked_pid(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrackedPidRecord> {
    Ok(TrackedPidRecord {
        exec_id: r.get(0)?,
        op_id: r.get(1)?,
        pid: r.get::<_, i64>(2)? as u32,
        ppid: r.get::<_, Option<i64>>(3)?.map(|v| v as u32),
        role: r.get(4)?,
        comm: r.get(5)?,
        proc_start_time: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
        first_seen_ms: r.get(7)?,
        last_seen_ms: r.get(8)?,
        alive: r.get::<_, i64>(9)? != 0,
    })
}

pub fn map_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    let payload_str: String = r.get(8)?;
    Ok(Event {
        seq: r.get(0)?,
        ts_ms: r.get(1)?,
        workspace: r.get(2)?,
        graph_id: r.get(3)?,
        op_id: r.get(4)?,
        exec_id: r.get(5)?,
        actor: r.get(6)?,
        kind: r.get(7)?,
        payload: serde_json::from_str(&payload_str).unwrap_or(Value::Null),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn event_cursor_and_chunked_logs_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let e1 = store
            .emit_event(
                "/ws/a",
                None,
                None,
                None,
                "human:test",
                "test.one",
                json!({"x": 1}),
            )
            .unwrap();
        let e2 = store
            .emit_event(
                "/ws/a",
                None,
                None,
                None,
                "human:test",
                "test.two",
                json!({"x": 2}),
            )
            .unwrap();
        assert!(e2.seq > e1.seq);
        let polled = store.query_events(e1.seq, Some("/ws/a"), None, 10).unwrap();
        assert_eq!(polled.len(), 1);
        assert_eq!(polled[0].kind, "test.two");

        store
            .logs()
            .append("exec_1", LogStream::Stdout, b"hello ")
            .unwrap();
        let total = store
            .logs()
            .append("exec_1", LogStream::Stdout, b"world\n")
            .unwrap();
        assert_eq!(total, 12);
        let chunk = store
            .logs()
            .read_range("exec_1", LogStream::Stdout, 6, 64)
            .unwrap();
        assert_eq!(chunk.data, b"world\n");
        assert_eq!(chunk.next_offset, 12);
    }

    #[test]
    fn chat_messages_preserve_monotonic_sequence_on_collision() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let ts = now_ms();
        let session = ChatSession {
            id: "chat_test_1".into(),
            workspace: "/ws/test".into(),
            title: "Test".into(),
            provider: "openai".into(),
            model: "gpt-4o".into(),
            created_at_ms: ts,
            updated_at_ms: ts,
        };
        store.create_chat_session(&session).unwrap();

        for (id, role, seq, text) in [
            ("msg_1", "user", 1, "first"),
            ("msg_2", "assistant", 1, "collision-should-increment"),
            ("msg_3", "error", 0, "zero-should-append"),
        ] {
            store
                .append_chat_message(&ChatMessageRecord {
                    id: id.into(),
                    session_id: session.id.clone(),
                    seq,
                    role: role.into(),
                    content: json!({ "text": text }),
                    tool_calls: None,
                    tool_call_id: None,
                    linked_op_id: None,
                    created_at_ms: now_ms(),
                })
                .unwrap();
        }

        let msgs = store.list_chat_messages(&session.id).unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].seq, 1);
        assert_eq!(msgs[1].seq, 2);
        assert_eq!(msgs[2].seq, 3);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[2].role, "error");
    }
}
