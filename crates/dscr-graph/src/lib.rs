use dscr_core::{
    merge_wrapper_requests, new_id, now_ms, ApprovalRequest, ApprovalStatus,
    AttachContinuationRequest, BulkSubmitGraphRequest, BulkSubmitGraphResponse, DependencyEdge,
    DependencySpec, DscrError, DscrResult, EdgeCondition, EnvironmentSnapshot, Execution,
    ExecutionState, GraphSummary, JoinMode, LsofQuery, LsofResponse, Operation, OperationSpec,
    OperationState, PolicyDecision, PolicyEffect, PolicyRequest, PollEventsRequest,
    PollEventsResponse, PoolMetrics, PoolUsage, Principal, ProcSnapshot, PsQuery, PsResponse,
    RequestPreauthorizationRequest, SubmitOperationRequest, TopQuery, TopResponse,
    TrackedPidRecord, WrapperRequest,
};
use dscr_policy::{PolicyEngine, PolicyRule};
use dscr_store::{map_edge, Store};
use dscr_supervisor::{ExecutionOutcome, Supervisor, WrapperRegistry};
use rusqlite::{params, OptionalExtension};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
struct LockLease {
    locks: Vec<String>,
    allocated_port: Option<u16>,
}

struct LockManager {
    limits: BTreeMap<String, usize>,
    active_pools: HashMap<String, usize>,
    active_mutexes: HashSet<String>,
    allocated_ports: HashSet<u16>,
    next_port: u16,
    leases: HashMap<String, LockLease>,
}

impl LockManager {
    fn new() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let mut limits = BTreeMap::new();
        limits.insert("cpu".into(), cpus.saturating_sub(1).clamp(1, 6));
        limits.insert("cargo".into(), 1);
        limits.insert("pkg-install".into(), 3);
        limits.insert("browser".into(), 2);
        limits.insert("aws".into(), 4);
        limits.insert("llm".into(), 2);
        Self {
            limits,
            active_pools: HashMap::new(),
            active_mutexes: HashSet::new(),
            allocated_ports: HashSet::new(),
            next_port: 18100,
            leases: HashMap::new(),
        }
    }

    fn can_acquire(&self, locks: &[String]) -> bool {
        for lock in locks {
            if let Some(name) = lock.strip_prefix("pool:") {
                let limit = *self.limits.get(name).unwrap_or(&1);
                let cur = *self.active_pools.get(name).unwrap_or(&0);
                if cur >= limit {
                    return false;
                }
            } else if lock.starts_with("mutex:") && self.active_mutexes.contains(lock) {
                return false;
            }
        }
        true
    }

    fn acquire(&mut self, op_id: &str, locks: &[String], need_port: bool) -> Option<u16> {
        let mut port = None;
        for lock in locks {
            if let Some(name) = lock.strip_prefix("pool:") {
                *self.active_pools.entry(name.to_string()).or_insert(0) += 1;
                if name == "browser" && port.is_none() {
                    port = Some(self.alloc_port());
                }
            } else if lock.starts_with("mutex:") {
                self.active_mutexes.insert(lock.clone());
            }
        }
        if need_port && port.is_none() {
            port = Some(self.alloc_port());
        }
        self.leases.insert(
            op_id.to_string(),
            LockLease {
                locks: locks.to_vec(),
                allocated_port: port,
            },
        );
        port
    }

    fn release(&mut self, op_id: &str) {
        let Some(lease) = self.leases.remove(op_id) else {
            return;
        };
        for lock in &lease.locks {
            if let Some(name) = lock.strip_prefix("pool:") {
                if let Some(cur) = self.active_pools.get_mut(name) {
                    if *cur <= 1 {
                        self.active_pools.remove(name);
                    } else {
                        *cur -= 1;
                    }
                }
            } else if lock.starts_with("mutex:") {
                self.active_mutexes.remove(lock);
            }
        }
        if let Some(p) = lease.allocated_port {
            self.allocated_ports.remove(&p);
        }
    }

    fn alloc_port(&mut self) -> u16 {
        for _ in 0..2000 {
            let p = self.next_port;
            self.next_port = if self.next_port >= 19999 {
                18100
            } else {
                self.next_port + 1
            };
            if !self.allocated_ports.contains(&p) {
                self.allocated_ports.insert(p);
                return p;
            }
        }
        18100
    }

    fn metrics(&self) -> PoolMetrics {
        let mut pools = BTreeMap::new();
        for (name, &limit) in &self.limits {
            pools.insert(
                name.clone(),
                PoolUsage {
                    active: *self.active_pools.get(name).unwrap_or(&0),
                    limit,
                },
            );
        }
        PoolMetrics {
            pools,
            mutex_count: self.active_mutexes.len(),
        }
    }
}

pub struct Engine {
    pub store: Arc<Store>,
    pub policy: Arc<PolicyEngine>,
    pub supervisor: Arc<Supervisor>,
    /// Real (unredacted) env overrides kept only in memory for pending/running ops.
    pending_real_envs: Mutex<HashMap<String, BTreeMap<String, String>>>,
    /// Resource pool & mutex scheduler for operations declaring `spec.locks`.
    locks: Mutex<LockManager>,
    /// Graph IDs currently paused (prevents dispatching new Ready operations).
    paused_graphs: Mutex<HashSet<String>>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SubmitResult {
    pub operation: Operation,
    pub decision: PolicyDecision,
    pub approval: Option<ApprovalRequest>,
    pub created_op_ids: Vec<String>,
}

impl Engine {
    pub fn new(store: Arc<Store>, policy: Arc<PolicyEngine>) -> Arc<Self> {
        Self::with_wrappers(store, policy, Arc::new(WrapperRegistry::default()))
    }

    pub fn with_wrappers(
        store: Arc<Store>,
        policy: Arc<PolicyEngine>,
        wrappers: Arc<WrapperRegistry>,
    ) -> Arc<Self> {
        let supervisor = Arc::new(Supervisor::with_wrappers(store.clone(), wrappers));
        let _ = supervisor.reconcile_on_startup();
        Arc::new(Self {
            store,
            policy,
            supervisor,
            pending_real_envs: Mutex::new(HashMap::new()),
            locks: Mutex::new(LockManager::new()),
            paused_graphs: Mutex::new(HashSet::new()),
        })
    }

    pub fn wrappers(&self) -> &Arc<WrapperRegistry> {
        self.supervisor.wrappers()
    }

    fn normalize_and_enforce_wrappers(
        &self,
        requested: &[WrapperRequest],
        single: Option<&WrapperRequest>,
        required: Option<&WrapperRequest>,
        interactive: bool,
    ) -> DscrResult<Vec<WrapperRequest>> {
        let merged = merge_wrapper_requests(requested, single);
        let mut out: Vec<WrapperRequest> = Vec::with_capacity(merged.len() + 1);
        for wreq in merged {
            let def = self.supervisor.wrappers().resolve_request(&wreq, interactive)?;
            if !out.iter().any(|existing| existing.id == def.id) {
                out.push(WrapperRequest {
                    id: def.id,
                    args: wreq.args,
                });
            }
        }
        if let Some(req_w) = required {
            let def = self.supervisor.wrappers().resolve_request(req_w, interactive)?;
            if !out.iter().any(|existing| existing.id == def.id) {
                out.push(WrapperRequest {
                    id: def.id,
                    args: req_w.args.clone(),
                });
            }
        }
        Ok(out)
    }

    pub fn inspect_proc(
        &self,
        principal: &Principal,
        pid: u32,
        include_env: bool,
    ) -> DscrResult<ProcSnapshot> {
        self.supervisor
            .inspect_proc(principal, pid, include_env, |env| {
                self.policy.redact_env_map(env)
            })
    }

    pub fn get_execution_pids(
        &self,
        principal: &Principal,
        exec_id: &str,
    ) -> DscrResult<Vec<TrackedPidRecord>> {
        let _ = self.get_execution_for_principal(principal, exec_id)?;
        self.supervisor.refresh_execution_pids(exec_id)
    }

    pub fn inspect_execution_proc(
        &self,
        principal: &Principal,
        exec_id: &str,
        include_env: bool,
    ) -> DscrResult<Vec<ProcSnapshot>> {
        let pids = self.get_execution_pids(principal, exec_id)?;
        let mut out = Vec::new();
        for rec in pids.into_iter().filter(|r| r.alive) {
            if let Ok(snap) = self.inspect_proc(principal, rec.pid, include_env) {
                out.push(snap);
            }
        }
        Ok(out)
    }

    pub fn query_ps(&self, principal: &Principal, query: &PsQuery) -> DscrResult<PsResponse> {
        self.supervisor.query_ps(principal, query)
    }

    pub fn query_top(&self, principal: &Principal, query: &TopQuery) -> DscrResult<TopResponse> {
        self.supervisor.query_top(principal, query)
    }

    pub fn query_lsof(&self, principal: &Principal, query: &LsofQuery) -> DscrResult<LsofResponse> {
        self.supervisor.query_lsof(principal, query)
    }

    pub fn inspect_environment(
        &self,
        principal: &Principal,
        workspace: &str,
        include_external: bool,
    ) -> DscrResult<EnvironmentSnapshot> {
        let latest_event_seq = self.store.latest_event_seq()?;
        let active_pairs = self.store.list_active_executions(Some(workspace))?;
        // Pass ALL supervised pairs so other principals' supervised PIDs are never leaked into external_observed.
        let (all_active_executions, external_observed) = self
            .supervisor
            .enrich_active_and_external(workspace, active_pairs, include_external);
        let active_executions = if principal.is_human() {
            all_active_executions
        } else {
            all_active_executions
                .into_iter()
                .filter(|v| principal.can_access(&v.operation.created_by))
                .collect()
        };

        let (all_pending_ops, all_pending_edges) =
            self.store.list_pending_ops_and_edges(workspace)?;
        let (pending_operations, pending_edges) = if principal.is_human() {
            (all_pending_ops, all_pending_edges)
        } else {
            let owned_ops: Vec<Operation> = all_pending_ops
                .into_iter()
                .filter(|op| principal.can_access(&op.created_by))
                .collect();
            let owned_ids: HashSet<&str> = owned_ops.iter().map(|o| o.id.as_str()).collect();
            let owned_edges = all_pending_edges
                .into_iter()
                .filter(|e| {
                    owned_ids.contains(e.from_op_id.as_str())
                        && owned_ids.contains(e.to_op_id.as_str())
                })
                .collect();
            (owned_ops, owned_edges)
        };

        let pending_approvals = self
            .store
            .list_approvals(true)?
            .into_iter()
            .filter(|a| {
                principal.can_access(&a.requested_by)
                    && self
                        .store
                        .get_operation(&a.op_id)
                        .is_ok_and(|o| o.workspace == workspace)
            })
            .collect();

        let pending_policy_requests = self
            .store
            .list_policy_requests(true)?
            .into_iter()
            .filter(|r| principal.can_access(&r.requested_by) && r.workspace == workspace)
            .collect();

        let recent_failures = self
            .store
            .list_recent_execution_summaries(workspace, true, 50)?
            .into_iter()
            .filter(|s| principal.can_access(&s.created_by))
            .take(15)
            .collect();
        let recent_completed = self
            .store
            .list_recent_execution_summaries(workspace, false, 50)?
            .into_iter()
            .filter(|s| principal.can_access(&s.created_by))
            .take(15)
            .collect();

        Ok(EnvironmentSnapshot {
            workspace: workspace.to_string(),
            captured_at_ms: now_ms(),
            latest_event_seq,
            active_executions,
            pending_operations,
            pending_edges,
            pending_approvals,
            pending_policy_requests,
            recent_failures,
            recent_completed,
            external_observed,
        })
    }

    pub fn get_operation_for_principal(
        &self,
        principal: &Principal,
        op_id: &str,
    ) -> DscrResult<Operation> {
        let op = self.store.get_operation(op_id)?;
        if !principal.can_access(&op.created_by) {
            return Err(DscrError::PolicyDenied(format!(
                "principal '{}' cannot access operation owned by '{}'",
                principal.id, op.created_by
            )));
        }
        Ok(op)
    }

    pub fn get_execution_for_principal(
        &self,
        principal: &Principal,
        exec_id: &str,
    ) -> DscrResult<(Execution, Operation)> {
        let exec = self.store.get_execution(exec_id)?;
        let op = self.store.get_operation(&exec.op_id)?;
        if !principal.can_access(&op.created_by) {
            return Err(DscrError::PolicyDenied(format!(
                "principal '{}' cannot access execution owned by '{}'",
                principal.id, op.created_by
            )));
        }
        Ok((exec, op))
    }

    pub fn get_graph_for_principal(
        &self,
        principal: &Principal,
        graph_id: &str,
    ) -> DscrResult<dscr_core::GraphSnapshot> {
        let graph = self.store.get_graph(graph_id)?;
        if principal.is_human() {
            return Ok(graph);
        }
        let operations: Vec<Operation> = graph
            .operations
            .into_iter()
            .filter(|op| principal.can_access(&op.created_by))
            .collect();
        if operations.is_empty() {
            return Err(DscrError::PolicyDenied(format!(
                "principal '{}' does not have access to graph '{graph_id}'",
                principal.id
            )));
        }
        let owned_ids: HashSet<&str> = operations.iter().map(|o| o.id.as_str()).collect();
        let edges = graph
            .edges
            .into_iter()
            .filter(|e| {
                owned_ids.contains(e.from_op_id.as_str()) && owned_ids.contains(e.to_op_id.as_str())
            })
            .collect();
        let executions = graph
            .executions
            .into_iter()
            .filter(|ex| owned_ids.contains(ex.op_id.as_str()))
            .collect();
        Ok(dscr_core::GraphSnapshot {
            graph_id: graph.graph_id,
            operations,
            edges,
            executions,
        })
    }

    pub fn can_access_event(&self, principal: &Principal, ev: &dscr_core::Event) -> bool {
        if principal.is_human() {
            return true;
        }
        if let Some(ref op_id) = ev.op_id {
            return self
                .store
                .get_operation(op_id)
                .is_ok_and(|op| principal.can_access(&op.created_by));
        }
        if ev.actor == principal.id {
            return true;
        }
        ev.payload
            .get("requested_by")
            .and_then(|v| v.as_str())
            .is_some_and(|owner| owner == principal.id)
    }

    pub fn request_preauthorization(
        &self,
        principal: &Principal,
        req: RequestPreauthorizationRequest,
    ) -> DscrResult<PolicyRequest> {
        let prefixes: Vec<Vec<String>> = req
            .command_prefix
            .into_iter()
            .map(|p| {
                p.into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            })
            .filter(|p| !p.is_empty())
            .collect();
        let command_regex = req
            .command_regex
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if prefixes.is_empty() && command_regex.is_none() {
            return Err(DscrError::InvalidInput(
                "at least one non-empty command_prefix or command_regex is required".into(),
            ));
        }
        let workspace = req
            .workspace
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .to_string_lossy()
                    .into_owned()
            });
        let id = new_id("preq");
        let ts = now_ms();
        let reason = if req.reason.trim().is_empty() {
            format!("Preauthorization requested by {}", principal.id)
        } else {
            req.reason.trim().to_string()
        };
        let prefix_json = serde_json::to_string(&prefixes)
            .map_err(|e| DscrError::Storage(format!("serialize command_prefix: {e}")))?;
        let interactive_int: Option<i64> = req.interactive.map(|b| if b { 1 } else { 0 });
        let require_wrapper = req
            .require_wrapper
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let created = PolicyRequest {
            id: id.clone(),
            requested_by: principal.id.clone(),
            workspace: workspace.clone(),
            command_prefix: prefixes.clone(),
            command_regex: command_regex.clone(),
            interactive: req.interactive,
            require_wrapper: require_wrapper.clone(),
            reason: reason.clone(),
            status: ApprovalStatus::Pending,
            decided_by: None,
            decided_at_ms: None,
            note: None,
            applied_rule_id: None,
            created_at_ms: ts,
        };

        self.store.with_tx(|tx, emitted| {
            tx.execute(
                "INSERT INTO policy_requests (id, requested_by, workspace, command_prefix_json, command_regex, interactive, require_wrapper, reason, status, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9)",
                params![
                    id,
                    principal.id,
                    workspace,
                    prefix_json,
                    command_regex,
                    interactive_int,
                    require_wrapper,
                    reason,
                    ts
                ],
            )
            .map_err(|e| DscrError::Storage(format!("insert policy_request: {e}")))?;

            Store::append_event_tx(
                tx,
                emitted,
                &workspace,
                None,
                None,
                None,
                &principal.id,
                "policy.preauth_requested",
                json!({
                    "request_id": id,
                    "requested_by": principal.id,
                    "command_prefix": prefixes,
                    "command_regex": command_regex,
                    "require_wrapper": require_wrapper,
                    "reason": reason,
                }),
            )?;
            Ok(())
        })?;

        Ok(created)
    }

    pub fn decide_policy_request(
        &self,
        principal: &Principal,
        request_id: &str,
        approve: bool,
        note: Option<String>,
        require_wrapper_override: Option<String>,
    ) -> DscrResult<PolicyRequest> {
        if !principal.is_human() && !principal.has_scope("approve") {
            return Err(DscrError::Unauthorized(
                "only human or approve-scoped principals may decide preauthorization requests"
                    .into(),
            ));
        }
        let cleaned_override = require_wrapper_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let updated = self.store.with_tx(|tx, emitted| {
            let existing = Store::get_policy_request_conn(tx, request_id)?;
            if existing.status != ApprovalStatus::Pending {
                return Err(DscrError::Conflict(format!(
                    "policy request {request_id} is already {}",
                    existing.status.as_str()
                )));
            }
            let ts = now_ms();
            let new_status = if approve {
                ApprovalStatus::Approved
            } else {
                ApprovalStatus::Rejected
            };
            let effective_require_wrapper = cleaned_override.clone().or(existing.require_wrapper.clone());
            let applied_rule_id = if approve {
                Some(format!(
                    "preauth-{}",
                    &request_id[5..13.min(request_id.len())]
                ))
            } else {
                None
            };

            tx.execute(
                "UPDATE policy_requests SET status = ?1, decided_by = ?2, decided_at_ms = ?3, note = ?4, applied_rule_id = ?5, require_wrapper = ?6 WHERE id = ?7",
                params![
                    new_status.as_str(),
                    principal.id,
                    ts,
                    note,
                    applied_rule_id,
                    effective_require_wrapper,
                    request_id
                ],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;

            Store::append_event_tx(
                tx,
                emitted,
                &existing.workspace,
                None,
                None,
                None,
                &principal.id,
                if approve {
                    "policy.preauth_approved"
                } else {
                    "policy.preauth_denied"
                },
                json!({
                    "request_id": request_id,
                    "requested_by": existing.requested_by,
                    "applied_rule_id": applied_rule_id,
                    "require_wrapper": effective_require_wrapper,
                    "note": note,
                }),
            )?;

            Ok(PolicyRequest {
                status: new_status,
                decided_by: Some(principal.id.clone()),
                decided_at_ms: Some(ts),
                note: note.clone(),
                applied_rule_id,
                require_wrapper: effective_require_wrapper,
                ..existing
            })
        })?;

        if approve {
            if let Some(ref rule_id) = updated.applied_rule_id {
                self.policy.add_rule(
                    PolicyRule {
                        id: rule_id.clone(),
                        effect: PolicyEffect::Allow,
                        principals: vec![updated.requested_by.clone()],
                        workspaces: vec![updated.workspace.clone()],
                        command_prefix: updated.command_prefix.clone(),
                        command_regex: updated.command_regex.clone(),
                        interactive: updated.interactive,
                        require_wrapper: updated.require_wrapper.clone(),
                        require_wrapper_args: vec![],
                        reason: Some(format!(
                            "Approved preauthorization request {} by {}: {}",
                            updated.id, principal.id, updated.reason
                        )),
                    },
                    true,
                )?;
            }
        }

        Ok(updated)
    }

    pub fn submit_operation(
        self: &Arc<Self>,
        principal: &Principal,
        req: SubmitOperationRequest,
    ) -> DscrResult<SubmitResult> {
        if req.command.is_empty() {
            return Err(DscrError::InvalidInput("command cannot be empty".into()));
        }
        let default_cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let cwd = req.cwd.clone().unwrap_or(default_cwd);
        let workspace = req
            .workspace
            .clone()
            .unwrap_or_else(|| cwd.to_string_lossy().into_owned());
        let graph_id = req.graph_id.clone().unwrap_or_else(|| new_id("graph"));

        let mut ready_to_dispatch: Vec<String> = Vec::new();
        let mut created_ids: Vec<String> = Vec::new();

        let (root_op, root_decision, root_approval) = self.store.with_tx(|tx, emitted| {
            self.insert_operation_tree_tx(
                tx,
                emitted,
                principal,
                &workspace,
                &graph_id,
                &req,
                &mut ready_to_dispatch,
                &mut created_ids,
            )
        })?;

        let _ = ready_to_dispatch;
        self.pump_ready_queue();

        Ok(SubmitResult {
            operation: root_op,
            decision: root_decision,
            approval: root_approval,
            created_op_ids: created_ids,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_operation_tree_tx(
        &self,
        tx: &rusqlite::Transaction<'_>,
        emitted: &mut Vec<dscr_core::Event>,
        principal: &Principal,
        workspace: &str,
        graph_id: &str,
        req: &SubmitOperationRequest,
        ready_to_dispatch: &mut Vec<String>,
        created_ids: &mut Vec<String>,
    ) -> DscrResult<(Operation, PolicyDecision, Option<ApprovalRequest>)> {
        let op_id = new_id("op");
        let ts = now_ms();
        let cwd = req.cwd.clone().unwrap_or_else(|| PathBuf::from(workspace));
        let redacted_env = self.policy.redact_env_map(&req.env_overrides);
        if !req.env_overrides.is_empty() {
            self.pending_real_envs
                .lock()
                .unwrap()
                .insert(op_id.clone(), req.env_overrides.clone());
        }

        let decision =
            self.policy
                .evaluate_execute(principal, workspace, &req.command, req.interactive);

        let required_wrapper = if decision.effect != PolicyEffect::Deny {
            decision.required_wrapper.as_ref()
        } else {
            None
        };
        let normalized_wrappers = self.normalize_and_enforce_wrappers(
            &req.wrappers,
            req.wrapper.as_ref(),
            required_wrapper,
            req.interactive,
        )?;
        let wrapper_ids: Vec<String> = normalized_wrappers.iter().map(|w| w.id.clone()).collect();

        let spec = OperationSpec {
            command: req.command.clone(),
            cwd,
            env_overrides: redacted_env,
            interactive: req.interactive,
            timeout_ms: req.timeout_ms,
            max_retries: req.max_retries,
            pty_size: req.pty_size,
            locks: req.locks.clone(),
            allocate_port_envs: req.allocate_port_envs.clone(),
            wrapper: normalized_wrappers.first().cloned(),
            wrappers: normalized_wrappers,
        };

        let initial_state = if decision.effect == PolicyEffect::Deny {
            OperationState::Denied
        } else {
            OperationState::Pending
        };

        let intent_json = serde_json::to_string(&req.intent).unwrap_or_else(|_| "{}".into());
        let spec_json = serde_json::to_string(&spec).unwrap_or_else(|_| "{}".into());

        tx.execute(
            "INSERT INTO operations (id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?9)",
            params![
                op_id,
                graph_id,
                workspace,
                principal.id,
                intent_json,
                spec_json,
                req.join_mode.as_str(),
                initial_state.as_str(),
                ts
            ],
        )
        .map_err(|e| DscrError::Storage(format!("insert operation: {e}")))?;

        created_ids.push(op_id.clone());

        Store::append_event_tx(
            tx,
            emitted,
            workspace,
            Some(graph_id),
            Some(&op_id),
            None,
            &principal.id,
            "operation.created",
            json!({
                "command": spec.command,
                "intent": req.intent.summary,
                "policy_effect": decision.effect,
                "matched_rule": decision.matched_rule,
                "wrapper_id": wrapper_ids.first().map(String::as_str),
                "wrapper_ids": wrapper_ids,
                "enforced_wrapper": decision.required_wrapper.as_ref().map(|w| w.id.as_str()),
            }),
        )?;

        if decision.effect == PolicyEffect::Deny {
            Store::append_event_tx(
                tx,
                emitted,
                workspace,
                Some(graph_id),
                Some(&op_id),
                None,
                &principal.id,
                "operation.denied",
                json!({
                    "matched_rule": decision.matched_rule,
                    "reason": decision.reason,
                }),
            )?;
            let op = Store::get_operation_conn(tx, &op_id)?;
            return Ok((op, decision, None));
        }

        // Insert dependency edges with cycle check
        for dep in &req.depends_on {
            // Verify upstream exists and caller has access to it
            let upstream = Store::get_operation_conn(tx, &dep.from_op_id)?;
            if !principal.can_access(&upstream.created_by) {
                return Err(DscrError::PolicyDenied(format!(
                    "principal '{}' cannot depend on operation owned by '{}'",
                    principal.id, upstream.created_by
                )));
            }
            if would_create_cycle_tx(tx, &dep.from_op_id, &op_id)? {
                return Err(DscrError::CycleDetected(format!(
                    "{} -> {}",
                    dep.from_op_id, op_id
                )));
            }
            let edge_id = new_id("edge");
            tx.execute(
                "INSERT INTO dependency_edges (id, from_op_id, to_op_id, condition, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    edge_id,
                    dep.from_op_id,
                    op_id,
                    dep.condition.as_db_str(),
                    ts
                ],
            )
            .map_err(|e| DscrError::Storage(format!("insert edge: {e}")))?;
            Store::append_event_tx(
                tx,
                emitted,
                workspace,
                Some(graph_id),
                Some(&op_id),
                None,
                &principal.id,
                "dependency.added",
                json!({
                    "edge_id": edge_id,
                    "from_op_id": dep.from_op_id,
                    "to_op_id": op_id,
                    "condition": dep.condition.as_db_str(),
                }),
            )?;
        }

        // Evaluate eligibility immediately (handles root ops AND post-completion attachments)
        let approval = self.evaluate_op_eligibility_tx(
            tx,
            emitted,
            &op_id,
            principal,
            Some(&decision),
            req.reject_if_impossible,
            ready_to_dispatch,
        )?;

        // Inline continuations
        if let Some(ref on_ok) = req.on_success {
            let mut child_req = (**on_ok).clone();
            child_req.depends_on.push(DependencySpec {
                from_op_id: op_id.clone(),
                condition: EdgeCondition::OnSuccess,
            });
            self.insert_operation_tree_tx(
                tx,
                emitted,
                principal,
                workspace,
                graph_id,
                &child_req,
                ready_to_dispatch,
                created_ids,
            )?;
        }
        if let Some(ref on_fail) = req.on_failure {
            let mut child_req = (**on_fail).clone();
            child_req.depends_on.push(DependencySpec {
                from_op_id: op_id.clone(),
                condition: EdgeCondition::OnFailure,
            });
            self.insert_operation_tree_tx(
                tx,
                emitted,
                principal,
                workspace,
                graph_id,
                &child_req,
                ready_to_dispatch,
                created_ids,
            )?;
        }

        let op = Store::get_operation_conn(tx, &op_id)?;
        Ok((op, decision, approval))
    }

    /// Dynamically attach a continuation operation to an existing operation (even if already settled).
    pub fn attach_continuation(
        self: &Arc<Self>,
        principal: &Principal,
        from_op_id: &str,
        req: AttachContinuationRequest,
    ) -> DscrResult<SubmitResult> {
        let mut ready_to_dispatch = Vec::new();
        let mut created_ids = Vec::new();

        let (op, decision, approval) = self.store.with_tx(|tx, emitted| {
            let upstream = Store::get_operation_conn(tx, from_op_id)?;
            if !principal.can_access(&upstream.created_by) {
                return Err(DscrError::PolicyDenied(format!(
                    "principal '{}' cannot attach continuation to operation owned by '{}'",
                    principal.id, upstream.created_by
                )));
            }
            if let Some(exp) = req.expected_revision {
                if upstream.revision != exp {
                    return Err(DscrError::Conflict(format!(
                        "revision mismatch: expected {exp}, actual {}",
                        upstream.revision
                    )));
                }
            }
            let mut child_req = req.operation.clone();
            child_req.reject_if_impossible = req.reject_if_impossible;
            child_req.depends_on.push(DependencySpec {
                from_op_id: from_op_id.to_string(),
                condition: req.condition.clone(),
            });
            self.insert_operation_tree_tx(
                tx,
                emitted,
                principal,
                &upstream.workspace,
                &upstream.graph_id,
                &child_req,
                &mut ready_to_dispatch,
                &mut created_ids,
            )
        })?;

        let _ = ready_to_dispatch;
        self.pump_ready_queue();

        Ok(SubmitResult {
            operation: op,
            decision,
            approval,
            created_op_ids: created_ids,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_op_eligibility_tx(
        &self,
        tx: &rusqlite::Transaction<'_>,
        emitted: &mut Vec<dscr_core::Event>,
        op_id: &str,
        actor: &Principal,
        known_decision: Option<&PolicyDecision>,
        reject_if_impossible: bool,
        ready_to_dispatch: &mut Vec<String>,
    ) -> DscrResult<Option<ApprovalRequest>> {
        let op = Store::get_operation_conn(tx, op_id)?;
        if op.state != OperationState::Pending {
            return Ok(None);
        }

        let mut stmt = tx
            .prepare(
                "SELECT id, from_op_id, to_op_id, condition, created_at_ms
                 FROM dependency_edges WHERE to_op_id = ?1",
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
        let edges: Vec<DependencyEdge> = stmt
            .query_map(params![op_id], map_edge)
            .map_err(|e| DscrError::Storage(e.to_string()))?
            .collect::<Result<_, _>>()
            .map_err(|e| DscrError::Storage(e.to_string()))?;

        let (eligible, impossible) = if edges.is_empty() {
            (true, false)
        } else {
            let mut any_sat = false;
            let mut all_sat = true;
            let mut any_impossible = false;
            let mut all_impossible = true;

            for edge in &edges {
                let up = Store::get_operation_conn(tx, &edge.from_op_id)?;
                let last_exit: Option<i32> = tx
                    .query_row(
                        "SELECT exit_code FROM executions WHERE op_id = ?1 ORDER BY attempt DESC LIMIT 1",
                        params![edge.from_op_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| DscrError::Storage(e.to_string()))?
                    .flatten();

                match edge.condition.evaluate(up.state, last_exit) {
                    Some(true) => {
                        any_sat = true;
                        all_impossible = false;
                    }
                    Some(false) => {
                        all_sat = false;
                        any_impossible = true;
                    }
                    None => {
                        all_sat = false;
                        all_impossible = false;
                    }
                }
            }

            match op.join_mode {
                JoinMode::All => (all_sat, any_impossible),
                JoinMode::Any => (any_sat, all_impossible),
            }
        };

        if impossible {
            if reject_if_impossible {
                return Err(DscrError::Conflict(
                    "dependency condition is already unsatisfiable".into(),
                ));
            }
            let ts = now_ms();
            tx.execute(
                "UPDATE operations SET state = 'cancelled', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                params![ts, op_id],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            Store::append_event_tx(
                tx,
                emitted,
                &op.workspace,
                Some(&op.graph_id),
                Some(op_id),
                None,
                &actor.id,
                "operation.cancelled",
                json!({ "reason": "upstream_condition_impossible" }),
            )?;
            // Cascade downstream
            self.cascade_downstream_tx(tx, emitted, op_id, actor, ready_to_dispatch)?;
            return Ok(None);
        }

        if !eligible {
            return Ok(None);
        }

        // Eligible! Evaluate policy
        let computed;
        let decision = match known_decision {
            Some(d) => d,
            None => {
                let creator_principal = principal_from_id(&op.created_by);
                computed = self.policy.evaluate_execute(
                    &creator_principal,
                    &op.workspace,
                    &op.spec.command,
                    op.spec.interactive,
                );
                &computed
            }
        };

        let ts = now_ms();
        // If policy requires a wrapper (e.g. jai) and this op doesn't have it yet, enforce it now.
        if decision.effect != PolicyEffect::Deny {
            if let Some(ref req_w) = decision.required_wrapper {
                let updated_wrappers = self.normalize_and_enforce_wrappers(
                    &op.spec.wrappers,
                    op.spec.wrapper.as_ref(),
                    Some(req_w),
                    op.spec.interactive,
                )?;
                if updated_wrappers != op.spec.effective_wrappers() {
                    let mut new_spec = op.spec.clone();
                    new_spec.wrapper = updated_wrappers.first().cloned();
                    new_spec.wrappers = updated_wrappers;
                    let new_spec_json =
                        serde_json::to_string(&new_spec).unwrap_or_else(|_| "{}".into());
                    tx.execute(
                        "UPDATE operations SET spec_json = ?1, updated_at_ms = ?2 WHERE id = ?3",
                        params![new_spec_json, ts, op_id],
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                }
            }
        }
        match decision.effect {
            PolicyEffect::Deny => {
                tx.execute(
                    "UPDATE operations SET state = 'denied', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                    params![ts, op_id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                Store::append_event_tx(
                    tx,
                    emitted,
                    &op.workspace,
                    Some(&op.graph_id),
                    Some(op_id),
                    None,
                    &actor.id,
                    "operation.denied",
                    json!({ "matched_rule": decision.matched_rule, "reason": decision.reason }),
                )?;
                self.cascade_downstream_tx(tx, emitted, op_id, actor, ready_to_dispatch)?;
                Ok(None)
            }
            PolicyEffect::Ask => {
                tx.execute(
                    "UPDATE operations SET state = 'awaiting_approval', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                    params![ts, op_id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                let apr_id = new_id("apr");
                tx.execute(
                    "INSERT INTO approvals (id, op_id, action, requested_by, matched_rule, reason, status, created_at_ms)
                     VALUES (?1, ?2, 'execute', ?3, ?4, ?5, 'pending', ?6)",
                    params![
                        apr_id,
                        op_id,
                        op.created_by,
                        decision.matched_rule,
                        decision.reason,
                        ts
                    ],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                let apr = ApprovalRequest {
                    id: apr_id.clone(),
                    op_id: op_id.to_string(),
                    action: "execute".into(),
                    requested_by: op.created_by.clone(),
                    matched_rule: decision.matched_rule.clone(),
                    reason: decision.reason.clone(),
                    status: ApprovalStatus::Pending,
                    decided_by: None,
                    decided_at_ms: None,
                    note: None,
                    created_at_ms: ts,
                };
                Store::append_event_tx(
                    tx,
                    emitted,
                    &op.workspace,
                    Some(&op.graph_id),
                    Some(op_id),
                    None,
                    &op.created_by,
                    "operation.awaiting_approval",
                    json!({
                        "approval_id": apr_id,
                        "matched_rule": decision.matched_rule,
                        "reason": decision.reason,
                        "command": op.spec.command,
                    }),
                )?;
                Ok(Some(apr))
            }
            PolicyEffect::Allow => {
                tx.execute(
                    "UPDATE operations SET state = 'ready', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                    params![ts, op_id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                Store::append_event_tx(
                    tx,
                    emitted,
                    &op.workspace,
                    Some(&op.graph_id),
                    Some(op_id),
                    None,
                    &actor.id,
                    "operation.ready",
                    json!({ "command": op.spec.command }),
                )?;
                ready_to_dispatch.push(op_id.to_string());
                Ok(None)
            }
        }
    }

    fn cascade_downstream_tx(
        &self,
        tx: &rusqlite::Transaction<'_>,
        emitted: &mut Vec<dscr_core::Event>,
        settled_op_id: &str,
        actor: &Principal,
        ready_to_dispatch: &mut Vec<String>,
    ) -> DscrResult<()> {
        let mut stmt = tx
            .prepare("SELECT DISTINCT to_op_id FROM dependency_edges WHERE from_op_id = ?1")
            .map_err(|e| DscrError::Storage(e.to_string()))?;
        let downstream: Vec<String> = stmt
            .query_map(params![settled_op_id], |r| r.get(0))
            .map_err(|e| DscrError::Storage(e.to_string()))?
            .collect::<Result<_, _>>()
            .map_err(|e| DscrError::Storage(e.to_string()))?;
        for child_id in downstream {
            let _ = self.evaluate_op_eligibility_tx(
                tx,
                emitted,
                &child_id,
                actor,
                None,
                false,
                ready_to_dispatch,
            )?;
        }
        Ok(())
    }

    fn dispatch_ready_operation(self: &Arc<Self>, op_id: &str) -> DscrResult<Execution> {
        let (op, exec_id, attempt) = self.store.with_tx(|tx, emitted| {
            let op = Store::get_operation_conn(tx, op_id)?;
            if op.state != OperationState::Ready {
                return Err(DscrError::Conflict(format!(
                    "operation {op_id} is {}, not ready",
                    op.state
                )));
            }
            let prev_attempts: u32 = tx
                .query_row(
                    "SELECT COUNT(*) FROM executions WHERE op_id = ?1",
                    params![op_id],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(|e| DscrError::Storage(e.to_string()))? as u32;
            let attempt = prev_attempts + 1;
            let exec_id = new_id("exec");
            let ts = now_ms();
            tx.execute(
                "UPDATE operations SET state = 'running', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                params![ts, op_id],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            let wrapper_ids: Vec<String> = op
                .spec
                .effective_wrappers()
                .into_iter()
                .map(|w| w.id)
                .collect();
            let wrapper_id = wrapper_ids.first().cloned();
            let wrapper_ids_json = if wrapper_ids.is_empty() {
                None
            } else {
                serde_json::to_string(&wrapper_ids).ok()
            };
            tx.execute(
                "INSERT INTO executions (id, op_id, attempt, state, wrapper_id, wrapper_ids_json, started_at_ms)
                 VALUES (?1, ?2, ?3, 'starting', ?4, ?5, ?6)",
                params![exec_id, op_id, attempt as i64, wrapper_id, wrapper_ids_json, ts],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            let _ = emitted;
            Ok((op, exec_id, attempt))
        })?;

        let real_env = self
            .pending_real_envs
            .lock()
            .unwrap()
            .get(op_id)
            .cloned()
            .unwrap_or_default();

        let engine_weak = Arc::downgrade(self);
        let spawn_res = self.supervisor.spawn_execution(
            op.clone(),
            exec_id.clone(),
            real_env,
            move |outcome| {
                if let Some(eng) = engine_weak.upgrade() {
                    let _ = eng.handle_execution_outcome(outcome);
                }
            },
        );

        match spawn_res {
            Ok((pid, pgid, start_time)) => {
                self.store.with_tx(|tx, emitted| {
                    tx.execute(
                        "UPDATE executions SET pid = ?1, pgid = ?2, proc_start_time = ?3, state = 'running' WHERE id = ?4",
                        params![pid as i64, pgid as i64, start_time.map(|v| v as i64), exec_id],
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                    Store::append_event_tx(
                        tx,
                        emitted,
                        &op.workspace,
                        Some(&op.graph_id),
                        Some(&op.id),
                        Some(&exec_id),
                        &op.created_by,
                        "execution.started",
                        json!({
                            "attempt": attempt,
                            "pid": pid,
                            "pgid": pgid,
                            "command": op.spec.command,
                            "interactive": op.spec.interactive,
                            "wrapper_id": op.spec.effective_wrappers().first().map(|w| w.id.as_str()),
                            "wrapper_ids": op.spec.effective_wrappers().into_iter().map(|w| w.id).collect::<Vec<_>>(),
                        }),
                    )?;
                    Ok(())
                })?;
                self.store.get_execution(&exec_id)
            }
            Err(e) => {
                let _ = self.handle_execution_outcome(ExecutionOutcome {
                    exec_id: exec_id.clone(),
                    op_id: op.id.clone(),
                    state: ExecutionState::Failed,
                    exit_code: Some(-1),
                    exit_signal: Some(e.to_string()),
                });
                Err(e)
            }
        }
    }

    fn handle_execution_outcome(self: &Arc<Self>, outcome: ExecutionOutcome) -> DscrResult<()> {
        let mut ready_to_dispatch = Vec::new();
        let sys_principal = Principal::system();

        self.store.with_tx(|tx, emitted| {
            let ts = now_ms();
            let op = Store::get_operation_conn(tx, &outcome.op_id)?;
            let exec = Store::get_execution_conn(tx, &outcome.exec_id)?;

            tx.execute(
                "UPDATE executions SET state = ?1, exit_code = ?2, exit_signal = ?3, ended_at_ms = ?4 WHERE id = ?5",
                params![
                    outcome.state.as_str(),
                    outcome.exit_code,
                    outcome.exit_signal,
                    ts,
                    outcome.exec_id
                ],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;

            let ev_kind = match outcome.state {
                ExecutionState::Succeeded => "execution.succeeded",
                ExecutionState::TimedOut => "execution.timed_out",
                ExecutionState::Killed => "execution.cancelled",
                _ => "execution.failed",
            };
            Store::append_event_tx(
                tx,
                emitted,
                &op.workspace,
                Some(&op.graph_id),
                Some(&op.id),
                Some(&outcome.exec_id),
                &sys_principal.id,
                ev_kind,
                json!({
                    "attempt": exec.attempt,
                    "exit_code": outcome.exit_code,
                    "exit_signal": outcome.exit_signal,
                    "state": outcome.state.as_str(),
                }),
            )?;

            // If operation was already cancelled externally, preserve Cancelled state
            if op.state == OperationState::Cancelled {
                self.cascade_downstream_tx(tx, emitted, &op.id, &sys_principal, &mut ready_to_dispatch)?;
                return Ok(());
            }

            let should_retry = outcome.state != ExecutionState::Succeeded
                && outcome.state != ExecutionState::Killed
                && exec.attempt <= op.spec.max_retries;

            if should_retry {
                tx.execute(
                    "UPDATE operations SET state = 'ready', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                    params![ts, op.id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                ready_to_dispatch.push(op.id.clone());
                return Ok(());
            }

            let new_op_state = match outcome.state {
                ExecutionState::Succeeded => OperationState::Succeeded,
                ExecutionState::Killed => OperationState::Cancelled,
                _ => OperationState::Failed,
            };
            tx.execute(
                "UPDATE operations SET state = ?1, revision = revision + 1, updated_at_ms = ?2 WHERE id = ?3",
                params![new_op_state.as_str(), ts, op.id],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;

            self.cascade_downstream_tx(tx, emitted, &op.id, &sys_principal, &mut ready_to_dispatch)?;
            Ok(())
        })?;

        self.locks.lock().unwrap().release(&outcome.op_id);
        let _ = ready_to_dispatch;
        self.pump_ready_queue();
        Ok(())
    }

    pub fn decide_approval(
        self: &Arc<Self>,
        principal: &Principal,
        approval_id: &str,
        approve: bool,
        note: Option<String>,
        save_rule: bool,
        require_wrapper: Option<String>,
    ) -> DscrResult<ApprovalRequest> {
        if !principal.is_human() && !principal.has_scope("approve") {
            return Err(DscrError::Unauthorized(
                "only human or approve-scoped principals may decide approvals".into(),
            ));
        }
        let cleaned_require_wrapper = require_wrapper
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let mut ready_to_dispatch = Vec::new();
        let (updated, op) = self.store.with_tx(|tx, emitted| {
            let apr = tx
                .query_row(
                    "SELECT id, op_id, action, requested_by, matched_rule, reason, status, decided_by, decided_at_ms, note, created_at_ms
                     FROM approvals WHERE id = ?1",
                    params![approval_id],
                    dscr_store::map_approval,
                )
                .optional()
                .map_err(|e| DscrError::Storage(e.to_string()))?
                .ok_or_else(|| DscrError::NotFound(format!("approval {approval_id}")))?;

            if apr.status != ApprovalStatus::Pending {
                return Err(DscrError::Conflict(format!(
                    "approval {approval_id} is already {}",
                    apr.status.as_str()
                )));
            }
            let op = Store::get_operation_conn(tx, &apr.op_id)?;
            let ts = now_ms();
            let new_status = if approve {
                ApprovalStatus::Approved
            } else {
                ApprovalStatus::Rejected
            };
            tx.execute(
                "UPDATE approvals SET status = ?1, decided_by = ?2, decided_at_ms = ?3, note = ?4 WHERE id = ?5",
                params![new_status.as_str(), principal.id, ts, note, approval_id],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;

            if approve {
                if let Some(ref wid) = cleaned_require_wrapper {
                    let req_w = WrapperRequest {
                        id: wid.clone(),
                        args: vec![],
                    };
                    let updated_wrappers = self.normalize_and_enforce_wrappers(
                        &op.spec.wrappers,
                        op.spec.wrapper.as_ref(),
                        Some(&req_w),
                        op.spec.interactive,
                    )?;
                    let mut new_spec = op.spec.clone();
                    new_spec.wrapper = updated_wrappers.first().cloned();
                    new_spec.wrappers = updated_wrappers;
                    let new_spec_json =
                        serde_json::to_string(&new_spec).unwrap_or_else(|_| "{}".into());
                    tx.execute(
                        "UPDATE operations SET spec_json = ?1, state = 'ready', revision = revision + 1, updated_at_ms = ?2 WHERE id = ?3",
                        params![new_spec_json, ts, op.id],
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                } else {
                    tx.execute(
                        "UPDATE operations SET state = 'ready', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                        params![ts, op.id],
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                }
                Store::append_event_tx(
                    tx,
                    emitted,
                    &op.workspace,
                    Some(&op.graph_id),
                    Some(&op.id),
                    None,
                    &principal.id,
                    "operation.approved",
                    json!({
                        "approval_id": approval_id,
                        "note": note,
                        "require_wrapper": cleaned_require_wrapper,
                    }),
                )?;
                ready_to_dispatch.push(op.id.clone());
            } else {
                tx.execute(
                    "UPDATE operations SET state = 'denied', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                    params![ts, op.id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                Store::append_event_tx(
                    tx,
                    emitted,
                    &op.workspace,
                    Some(&op.graph_id),
                    Some(&op.id),
                    None,
                    &principal.id,
                    "operation.denied",
                    json!({ "approval_id": approval_id, "note": note }),
                )?;
                self.cascade_downstream_tx(tx, emitted, &op.id, principal, &mut ready_to_dispatch)?;
            }

            let updated = ApprovalRequest {
                status: new_status,
                decided_by: Some(principal.id.clone()),
                decided_at_ms: Some(ts),
                note: note.clone(),
                ..apr
            };
            Ok((updated, op))
        })?;

        if approve && save_rule && !op.spec.command.is_empty() {
            let prefix_len = op.spec.command.len().min(2);
            let _ = self.policy.add_rule(
                PolicyRule {
                    id: format!("approved-{}", &updated.id[4..12.min(updated.id.len())]),
                    effect: PolicyEffect::Allow,
                    principals: vec![op.created_by.clone()],
                    workspaces: vec![op.workspace.clone()],
                    command_prefix: vec![op.spec.command[..prefix_len].to_vec()],
                    command_regex: None,
                    interactive: None,
                    require_wrapper: cleaned_require_wrapper,
                    require_wrapper_args: vec![],
                    reason: Some(format!(
                        "Promoted from approval {} by {} for {}",
                        updated.id, principal.id, op.created_by
                    )),
                },
                true,
            );
        }

        let _ = ready_to_dispatch;
        self.pump_ready_queue();
        Ok(updated)
    }

    pub fn cancel_operation(
        self: &Arc<Self>,
        principal: &Principal,
        op_id: &str,
    ) -> DscrResult<Operation> {
        let op = self.store.get_operation(op_id)?;
        if !principal.can_access(&op.created_by) {
            return Err(DscrError::PolicyDenied(format!(
                "principal '{}' cannot cancel operation owned by '{}'",
                principal.id, op.created_by
            )));
        }
        let sig_dec = self.policy.evaluate_signal(principal, &op.created_by);
        if sig_dec.effect == PolicyEffect::Deny
            || (!principal.is_human() && sig_dec.effect == PolicyEffect::Ask)
        {
            return Err(DscrError::PolicyDenied(sig_dec.reason));
        }

        // Kill active execution if running
        let execs = self.store.list_executions_for_op(op_id)?;
        for ex in execs.iter().filter(|e| e.state.is_active()) {
            let _ = self.supervisor.signal_execution(ex, "SIGTERM");
        }

        let mut ready_to_dispatch = Vec::new();
        self.store.with_tx(|tx, emitted| {
            let ts = now_ms();
            tx.execute(
                "UPDATE operations SET state = 'cancelled', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                params![ts, op_id],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            Store::append_event_tx(
                tx,
                emitted,
                &op.workspace,
                Some(&op.graph_id),
                Some(op_id),
                None,
                &principal.id,
                "operation.cancelled",
                json!({ "cancelled_by": principal.id }),
            )?;
            self.cascade_downstream_tx(tx, emitted, op_id, principal, &mut ready_to_dispatch)?;
            Ok(())
        })?;

        self.locks.lock().unwrap().release(op_id);
        let _ = ready_to_dispatch;
        self.pump_ready_queue();
        self.store.get_operation(op_id)
    }

    pub fn retry_operation(
        self: &Arc<Self>,
        principal: &Principal,
        op_id: &str,
    ) -> DscrResult<Execution> {
        let op = self.store.get_operation(op_id)?;
        if !principal.can_access(&op.created_by) {
            return Err(DscrError::PolicyDenied(format!(
                "principal '{}' cannot retry operation owned by '{}'",
                principal.id, op.created_by
            )));
        }
        let dec = self.policy.evaluate_execute(
            principal,
            &op.workspace,
            &op.spec.command,
            op.spec.interactive,
        );
        if dec.effect == PolicyEffect::Deny
            || (!principal.is_human() && dec.effect != PolicyEffect::Allow)
        {
            return Err(DscrError::PolicyDenied(dec.reason));
        }
        self.store.with_tx(|tx, emitted| {
            let ts = now_ms();
            tx.execute(
                "UPDATE operations SET state = 'ready', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                params![ts, op_id],
            )
            .map_err(|e| DscrError::Storage(e.to_string()))?;
            Store::append_event_tx(
                tx,
                emitted,
                &op.workspace,
                Some(&op.graph_id),
                Some(op_id),
                None,
                &principal.id,
                "operation.retried",
                json!({ "retried_by": principal.id }),
            )?;
            Ok(())
        })?;
        self.dispatch_ready_operation(op_id)
    }

    pub fn pool_metrics(&self) -> PoolMetrics {
        self.locks.lock().unwrap().metrics()
    }

    pub fn is_graph_paused(&self, graph_id: &str) -> bool {
        self.paused_graphs.lock().unwrap().contains(graph_id)
    }

    /// Dispatch all `Ready` operations whose graphs are not paused and whose resource locks are available.
    pub fn pump_ready_queue(self: &Arc<Self>) {
        let Ok(ready_ops) = self.store.list_ready_operations() else {
            return;
        };
        let paused: HashSet<String> = self.paused_graphs.lock().unwrap().clone();
        for op in ready_ops {
            if paused.contains(&op.graph_id) {
                continue;
            }
            let need_port = !op.spec.allocate_port_envs.is_empty();
            let allocated_port = {
                let mut lm = self.locks.lock().unwrap();
                if !lm.can_acquire(&op.spec.locks) {
                    continue;
                }
                lm.acquire(&op.id, &op.spec.locks, need_port)
            };
            if let Some(port) = allocated_port {
                let mut envs = self.pending_real_envs.lock().unwrap();
                let entry = envs.entry(op.id.clone()).or_default();
                if op.spec.allocate_port_envs.is_empty() {
                    entry.insert("COGNOTIK_DEMO_PORT".into(), port.to_string());
                    entry.insert("PORT".into(), port.to_string());
                } else {
                    for var in &op.spec.allocate_port_envs {
                        entry.insert(var.clone(), port.to_string());
                    }
                }
            }
            if self.dispatch_ready_operation(&op.id).is_err() {
                self.locks.lock().unwrap().release(&op.id);
            }
        }
    }

    /// Atomically submit an entire DAG of operations and dependency edges in one SQLite transaction.
    pub fn submit_graph_bulk(
        self: &Arc<Self>,
        principal: &Principal,
        req: BulkSubmitGraphRequest,
    ) -> DscrResult<BulkSubmitGraphResponse> {
        if req.nodes.is_empty() {
            return Err(DscrError::InvalidInput("nodes cannot be empty".into()));
        }
        let graph_id = req.graph_id.unwrap_or_else(|| new_id("graph"));
        let default_ws = req.workspace.unwrap_or_else(|| {
            std::env::current_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| ".".into())
        });

        let mut op_id_map: BTreeMap<String, String> = BTreeMap::new();
        let mut ready_to_dispatch = Vec::new();

        self.store.with_tx(|tx, emitted| {
            let ts = now_ms();
            // 1. Insert all operations as Pending (or Denied if policy denies)
            for node in &req.nodes {
                if node.client_id.trim().is_empty() {
                    return Err(DscrError::InvalidInput("node client_id cannot be empty".into()));
                }
                if op_id_map.contains_key(&node.client_id) {
                    return Err(DscrError::InvalidInput(format!(
                        "duplicate client_id '{}'",
                        node.client_id
                    )));
                }
                if node.operation.command.is_empty() {
                    return Err(DscrError::InvalidInput(format!(
                        "node '{}' command cannot be empty",
                        node.client_id
                    )));
                }
                let op_id = new_id("op");
                let ws = node
                    .operation
                    .workspace
                    .clone()
                    .unwrap_or_else(|| default_ws.clone());
                let cwd = node
                    .operation
                    .cwd
                    .clone()
                    .unwrap_or_else(|| PathBuf::from(&ws));
                let redacted_env = self.policy.redact_env_map(&node.operation.env_overrides);
                if !node.operation.env_overrides.is_empty() {
                    self.pending_real_envs
                        .lock()
                        .unwrap()
                        .insert(op_id.clone(), node.operation.env_overrides.clone());
                }
                let decision = self.policy.evaluate_execute(
                    principal,
                    &ws,
                    &node.operation.command,
                    node.operation.interactive,
                );
                let required_wrapper = if decision.effect != PolicyEffect::Deny {
                    decision.required_wrapper.as_ref()
                } else {
                    None
                };
                let normalized_wrappers = self.normalize_and_enforce_wrappers(
                    &node.operation.wrappers,
                    node.operation.wrapper.as_ref(),
                    required_wrapper,
                    node.operation.interactive,
                )?;
                let spec = OperationSpec {
                    command: node.operation.command.clone(),
                    cwd,
                    env_overrides: redacted_env,
                    interactive: node.operation.interactive,
                    timeout_ms: node.operation.timeout_ms,
                    max_retries: node.operation.max_retries,
                    pty_size: node.operation.pty_size,
                    locks: node.operation.locks.clone(),
                    allocate_port_envs: node.operation.allocate_port_envs.clone(),
                    wrapper: normalized_wrappers.first().cloned(),
                    wrappers: normalized_wrappers,
                };
                let initial_state = if decision.effect == PolicyEffect::Deny {
                    OperationState::Denied
                } else {
                    OperationState::Pending
                };
                let intent_json =
                    serde_json::to_string(&node.operation.intent).unwrap_or_else(|_| "{}".into());
                let spec_json = serde_json::to_string(&spec).unwrap_or_else(|_| "{}".into());
                tx.execute(
                    "INSERT INTO operations (id, graph_id, workspace, created_by, intent_json, spec_json, join_mode, state, revision, created_at_ms, updated_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?9)",
                    params![
                        op_id,
                        graph_id,
                        ws,
                        principal.id,
                        intent_json,
                        spec_json,
                        node.operation.join_mode.as_str(),
                        initial_state.as_str(),
                        ts
                    ],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                Store::append_event_tx(
                    tx,
                    emitted,
                    &ws,
                    Some(&graph_id),
                    Some(&op_id),
                    None,
                    &principal.id,
                    "operation.created",
                    json!({
                        "client_id": node.client_id,
                        "command": spec.command,
                        "intent": node.operation.intent,
                    }),
                )?;
                op_id_map.insert(node.client_id.clone(), op_id);
            }

            // 2. Insert all edges with cycle detection
            for edge in &req.edges {
                let from_id = op_id_map.get(&edge.from_client_id).ok_or_else(|| {
                    DscrError::InvalidInput(format!(
                        "edge references unknown from_client_id '{}'",
                        edge.from_client_id
                    ))
                })?;
                let to_id = op_id_map.get(&edge.to_client_id).ok_or_else(|| {
                    DscrError::InvalidInput(format!(
                        "edge references unknown to_client_id '{}'",
                        edge.to_client_id
                    ))
                })?;
                if would_create_cycle_tx(tx, from_id, to_id)? {
                    return Err(DscrError::CycleDetected(format!(
                        "edge {} -> {} introduces a cycle",
                        edge.from_client_id, edge.to_client_id
                    )));
                }
                let edge_id = new_id("edge");
                tx.execute(
                    "INSERT OR IGNORE INTO dependency_edges (id, from_op_id, to_op_id, condition, created_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![edge_id, from_id, to_id, edge.condition.as_db_str(), ts],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
            }

            // 3. Evaluate eligibility of every node (root nodes with 0 deps become Ready/AwaitingApproval)
            for node in &req.nodes {
                let op_id = &op_id_map[&node.client_id];
                let _ = self.evaluate_op_eligibility_tx(
                    tx,
                    emitted,
                    op_id,
                    principal,
                    None,
                    false,
                    &mut ready_to_dispatch,
                )?;
            }
            Ok(())
        })?;

        let _ = ready_to_dispatch;
        self.pump_ready_queue();

        Ok(BulkSubmitGraphResponse {
            graph_id,
            created_count: op_id_map.len(),
            op_id_map,
        })
    }

    pub fn pause_graph(&self, principal: &Principal, graph_id: &str) -> DscrResult<bool> {
        let _ = self.get_graph_for_principal(principal, graph_id)?;
        self.paused_graphs
            .lock()
            .unwrap()
            .insert(graph_id.to_string());
        Ok(true)
    }

    pub fn resume_graph(
        self: &Arc<Self>,
        principal: &Principal,
        graph_id: &str,
    ) -> DscrResult<bool> {
        let _ = self.get_graph_for_principal(principal, graph_id)?;
        self.paused_graphs.lock().unwrap().remove(graph_id);
        self.pump_ready_queue();
        Ok(false)
    }

    pub fn cancel_graph(
        self: &Arc<Self>,
        principal: &Principal,
        graph_id: &str,
    ) -> DscrResult<usize> {
        let snap = self.get_graph_for_principal(principal, graph_id)?;
        self.paused_graphs.lock().unwrap().remove(graph_id);
        let mut cancelled = 0usize;
        for op in snap.operations {
            if !op.state.is_settled() && self.cancel_operation(principal, &op.id).is_ok() {
                cancelled += 1;
            }
        }
        Ok(cancelled)
    }

    pub fn retry_graph_failed(
        self: &Arc<Self>,
        principal: &Principal,
        graph_id: &str,
    ) -> DscrResult<Vec<String>> {
        let snap = self.get_graph_for_principal(principal, graph_id)?;
        let mut reset_ids = Vec::new();
        let failed_or_cancelled: Vec<Operation> = snap
            .operations
            .into_iter()
            .filter(|o| o.state == OperationState::Failed || o.state == OperationState::Cancelled)
            .collect();
        if failed_or_cancelled.is_empty() {
            return Ok(reset_ids);
        }
        let mut ready_to_dispatch = Vec::new();
        self.store.with_tx(|tx, emitted| {
            let ts = now_ms();
            for op in &failed_or_cancelled {
                tx.execute(
                    "UPDATE operations SET state = 'pending', revision = revision + 1, updated_at_ms = ?1 WHERE id = ?2",
                    params![ts, op.id],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                reset_ids.push(op.id.clone());
            }
            for op in &failed_or_cancelled {
                let _ = self.evaluate_op_eligibility_tx(
                    tx,
                    emitted,
                    &op.id,
                    principal,
                    None,
                    false,
                    &mut ready_to_dispatch,
                )?;
            }
            Ok(())
        })?;
        let _ = ready_to_dispatch;
        self.pump_ready_queue();
        Ok(reset_ids)
    }

    pub fn list_graphs_for_principal(
        &self,
        principal: &Principal,
        workspace: Option<&str>,
        tag: Option<&str>,
        limit: usize,
    ) -> DscrResult<Vec<GraphSummary>> {
        let ids = self
            .store
            .list_graph_ids_recent(workspace, limit.saturating_mul(3).max(50))?;
        let paused_set = self.paused_graphs.lock().unwrap().clone();
        let mut out = Vec::new();
        for gid in ids {
            let Ok(snap) = self.get_graph_for_principal(principal, &gid) else {
                continue;
            };
            if snap.operations.is_empty() {
                continue;
            }
            let mut tags_set: HashSet<String> = HashSet::new();
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            let mut created_at_ms = i64::MAX;
            let mut updated_at_ms = 0i64;
            let ws = snap.operations[0].workspace.clone();
            for op in &snap.operations {
                *counts.entry(op.state.as_str().to_string()).or_insert(0) += 1;
                if op.created_at_ms < created_at_ms {
                    created_at_ms = op.created_at_ms;
                }
                if op.updated_at_ms > updated_at_ms {
                    updated_at_ms = op.updated_at_ms;
                }
                for t in &op.intent.tags {
                    tags_set.insert(t.clone());
                }
            }
            if let Some(req_tag) = tag {
                if !tags_set.contains(req_tag) {
                    continue;
                }
            }
            let mut tags: Vec<String> = tags_set.into_iter().collect();
            tags.sort();
            out.push(GraphSummary {
                graph_id: gid.clone(),
                workspace: ws,
                created_at_ms,
                updated_at_ms,
                paused: paused_set.contains(&gid),
                total: snap.operations.len(),
                counts,
                tags,
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    pub fn signal_execution(
        &self,
        principal: &Principal,
        exec_id: &str,
        signal: &str,
    ) -> DscrResult<()> {
        let exec = self.store.get_execution(exec_id)?;
        let op = self.store.get_operation(&exec.op_id)?;
        if !principal.can_access(&op.created_by) {
            return Err(DscrError::PolicyDenied(format!(
                "principal '{}' cannot signal execution owned by '{}'",
                principal.id, op.created_by
            )));
        }
        let dec = self.policy.evaluate_signal(principal, &op.created_by);
        if dec.effect != PolicyEffect::Allow {
            return Err(DscrError::PolicyDenied(dec.reason));
        }
        self.supervisor.signal_execution(&exec, signal)?;
        let _ = self.store.emit_event(
            &op.workspace,
            Some(&op.graph_id),
            Some(&op.id),
            Some(exec_id),
            &principal.id,
            "execution.signalled",
            json!({ "signal": signal }),
        );
        Ok(())
    }

    pub async fn poll_events(
        &self,
        principal: &Principal,
        req: PollEventsRequest,
    ) -> DscrResult<PollEventsResponse> {
        if let Some(ref op_id) = req.op_id {
            let _ = self.get_operation_for_principal(principal, op_id)?;
        }
        let limit = req.limit.clamp(1, 1000);
        let raw_immediate = self.store.query_events(
            req.after_event,
            req.workspace.as_deref(),
            req.op_id.as_deref(),
            limit,
        )?;
        let max_seen_seq = raw_immediate
            .last()
            .map(|e| e.seq)
            .unwrap_or(req.after_event);
        let immediate: Vec<_> = raw_immediate
            .into_iter()
            .filter(|ev| self.can_access_event(principal, ev))
            .collect();
        if !immediate.is_empty() || req.timeout_ms == 0 {
            let next_cursor = immediate.last().map(|e| e.seq).unwrap_or(max_seen_seq);
            return Ok(PollEventsResponse {
                events: immediate,
                next_cursor,
                timed_out: false,
            });
        }

        let mut rx = self.store.subscribe_events();
        let deadline =
            tokio::time::Instant::now() + Duration::from_millis(req.timeout_ms.min(60_000));
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(PollEventsResponse {
                    events: vec![],
                    next_cursor: max_seen_seq,
                    timed_out: true,
                });
            }
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(ev)) => {
                    let ws_ok = req.workspace.as_deref().is_none_or(|w| w == ev.workspace);
                    let op_ok = req
                        .op_id
                        .as_deref()
                        .is_none_or(|o| ev.op_id.as_deref() == Some(o));
                    if ev.seq > req.after_event
                        && ws_ok
                        && op_ok
                        && self.can_access_event(principal, &ev)
                    {
                        let events: Vec<_> = self
                            .store
                            .query_events(
                                req.after_event,
                                req.workspace.as_deref(),
                                req.op_id.as_deref(),
                                limit,
                            )?
                            .into_iter()
                            .filter(|e| self.can_access_event(principal, e))
                            .collect();
                        let next_cursor = events.last().map(|e| e.seq).unwrap_or(ev.seq);
                        return Ok(PollEventsResponse {
                            events,
                            next_cursor,
                            timed_out: false,
                        });
                    }
                }
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                    let events: Vec<_> = self
                        .store
                        .query_events(
                            req.after_event,
                            req.workspace.as_deref(),
                            req.op_id.as_deref(),
                            limit,
                        )?
                        .into_iter()
                        .filter(|e| self.can_access_event(principal, e))
                        .collect();
                    if !events.is_empty() {
                        let next_cursor = events.last().map(|e| e.seq).unwrap_or(req.after_event);
                        return Ok(PollEventsResponse {
                            events,
                            next_cursor,
                            timed_out: false,
                        });
                    }
                }
                _ => {
                    return Ok(PollEventsResponse {
                        events: vec![],
                        next_cursor: max_seen_seq,
                        timed_out: true,
                    });
                }
            }
        }
    }
}

fn would_create_cycle_tx(
    tx: &rusqlite::Transaction<'_>,
    from_op_id: &str,
    to_op_id: &str,
) -> DscrResult<bool> {
    if from_op_id == to_op_id {
        return Ok(true);
    }
    let mut visited = HashSet::new();
    let mut stack = vec![to_op_id.to_string()];
    while let Some(curr) = stack.pop() {
        if curr == from_op_id {
            return Ok(true);
        }
        if !visited.insert(curr.clone()) {
            continue;
        }
        let mut stmt = tx
            .prepare("SELECT to_op_id FROM dependency_edges WHERE from_op_id = ?1")
            .map_err(|e| DscrError::Storage(e.to_string()))?;
        let nexts: Vec<String> = stmt
            .query_map(params![curr], |r| r.get(0))
            .map_err(|e| DscrError::Storage(e.to_string()))?
            .collect::<Result<_, _>>()
            .map_err(|e| DscrError::Storage(e.to_string()))?;
        stack.extend(nexts);
    }
    Ok(false)
}

fn principal_from_id(id: &str) -> Principal {
    if id.starts_with("human:") {
        Principal::human(id)
    } else if id.starts_with("system:") {
        Principal::system()
    } else {
        let rest = id.strip_prefix("agent:").unwrap_or(id);
        let mut parts = rest.splitn(2, ':');
        let platform = parts.next().unwrap_or("unknown");
        let session = parts.next().map(str::to_string);
        Principal::agent(platform, session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dscr_policy::PolicyConfig;

    #[tokio::test]
    async fn post_completion_continuation_evaluates_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path()).unwrap());
        let policy = Arc::new(PolicyEngine::new(PolicyConfig::default(), None));
        let engine = Engine::new(store.clone(), policy);
        let human = Principal::human("tester");

        // Submit a fast succeeding command
        let res = engine
            .submit_operation(
                &human,
                SubmitOperationRequest {
                    command: vec!["echo".into(), "step1".into()],
                    cwd: Some(dir.path().to_path_buf()),
                    workspace: Some(dir.path().to_string_lossy().into_owned()),
                    env_overrides: Default::default(),
                    interactive: false,
                    timeout_ms: Some(5000),
                    max_retries: 0,
                    pty_size: None,
                    locks: vec![],
                    allocate_port_envs: vec![],
                    wrapper: None,
                    wrappers: vec![],
                    intent: dscr_core::Intent {
                        summary: "Step 1".into(),
                        ..Default::default()
                    },
                    graph_id: None,
                    join_mode: JoinMode::All,
                    depends_on: vec![],
                    on_success: None,
                    on_failure: None,
                    reject_if_impossible: false,
                },
            )
            .unwrap();

        // Wait until step 1 finishes
        for _ in 0..50 {
            if store.get_operation(&res.operation.id).unwrap().state == OperationState::Succeeded {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            store.get_operation(&res.operation.id).unwrap().state,
            OperationState::Succeeded
        );

        // Attach continuation AFTER completion: should run immediately!
        let cont = engine
            .attach_continuation(
                &human,
                &res.operation.id,
                AttachContinuationRequest {
                    condition: EdgeCondition::OnSuccess,
                    operation: SubmitOperationRequest {
                        command: vec!["echo".into(), "step2".into()],
                        cwd: Some(dir.path().to_path_buf()),
                        workspace: Some(dir.path().to_string_lossy().into_owned()),
                        env_overrides: Default::default(),
                        interactive: false,
                        timeout_ms: Some(5000),
                        max_retries: 0,
                        pty_size: None,
                        locks: vec![],
                        allocate_port_envs: vec![],
                        wrapper: None,
                        wrappers: vec![],
                        intent: dscr_core::Intent {
                            summary: "Step 2".into(),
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
                },
            )
            .unwrap();

        for _ in 0..50 {
            if store.get_operation(&cont.operation.id).unwrap().state == OperationState::Succeeded {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            store.get_operation(&cont.operation.id).unwrap().state,
            OperationState::Succeeded
        );
    }
}
