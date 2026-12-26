use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use thiserror::Error;
use ulid::Ulid;

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", Ulid::new())
}

/// Generate a 256-bit cryptographically random secret token using the OS CSPRNG.
pub fn new_secret_token(prefix: &str) -> String {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).expect("OS CSPRNG unavailable");
    format!("{prefix}_{}", hex::encode(bytes))
}

#[derive(Debug, Error)]
pub enum DscrError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("cycle detected in execution graph: {0}")]
    CycleDetected(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("policy denied: {0}")]
    PolicyDenied(String),
    #[error("locked: {0}")]
    Locked(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("process error: {0}")]
    Process(String),
    #[error("internal error: {0}")]
    Internal(String),
}

pub type DscrResult<T> = Result<T, DscrError>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalKind {
    Human,
    Agent,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    pub id: String,
    pub kind: PrincipalKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
}

impl Principal {
    pub fn human(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            id: if name.starts_with("human:") {
                name
            } else {
                format!("human:{name}")
            },
            kind: PrincipalKind::Human,
            agent_platform: None,
            session_id: None,
            scopes: vec![
                "inspect".into(),
                "execute".into(),
                "signal_own".into(),
                "signal_any".into(),
                "approve".into(),
                "admin".into(),
            ],
        }
    }

    pub fn agent(platform: impl Into<String>, session_id: Option<String>) -> Self {
        let platform = platform.into();
        let id = match &session_id {
            Some(s) => format!("agent:{platform}:{s}"),
            None => format!("agent:{platform}"),
        };
        Self {
            id,
            kind: PrincipalKind::Agent,
            agent_platform: Some(platform),
            session_id,
            scopes: vec!["inspect".into(), "execute".into(), "signal_own".into()],
        }
    }

    pub fn system() -> Self {
        Self {
            id: "system:dscr".into(),
            kind: PrincipalKind::System,
            agent_platform: None,
            session_id: None,
            scopes: vec!["admin".into()],
        }
    }

    pub fn is_human(&self) -> bool {
        self.kind == PrincipalKind::Human || self.kind == PrincipalKind::System
    }

    /// Only the root human user (or system) and the executing agent itself may access a command.
    pub fn can_access(&self, owner_principal_id: &str) -> bool {
        self.is_human() || self.id == owner_principal_id
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == "admin" || s == scope)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthTokenRecord {
    pub id: String,
    pub token_prefix: String,
    pub principal_id: String,
    pub kind: PrincipalKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub source: String,
    pub scopes: Vec<String>,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Intent {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_conversation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationSpec {
    pub command: Vec<String>,
    pub cwd: PathBuf,
    #[serde(default)]
    pub env_overrides: BTreeMap<String, String>,
    #[serde(default)]
    pub interactive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_retries: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pty_size: Option<(u16, u16)>,
    #[serde(default)]
    pub locks: Vec<String>,
    #[serde(default)]
    pub allocate_port_envs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum JoinMode {
    #[default]
    All,
    Any,
}

impl JoinMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            JoinMode::All => "all",
            JoinMode::Any => "any",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "any" => JoinMode::Any,
            _ => JoinMode::All,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Pending,
    AwaitingApproval,
    Ready,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Denied,
}

impl OperationState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Denied => "denied",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "pending" => Self::Pending,
            "awaiting_approval" => Self::AwaitingApproval,
            "ready" => Self::Ready,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "denied" => Self::Denied,
            _ => Self::Pending,
        }
    }

    pub fn is_settled(&self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Denied
        )
    }
}

impl fmt::Display for OperationState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    pub graph_id: String,
    pub workspace: String,
    pub created_by: String,
    pub intent: Intent,
    pub spec: OperationSpec,
    pub join_mode: JoinMode,
    pub state: OperationState,
    pub revision: u64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeCondition {
    OnSuccess,
    OnFailure,
    OnSettled,
    OnCancelled,
    OnExitCode(i32),
}

impl EdgeCondition {
    pub fn as_db_str(&self) -> String {
        match self {
            Self::OnSuccess => "on_success".into(),
            Self::OnFailure => "on_failure".into(),
            Self::OnSettled => "on_settled".into(),
            Self::OnCancelled => "on_cancelled".into(),
            Self::OnExitCode(code) => format!("on_exit_code:{code}"),
        }
    }

    pub fn parse(s: &str) -> DscrResult<Self> {
        match s {
            "on_success" => Ok(Self::OnSuccess),
            "on_failure" => Ok(Self::OnFailure),
            "on_settled" => Ok(Self::OnSettled),
            "on_cancelled" => Ok(Self::OnCancelled),
            other => {
                if let Some(code_str) = other.strip_prefix("on_exit_code:") {
                    let code: i32 = code_str.parse().map_err(|_| {
                        DscrError::InvalidInput(format!("invalid exit code condition: {other}"))
                    })?;
                    Ok(Self::OnExitCode(code))
                } else {
                    Err(DscrError::InvalidInput(format!(
                        "unknown edge condition: {other}"
                    )))
                }
            }
        }
    }

    /// Returns Some(true) if satisfied, Some(false) if permanently impossible, None if upstream not yet settled.
    pub fn evaluate(&self, upstream_state: OperationState, exit_code: Option<i32>) -> Option<bool> {
        if !upstream_state.is_settled() {
            return None;
        }
        let sat = match self {
            Self::OnSuccess => upstream_state == OperationState::Succeeded,
            Self::OnFailure => {
                upstream_state == OperationState::Failed || upstream_state == OperationState::Denied
            }
            Self::OnSettled => true,
            Self::OnCancelled => upstream_state == OperationState::Cancelled,
            Self::OnExitCode(code) => exit_code == Some(*code),
        };
        Some(sat)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyEdge {
    pub id: String,
    pub from_op_id: String,
    pub to_op_id: String,
    pub condition: EdgeCondition,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionState {
    Starting,
    Running,
    Succeeded,
    Failed,
    Killed,
    TimedOut,
    LostDuringRestart,
    OrphanedAlive,
}

impl ExecutionState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Killed => "killed",
            Self::TimedOut => "timed_out",
            Self::LostDuringRestart => "lost_during_restart",
            Self::OrphanedAlive => "orphaned_alive",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "starting" => Self::Starting,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "killed" => Self::Killed,
            "timed_out" => Self::TimedOut,
            "lost_during_restart" => Self::LostDuringRestart,
            "orphaned_alive" => Self::OrphanedAlive,
            _ => Self::Failed,
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::OrphanedAlive)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Execution {
    pub id: String,
    pub op_id: String,
    pub attempt: u32,
    pub pid: Option<u32>,
    pub pgid: Option<u32>,
    pub proc_start_time: Option<u64>,
    pub state: ExecutionState,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<String>,
    pub terminated_by: Option<String>,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub pty_bytes: u64,
    pub started_at_ms: i64,
    pub ended_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyEffect {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyDecision {
    pub effect: PolicyEffect,
    pub matched_rule: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
}

impl ApprovalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "pending" => Self::Pending,
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "expired" => Self::Expired,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    pub op_id: String,
    pub action: String,
    pub requested_by: String,
    pub matched_rule: String,
    pub reason: String,
    pub status: ApprovalStatus,
    pub decided_by: Option<String>,
    pub decided_at_ms: Option<i64>,
    pub note: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyRequest {
    pub id: String,
    pub requested_by: String,
    pub workspace: String,
    pub command_prefix: Vec<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactive: Option<bool>,
    pub reason: String,
    pub status: ApprovalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_rule_id: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestPreauthorizationRequest {
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub command_prefix: Vec<Vec<String>>,
    #[serde(default)]
    pub command_regex: Option<String>,
    #[serde(default)]
    pub interactive: Option<bool>,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub seq: i64,
    pub ts_ms: i64,
    pub workspace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_id: Option<String>,
    pub actor: String,
    pub kind: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListeningPort {
    pub protocol: String,
    pub address: String,
    pub port: u16,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveExecutionView {
    pub execution: Execution,
    pub operation: Operation,
    pub child_pids: Vec<u32>,
    pub listening_ports: Vec<ListeningPort>,
    pub memory_bytes: u64,
    pub cpu_percent: f32,
    pub controlled_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalProcessView {
    pub pid: u32,
    pub name: String,
    pub command: Vec<String>,
    pub cwd: Option<String>,
    pub listening_ports: Vec<ListeningPort>,
    pub attribution: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentSnapshot {
    pub workspace: String,
    pub captured_at_ms: i64,
    pub latest_event_seq: i64,
    pub active_executions: Vec<ActiveExecutionView>,
    pub pending_operations: Vec<Operation>,
    pub pending_edges: Vec<DependencyEdge>,
    pub pending_approvals: Vec<ApprovalRequest>,
    #[serde(default)]
    pub pending_policy_requests: Vec<PolicyRequest>,
    pub recent_failures: Vec<ExecutionSummary>,
    pub recent_completed: Vec<ExecutionSummary>,
    pub external_observed: Vec<ExternalProcessView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionSummary {
    pub exec_id: String,
    pub op_id: String,
    pub graph_id: String,
    pub command: Vec<String>,
    pub intent_summary: String,
    pub created_by: String,
    pub state: ExecutionState,
    pub exit_code: Option<i32>,
    pub started_at_ms: i64,
    pub ended_at_ms: Option<i64>,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphSnapshot {
    pub graph_id: String,
    pub operations: Vec<Operation>,
    pub edges: Vec<DependencyEdge>,
    pub executions: Vec<Execution>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkGraphNode {
    pub client_id: String,
    pub operation: SubmitOperationRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkGraphEdge {
    pub from_client_id: String,
    pub to_client_id: String,
    #[serde(default = "default_on_success")]
    pub condition: EdgeCondition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkSubmitGraphRequest {
    #[serde(default)]
    pub graph_id: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    pub nodes: Vec<BulkGraphNode>,
    #[serde(default)]
    pub edges: Vec<BulkGraphEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkSubmitGraphResponse {
    pub graph_id: String,
    pub op_id_map: BTreeMap<String, String>,
    pub created_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphSummary {
    pub graph_id: String,
    pub workspace: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub paused: bool,
    pub total: usize,
    pub counts: BTreeMap<String, usize>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolUsage {
    pub active: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolMetrics {
    pub pools: BTreeMap<String, PoolUsage>,
    pub mutex_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitOperationRequest {
    pub command: Vec<String>,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub env_overrides: BTreeMap<String, String>,
    #[serde(default)]
    pub interactive: bool,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_retries: u32,
    #[serde(default)]
    pub pty_size: Option<(u16, u16)>,
    #[serde(default)]
    pub locks: Vec<String>,
    #[serde(default)]
    pub allocate_port_envs: Vec<String>,
    #[serde(default)]
    pub intent: Intent,
    #[serde(default)]
    pub graph_id: Option<String>,
    #[serde(default)]
    pub join_mode: JoinMode,
    #[serde(default)]
    pub depends_on: Vec<DependencySpec>,
    #[serde(default)]
    pub on_success: Option<Box<SubmitOperationRequest>>,
    #[serde(default)]
    pub on_failure: Option<Box<SubmitOperationRequest>>,
    #[serde(default)]
    pub reject_if_impossible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencySpec {
    pub from_op_id: String,
    #[serde(default = "default_on_success")]
    pub condition: EdgeCondition,
}

fn default_on_success() -> EdgeCondition {
    EdgeCondition::OnSuccess
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachContinuationRequest {
    pub condition: EdgeCondition,
    pub operation: SubmitOperationRequest,
    #[serde(default)]
    pub expected_revision: Option<u64>,
    #[serde(default)]
    pub reject_if_impossible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollEventsRequest {
    #[serde(default)]
    pub after_event: i64,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub op_id: Option<String>,
    #[serde(default = "default_poll_timeout")]
    pub timeout_ms: u64,
    #[serde(default = "default_poll_limit")]
    pub limit: usize,
}

fn default_poll_timeout() -> u64 {
    15_000
}

fn default_poll_limit() -> usize {
    200
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollEventsResponse {
    pub events: Vec<Event>,
    pub next_cursor: i64,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    pub id: String,
    pub workspace: String,
    pub title: String,
    pub provider: String,
    pub model: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessageRecord {
    pub id: String,
    pub session_id: String,
    pub seq: i64,
    pub role: String,
    pub content: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_op_id: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditBundle {
    pub schema_version: String,
    pub exported_at_ms: i64,
    pub workspace: Option<String>,
    pub operations: Vec<Operation>,
    pub edges: Vec<DependencyEdge>,
    pub executions: Vec<Execution>,
    pub approvals: Vec<ApprovalRequest>,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogStream {
    Stdout,
    Stderr,
    Pty,
}

impl LogStream {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
            Self::Pty => "pty",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "stderr" => Self::Stderr,
            "pty" => Self::Pty,
            _ => Self::Stdout,
        }
    }
}
