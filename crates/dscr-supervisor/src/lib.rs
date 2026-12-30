pub mod proc_inspect;
pub mod wrappers;

pub use wrappers::{render_wrapper_command, WrapperRegistry};

use dscr_core::{
    now_ms, ActiveExecutionView, DscrError, DscrResult, Execution, ExecutionState,
    ExternalProcessView, ListeningPort, LogStream, LsofQuery, LsofResponse, Operation, Principal,
    ProcSnapshot, PsQuery, PsResponse, TopQuery, TopResponse, TrackedPidRecord, WrapperDefinition,
    WrapperMode, WrapperOutputMode, WrapperRequest,
};
use dscr_store::Store;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc, oneshot};

const RING_BUFFER_MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputFrame {
    pub exec_id: String,
    pub stream: LogStream,
    pub data: Vec<u8>,
    pub offset: u64,
}

#[derive(Debug, Clone)]
pub struct ExecutionOutcome {
    pub exec_id: String,
    pub op_id: String,
    pub state: ExecutionState,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<String>,
}

enum InputCmd {
    Write(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

#[allow(dead_code)]
pub(crate) struct LiveExecution {
    pid: u32,
    pgid: u32,
    pub(crate) sidecar_pids: Mutex<Vec<u32>>,
    interactive: bool,
    owner_principal_id: String,
    controlled_by: Mutex<Option<String>>,
    ring_buffer: Mutex<VecDeque<u8>>,
    output_tx: broadcast::Sender<OutputFrame>,
    input_tx: Option<mpsc::Sender<InputCmd>>,
}

struct TraceLaunchPlan {
    effective_command: Vec<String>,
    effective_env: BTreeMap<String, String>,
    watch_trace_file: bool,
    attach_sidecars: Vec<(WrapperDefinition, WrapperRequest)>,
}

pub struct Supervisor {
    store: Arc<Store>,
    wrappers: Arc<WrapperRegistry>,
    live: Arc<Mutex<HashMap<String, Arc<LiveExecution>>>>,
}

impl Supervisor {
    pub fn new(store: Arc<Store>) -> Self {
        Self::with_wrappers(store, Arc::new(WrapperRegistry::default()))
    }

    pub fn with_wrappers(store: Arc<Store>, wrappers: Arc<WrapperRegistry>) -> Self {
        Self {
            store,
            wrappers,
            live: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn wrappers(&self) -> &Arc<WrapperRegistry> {
        &self.wrappers
    }

    /// Reconcile any executions left in `starting`/`running` from a previous daemon lifecycle.
    pub fn reconcile_on_startup(&self) -> DscrResult<usize> {
        let active = self.store.list_active_executions(None)?;
        if active.is_empty() {
            return Ok(0);
        }
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::everything(),
        );
        let mut reconciled = 0;
        for (exec, op) in active {
            let still_alive = exec.pid.is_some_and(|pid| {
                sys.process(Pid::from_u32(pid)).is_some_and(|p| {
                    exec.proc_start_time
                        .map(|recorded| p.start_time() == recorded)
                        .unwrap_or(true)
                })
            });
            let new_exec_state = if still_alive {
                ExecutionState::OrphanedAlive
            } else {
                ExecutionState::LostDuringRestart
            };
            let _ = self.store.with_tx(|tx, emitted| {
                tx.execute(
                    "UPDATE executions SET state = ?1, ended_at_ms = CASE WHEN ?2 THEN ?3 ELSE ended_at_ms END WHERE id = ?4",
                    rusqlite::params![
                        new_exec_state.as_str(),
                        !still_alive,
                        dscr_core::now_ms(),
                        exec.id
                    ],
                )
                .map_err(|e| DscrError::Storage(e.to_string()))?;
                if !still_alive {
                    tx.execute(
                        "UPDATE operations SET state = 'failed', updated_at_ms = ?1 WHERE id = ?2 AND state = 'running'",
                        rusqlite::params![dscr_core::now_ms(), op.id],
                    )
                    .map_err(|e| DscrError::Storage(e.to_string()))?;
                }
                Store::append_event_tx(
                    tx,
                    emitted,
                    &op.workspace,
                    Some(&op.graph_id),
                    Some(&op.id),
                    Some(&exec.id),
                    "system:dscr",
                    "execution.orphaned",
                    serde_json::json!({
                        "state": new_exec_state.as_str(),
                        "pid": exec.pid,
                        "still_alive": still_alive,
                    }),
                )?;
                Ok(())
            });
            reconciled += 1;
        }
        Ok(reconciled)
    }

    pub fn spawn_execution<F>(
        &self,
        op: Operation,
        exec_id: String,
        real_env: BTreeMap<String, String>,
        on_settled: F,
    ) -> DscrResult<(u32, u32, Option<u64>)>
    where
        F: FnOnce(ExecutionOutcome) + Send + 'static,
    {
        if op.spec.command.is_empty() {
            return Err(DscrError::InvalidInput("command cannot be empty".into()));
        }
        let plan = self.build_launch_plan(&op, &exec_id, real_env)?;
        if op.spec.interactive {
            self.spawn_pty(op, exec_id, plan, on_settled)
        } else {
            self.spawn_piped(op, exec_id, plan, on_settled)
        }
    }

    fn build_launch_plan(
        &self,
        op: &Operation,
        exec_id: &str,
        real_env: BTreeMap<String, String>,
    ) -> DscrResult<TraceLaunchPlan> {
        let wrappers = op.spec.effective_wrappers();
        if wrappers.is_empty() {
            return Ok(TraceLaunchPlan {
                effective_command: op.spec.command.clone(),
                effective_env: real_env,
                watch_trace_file: false,
                attach_sidecars: Vec::new(),
            });
        }
        let trace_file = self.store.logs().path_for(exec_id, LogStream::Trace);
        let mut wrap_chain: Vec<(WrapperDefinition, WrapperRequest)> = Vec::new();
        let mut attach_sidecars: Vec<(WrapperDefinition, WrapperRequest)> = Vec::new();
        let mut watch_trace_file = false;

        for wreq in wrappers {
            let def = self.wrappers.resolve_request(&wreq, op.spec.interactive)?;
            if def.output_mode == WrapperOutputMode::File {
                watch_trace_file = true;
            }
            match def.mode {
                WrapperMode::Wrap => wrap_chain.push((def, wreq)),
                WrapperMode::Attach => attach_sidecars.push((def, wreq)),
            }
        }

        // Compose Wrap wrappers from innermost (last) to outermost (first):
        // e.g. [strace, jai_strict] -> strace -f -o <trace> -- jai -m strict -- <command>
        let mut effective_command = op.spec.command.clone();
        let mut merged_env = BTreeMap::new();
        for (def, wreq) in wrap_chain.into_iter().rev() {
            let rendered = render_wrapper_command(
                &def,
                &wreq,
                &effective_command,
                &trace_file,
                &op.spec.cwd,
                exec_id,
                &op.id,
                None,
            )?;
            effective_command = rendered.command;
            for (k, v) in rendered.env {
                merged_env.insert(k, v);
            }
        }
        for (k, v) in real_env {
            merged_env.insert(k, v);
        }

        Ok(TraceLaunchPlan {
            effective_command,
            effective_env: merged_env,
            watch_trace_file,
            attach_sidecars,
        })
    }

    fn start_attach_sidecar(
        &self,
        op: &Operation,
        exec_id: &str,
        target_pid: u32,
        def: WrapperDefinition,
        wreq: WrapperRequest,
        handle: Arc<LiveExecution>,
    ) -> Option<(oneshot::Sender<()>, oneshot::Receiver<()>)> {
        let trace_file = self.store.logs().path_for(exec_id, LogStream::Trace);
        let Ok(rendered) = render_wrapper_command(
            &def,
            &wreq,
            &op.spec.command,
            &trace_file,
            &op.spec.cwd,
            exec_id,
            &op.id,
            Some(target_pid),
        ) else {
            return None;
        };
        if rendered.command.is_empty() {
            return None;
        }
        let mut cmd = Command::new(&rendered.command[0]);
        if rendered.command.len() > 1 {
            cmd.args(&rendered.command[1..]);
        }
        cmd.current_dir(&op.spec.cwd);
        for (k, v) in &rendered.env {
            cmd.env(k, v);
        }
        cmd.stdin(std::process::Stdio::null());
        if def.output_mode == WrapperOutputMode::Stdio {
            cmd.stdout(std::process::Stdio::piped());
            cmd.stderr(std::process::Stdio::piped());
        } else {
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
        }
        #[cfg(unix)]
        {
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let Ok(mut child) = cmd.spawn() else {
            return None;
        };
        let sidecar_pid = child.id().unwrap_or(0);
        if sidecar_pid > 0 {
            handle.sidecar_pids.lock().unwrap().push(sidecar_pid);
        }

        if def.output_mode == WrapperOutputMode::Stdio {
            if let Some(mut out) = child.stdout.take() {
                let store = self.store.clone();
                let eid = exec_id.to_string();
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    while let Ok(n) = out.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        if let Ok(total) = store.logs().append(&eid, LogStream::Trace, &buf[..n]) {
                            let _ = store.update_execution_bytes(&eid, LogStream::Trace, total);
                        }
                    }
                });
            }
            if let Some(mut err) = child.stderr.take() {
                let store = self.store.clone();
                let eid = exec_id.to_string();
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    while let Ok(n) = err.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        if let Ok(total) = store.logs().append(&eid, LogStream::Trace, &buf[..n]) {
                            let _ = store.update_execution_bytes(&eid, LogStream::Trace, total);
                        }
                    }
                });
            }
        }

        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let store = self.store.clone();
        let eid = exec_id.to_string();
        tokio::spawn(async move {
            tokio::select! {
                _ = child.wait() => {}
                _ = stop_rx => {
                    if sidecar_pid > 0 {
                        let _ = send_signal_pgid(sidecar_pid, "SIGINT");
                    }
                    if tokio::time::timeout(std::time::Duration::from_millis(1500), child.wait()).await.is_err() {
                        if sidecar_pid > 0 {
                            let _ = send_signal_pgid(sidecar_pid, "SIGTERM");
                        }
                        if tokio::time::timeout(std::time::Duration::from_millis(500), child.wait()).await.is_err() {
                            if sidecar_pid > 0 {
                                let _ = send_signal_pgid(sidecar_pid, "SIGKILL");
                            }
                            let _ = child.wait().await;
                        }
                    }
                }
            }
            sync_trace_bytes(&store, &eid);
            let _ = done_tx.send(());
        });
        Some((stop_tx, done_rx))
    }

    fn spawn_trace_file_watcher(&self, exec_id: String) {
        let store = self.store.clone();
        let live_map = self.live.clone();
        tokio::spawn(async move {
            let mut last_len = 0u64;
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if let Ok(len) = store.logs().len(&exec_id, LogStream::Trace) {
                    if len != last_len {
                        last_len = len;
                        let _ = store.update_execution_bytes(&exec_id, LogStream::Trace, len);
                    }
                }
                if !live_map.lock().unwrap().contains_key(&exec_id) {
                    sync_trace_bytes(&store, &exec_id);
                    break;
                }
            }
        });
    }

    fn spawn_pid_tracker(
        &self,
        exec_id: String,
        op_id: String,
        root_pid: u32,
        handle: Arc<LiveExecution>,
    ) {
        if root_pid == 0 {
            return;
        }
        let sidecars = handle.sidecar_pids.lock().unwrap().clone();
        let ts = now_ms();
        let _ = self.store.upsert_execution_pid(&TrackedPidRecord {
            exec_id: exec_id.clone(),
            op_id: op_id.clone(),
            pid: root_pid,
            ppid: Some(std::process::id()),
            role: "root".into(),
            comm: String::new(),
            proc_start_time: lookup_proc_start_time(root_pid),
            first_seen_ms: ts,
            last_seen_ms: ts,
            alive: true,
        });
        for spid in sidecars {
            let _ = self.store.upsert_execution_pid(&TrackedPidRecord {
                exec_id: exec_id.clone(),
                op_id: op_id.clone(),
                pid: spid,
                ppid: Some(std::process::id()),
                role: "sidecar".into(),
                comm: String::new(),
                proc_start_time: lookup_proc_start_time(spid),
                first_seen_ms: ts,
                last_seen_ms: ts,
                alive: true,
            });
        }
        let store = self.store.clone();
        let live_map = self.live.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if !live_map.lock().unwrap().contains_key(&exec_id) {
                    let _ = store.mark_execution_pids_dead(&exec_id, &[], now_ms());
                    break;
                }
                let spids = handle.sidecar_pids.lock().unwrap().clone();
                let st = store.clone();
                let eid = exec_id.clone();
                let oid = op_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    proc_inspect::snapshot_execution_pid_tree(&st, &eid, &oid, root_pid, &spids);
                })
                .await;
            }
        });
    }

    fn spawn_piped<F>(
        &self,
        op: Operation,
        exec_id: String,
        plan: TraceLaunchPlan,
        on_settled: F,
    ) -> DscrResult<(u32, u32, Option<u64>)>
    where
        F: FnOnce(ExecutionOutcome) + Send + 'static,
    {
        let mut cmd = Command::new(&plan.effective_command[0]);
        if plan.effective_command.len() > 1 {
            cmd.args(&plan.effective_command[1..]);
        }
        cmd.current_dir(&op.spec.cwd);
        for (k, v) in &plan.effective_env {
            cmd.env(k, v);
        }
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        #[cfg(unix)]
        {
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| DscrError::Process(format!("spawn '{}': {e}", plan.effective_command[0])))?;
        let pid = child.id().unwrap_or(0);
        let pgid = pid;
        let proc_start_time = lookup_proc_start_time(pid);

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdin = child.stdin.take();

        let (output_tx, _) = broadcast::channel(512);
        let (input_tx, mut input_rx) = mpsc::channel::<InputCmd>(64);

        let handle = Arc::new(LiveExecution {
            pid,
            pgid,
            sidecar_pids: Mutex::new(Vec::new()),
            interactive: false,
            owner_principal_id: op.created_by.clone(),
            controlled_by: Mutex::new(None),
            ring_buffer: Mutex::new(VecDeque::with_capacity(8192)),
            output_tx: output_tx.clone(),
            input_tx: Some(input_tx),
        });
        self.live
            .lock()
            .unwrap()
            .insert(exec_id.clone(), handle.clone());

        let sidecar_ctrls: Vec<_> = plan
            .attach_sidecars
            .into_iter()
            .filter_map(|(def, wreq)| {
                self.start_attach_sidecar(&op, &exec_id, pid, def, wreq, handle.clone())
            })
            .collect();
        let has_trace = plan.watch_trace_file || !sidecar_ctrls.is_empty();
        if plan.watch_trace_file {
            self.spawn_trace_file_watcher(exec_id.clone());
        }
        self.spawn_pid_tracker(exec_id.clone(), op.id.clone(), pid, handle.clone());

        if let Some(mut child_stdin) = stdin {
            tokio::spawn(async move {
                while let Some(cmd) = input_rx.recv().await {
                    if let InputCmd::Write(bytes) = cmd {
                        if child_stdin.write_all(&bytes).await.is_err() {
                            break;
                        }
                        let _ = child_stdin.flush().await;
                    }
                }
            });
        }

        if let Some(mut out) = stdout {
            let store = self.store.clone();
            let eid = exec_id.clone();
            let h = handle.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                while let Ok(n) = out.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let slice = &buf[..n];
                    let total = store
                        .logs()
                        .append(&eid, LogStream::Stdout, slice)
                        .unwrap_or(0);
                    let _ = store.update_execution_bytes(&eid, LogStream::Stdout, total);
                    push_ring(&h.ring_buffer, slice);
                    let _ = h.output_tx.send(OutputFrame {
                        exec_id: eid.clone(),
                        stream: LogStream::Stdout,
                        data: slice.to_vec(),
                        offset: total.saturating_sub(n as u64),
                    });
                }
            });
        }

        if let Some(mut err) = stderr {
            let store = self.store.clone();
            let eid = exec_id.clone();
            let h = handle.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                while let Ok(n) = err.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let slice = &buf[..n];
                    let total = store
                        .logs()
                        .append(&eid, LogStream::Stderr, slice)
                        .unwrap_or(0);
                    let _ = store.update_execution_bytes(&eid, LogStream::Stderr, total);
                    push_ring(&h.ring_buffer, slice);
                    let _ = h.output_tx.send(OutputFrame {
                        exec_id: eid.clone(),
                        stream: LogStream::Stderr,
                        data: slice.to_vec(),
                        offset: total.saturating_sub(n as u64),
                    });
                }
            });
        }

        let live_map = self.live.clone();
        let store_for_wait = self.store.clone();
        let timeout_ms = op.spec.timeout_ms;
        let op_id = op.id.clone();
        let eid = exec_id.clone();
        tokio::spawn(async move {
            let mut timed_out = false;
            let status_res = if let Some(ms) = timeout_ms {
                match tokio::time::timeout(std::time::Duration::from_millis(ms), child.wait()).await
                {
                    Ok(r) => r,
                    Err(_) => {
                        timed_out = true;
                        let _ = send_signal_pgid(pgid, "SIGTERM");
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        let _ = send_signal_pgid(pgid, "SIGKILL");
                        child.wait().await
                    }
                }
            } else {
                child.wait().await
            };

            for (stop_tx, done_rx) in sidecar_ctrls {
                let _ = stop_tx.send(());
                let _ = tokio::time::timeout(std::time::Duration::from_secs(3), done_rx).await;
            }
            if has_trace {
                sync_trace_bytes(&store_for_wait, &eid);
            }
            let _ = store_for_wait.mark_execution_pids_dead(&eid, &[], now_ms());
            live_map.lock().unwrap().remove(&eid);
            let outcome = match status_res {
                Ok(status) => {
                    let code = status.code();
                    let state = if timed_out {
                        ExecutionState::TimedOut
                    } else if status.success() {
                        ExecutionState::Succeeded
                    } else if code.is_none() {
                        ExecutionState::Killed
                    } else {
                        ExecutionState::Failed
                    };
                    ExecutionOutcome {
                        exec_id: eid,
                        op_id,
                        state,
                        exit_code: code,
                        exit_signal: signal_from_status(&status),
                    }
                }
                Err(_) => ExecutionOutcome {
                    exec_id: eid,
                    op_id,
                    state: ExecutionState::Failed,
                    exit_code: None,
                    exit_signal: None,
                },
            };
            on_settled(outcome);
        });

        Ok((pid, pgid, proc_start_time))
    }

    fn spawn_pty<F>(
        &self,
        op: Operation,
        exec_id: String,
        plan: TraceLaunchPlan,
        on_settled: F,
    ) -> DscrResult<(u32, u32, Option<u64>)>
    where
        F: FnOnce(ExecutionOutcome) + Send + 'static,
    {
        let (cols, rows) = op.spec.pty_size.unwrap_or((120, 32));
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| DscrError::Process(format!("openpty: {e}")))?;

        let mut cmd = CommandBuilder::new(&plan.effective_command[0]);
        if plan.effective_command.len() > 1 {
            cmd.args(&plan.effective_command[1..]);
        }
        cmd.cwd(&op.spec.cwd);
        for (k, v) in &plan.effective_env {
            cmd.env(k, v);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| DscrError::Process(format!("pty spawn: {e}")))?;
        drop(pair.slave);

        let pid = child.process_id().unwrap_or(0);
        let pgid = pid;
        let proc_start_time = lookup_proc_start_time(pid);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| DscrError::Process(format!("pty reader: {e}")))?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|e| DscrError::Process(format!("pty writer: {e}")))?;
        let master = pair.master;

        let (output_tx, _) = broadcast::channel(512);
        let (input_tx, mut input_rx) = mpsc::channel::<InputCmd>(64);

        let handle = Arc::new(LiveExecution {
            pid,
            pgid,
            sidecar_pids: Mutex::new(Vec::new()),
            interactive: true,
            owner_principal_id: op.created_by.clone(),
            controlled_by: Mutex::new(None),
            ring_buffer: Mutex::new(VecDeque::with_capacity(16384)),
            output_tx: output_tx.clone(),
            input_tx: Some(input_tx),
        });
        self.live
            .lock()
            .unwrap()
            .insert(exec_id.clone(), handle.clone());

        let sidecar_ctrls: Vec<_> = plan
            .attach_sidecars
            .into_iter()
            .filter_map(|(def, wreq)| {
                self.start_attach_sidecar(&op, &exec_id, pid, def, wreq, handle.clone())
            })
            .collect();
        let has_trace = plan.watch_trace_file || !sidecar_ctrls.is_empty();
        if plan.watch_trace_file {
            self.spawn_trace_file_watcher(exec_id.clone());
        }
        self.spawn_pid_tracker(exec_id.clone(), op.id.clone(), pid, handle.clone());

        // Blocking writer + resize thread
        tokio::task::spawn_blocking(move || {
            while let Some(cmd) = input_rx.blocking_recv() {
                match cmd {
                    InputCmd::Write(bytes) => {
                        if writer.write_all(&bytes).is_err() {
                            break;
                        }
                        let _ = writer.flush();
                    }
                    InputCmd::Resize { cols, rows } => {
                        let _ = master.resize(PtySize {
                            rows,
                            cols,
                            pixel_width: 0,
                            pixel_height: 0,
                        });
                    }
                }
            }
        });

        // Blocking reader thread
        {
            let store = self.store.clone();
            let eid = exec_id.clone();
            let h = handle.clone();
            tokio::task::spawn_blocking(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let slice = &buf[..n];
                            let total = store
                                .logs()
                                .append(&eid, LogStream::Pty, slice)
                                .unwrap_or(0);
                            let _ = store.update_execution_bytes(&eid, LogStream::Pty, total);
                            push_ring(&h.ring_buffer, slice);
                            let _ = h.output_tx.send(OutputFrame {
                                exec_id: eid.clone(),
                                stream: LogStream::Pty,
                                data: slice.to_vec(),
                                offset: total.saturating_sub(n as u64),
                            });
                        }
                        Err(_) => break,
                    }
                }
            });
        }

        // Blocking waiter thread
        let live_map = self.live.clone();
        let store_for_wait = self.store.clone();
        let op_id = op.id.clone();
        let eid = exec_id.clone();
        tokio::task::spawn_blocking(move || {
            let wait_res = child.wait();
            for (stop_tx, done_rx) in sidecar_ctrls {
                let _ = stop_tx.send(());
                let _ = done_rx.blocking_recv();
            }
            if has_trace {
                sync_trace_bytes(&store_for_wait, &eid);
            }
            let _ = store_for_wait.mark_execution_pids_dead(&eid, &[], now_ms());
            live_map.lock().unwrap().remove(&eid);
            let outcome = match wait_res {
                Ok(status) => {
                    let code = status.exit_code() as i32;
                    let state = if status.success() {
                        ExecutionState::Succeeded
                    } else {
                        ExecutionState::Failed
                    };
                    ExecutionOutcome {
                        exec_id: eid,
                        op_id,
                        state,
                        exit_code: Some(code),
                        exit_signal: status.signal().map(str::to_string),
                    }
                }
                Err(_) => ExecutionOutcome {
                    exec_id: eid,
                    op_id,
                    state: ExecutionState::Failed,
                    exit_code: None,
                    exit_signal: None,
                },
            };
            on_settled(outcome);
        });

        Ok((pid, pgid, proc_start_time))
    }

    pub fn subscribe_output(
        &self,
        exec_id: &str,
    ) -> DscrResult<(Vec<u8>, broadcast::Receiver<OutputFrame>, bool)> {
        let map = self.live.lock().unwrap();
        let h = map
            .get(exec_id)
            .ok_or_else(|| DscrError::NotFound(format!("live execution {exec_id}")))?;
        let replay: Vec<u8> = h.ring_buffer.lock().unwrap().iter().copied().collect();
        Ok((replay, h.output_tx.subscribe(), h.interactive))
    }

    pub async fn write_input(
        &self,
        exec_id: &str,
        principal_id: &str,
        is_human: bool,
        bytes: Vec<u8>,
    ) -> DscrResult<()> {
        let tx = {
            let map = self.live.lock().unwrap();
            let h = map
                .get(exec_id)
                .ok_or_else(|| DscrError::NotFound(format!("live execution {exec_id}")))?;
            let ctrl = h.controlled_by.lock().unwrap();
            if let Some(ref holder) = *ctrl {
                if holder != principal_id && !is_human {
                    return Err(DscrError::Locked(format!(
                        "execution {exec_id} is currently controlled by {holder}"
                    )));
                }
            } else if !is_human && principal_id != h.owner_principal_id {
                return Err(DscrError::Unauthorized(format!(
                    "only owner {} or a human may write input",
                    h.owner_principal_id
                )));
            }
            h.input_tx.clone()
        };
        if let Some(tx) = tx {
            tx.send(InputCmd::Write(bytes))
                .await
                .map_err(|_| DscrError::Process("stdin/pty channel closed".into()))?;
            Ok(())
        } else {
            Err(DscrError::Process("execution does not accept input".into()))
        }
    }

    pub async fn resize_pty(&self, exec_id: &str, cols: u16, rows: u16) -> DscrResult<()> {
        let tx = {
            let map = self.live.lock().unwrap();
            let h = map
                .get(exec_id)
                .ok_or_else(|| DscrError::NotFound(format!("live execution {exec_id}")))?;
            h.input_tx.clone()
        };
        if let Some(tx) = tx {
            let _ = tx.send(InputCmd::Resize { cols, rows }).await;
        }
        Ok(())
    }

    pub fn take_control(&self, exec_id: &str, principal_id: &str) -> DscrResult<()> {
        let map = self.live.lock().unwrap();
        let h = map
            .get(exec_id)
            .ok_or_else(|| DscrError::NotFound(format!("live execution {exec_id}")))?;
        *h.controlled_by.lock().unwrap() = Some(principal_id.to_string());
        Ok(())
    }

    pub fn release_control(&self, exec_id: &str) -> DscrResult<()> {
        let map = self.live.lock().unwrap();
        let h = map
            .get(exec_id)
            .ok_or_else(|| DscrError::NotFound(format!("live execution {exec_id}")))?;
        *h.controlled_by.lock().unwrap() = None;
        Ok(())
    }

    pub fn signal_execution(&self, exec: &Execution, signal: &str) -> DscrResult<()> {
        let pgid = exec
            .pgid
            .or(exec.pid)
            .ok_or_else(|| DscrError::Process("execution has no recorded PID".into()))?;
        send_signal_pgid(pgid, signal)
    }

    pub fn inspect_proc<F>(
        &self,
        principal: &Principal,
        pid: u32,
        include_env: bool,
        redact_env: F,
    ) -> DscrResult<ProcSnapshot>
    where
        F: FnOnce(&BTreeMap<String, String>) -> BTreeMap<String, String>,
    {
        proc_inspect::inspect_proc(&self.store, &self.live, principal, pid, include_env, redact_env)
    }

    pub fn query_ps(&self, principal: &Principal, query: &PsQuery) -> DscrResult<PsResponse> {
        proc_inspect::query_ps(&self.store, &self.live, principal, query)
    }

    pub fn query_top(&self, principal: &Principal, query: &TopQuery) -> DscrResult<TopResponse> {
        proc_inspect::query_top(&self.store, &self.live, principal, query)
    }

    pub fn query_lsof(&self, principal: &Principal, query: &LsofQuery) -> DscrResult<LsofResponse> {
        proc_inspect::query_lsof(&self.store, &self.live, principal, query)
    }

    pub fn refresh_execution_pids(&self, exec_id: &str) -> DscrResult<Vec<TrackedPidRecord>> {
        let exec = self.store.get_execution(exec_id)?;
        if exec.state.is_active() {
            if let Some(root_pid) = exec.pid {
                let spids = self
                    .live
                    .lock()
                    .unwrap()
                    .get(exec_id)
                    .map(|h| h.sidecar_pids.lock().unwrap().clone())
                    .unwrap_or_default();
                proc_inspect::snapshot_execution_pid_tree(
                    &self.store,
                    exec_id,
                    &exec.op_id,
                    root_pid,
                    &spids,
                );
            }
        }
        self.store.list_execution_pids(exec_id)
    }

    pub fn enrich_active_and_external(
        &self,
        workspace: &str,
        active_pairs: Vec<(Execution, Operation)>,
        include_external: bool,
    ) -> (Vec<ActiveExecutionView>, Vec<ExternalProcessView>) {
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::everything(),
        );

        // Map PID -> listening ports
        let mut ports_by_pid: HashMap<u32, Vec<ListeningPort>> = HashMap::new();
        if let Ok(list) = listeners::get_all() {
            for l in list {
                let lp = ListeningPort {
                    protocol: format!("{:?}", l.protocol).to_ascii_lowercase(),
                    address: l.socket.ip().to_string(),
                    port: l.socket.port(),
                    pid: l.process.pid,
                };
                ports_by_pid.entry(l.process.pid).or_default().push(lp);
            }
        }

        // Build parent -> children map
        let mut children_by_ppid: HashMap<u32, Vec<u32>> = HashMap::new();
        for (pid, proc_) in sys.processes() {
            if let Some(ppid) = proc_.parent() {
                children_by_ppid
                    .entry(ppid.as_u32())
                    .or_default()
                    .push(pid.as_u32());
            }
        }

        let mut supervised_pids = HashSet::new();
        let live_guard = self.live.lock().unwrap();
        let mut active_views = Vec::with_capacity(active_pairs.len());

        for (exec, op) in active_pairs {
            let mut child_pids = Vec::new();
            let mut listening_ports = Vec::new();
            let mut memory_bytes = 0u64;
            let mut cpu_percent = 0f32;

            if let Some(root_pid) = exec.pid {
                let mut stack = vec![root_pid];
                let mut seen = HashSet::new();
                while let Some(p) = stack.pop() {
                    if !seen.insert(p) {
                        continue;
                    }
                    supervised_pids.insert(p);
                    if p != root_pid {
                        child_pids.push(p);
                    }
                    if let Some(info) = sys.process(Pid::from_u32(p)) {
                        memory_bytes += info.memory();
                        cpu_percent += info.cpu_usage();
                    }
                    if let Some(ps) = ports_by_pid.get(&p) {
                        listening_ports.extend(ps.iter().cloned());
                    }
                    if let Some(kids) = children_by_ppid.get(&p) {
                        stack.extend(kids.iter().copied());
                    }
                }
            }

            let (controlled_by, sidecar_pids) = live_guard
                .get(&exec.id)
                .map(|h| {
                    (
                        h.controlled_by.lock().unwrap().clone(),
                        h.sidecar_pids.lock().unwrap().clone(),
                    )
                })
                .unwrap_or((None, Vec::new()));
            for spid in sidecar_pids {
                supervised_pids.insert(spid);
            }

            active_views.push(ActiveExecutionView {
                execution: exec,
                operation: op,
                child_pids,
                listening_ports,
                memory_bytes,
                cpu_percent,
                controlled_by,
            });
        }
        drop(live_guard);

        let mut external = Vec::new();
        if include_external {
            let ws_path = Path::new(workspace);
            let self_pid = std::process::id();
            for (pid, proc_) in sys.processes() {
                // Skip OS kernel/user threads (e.g. Linux tokio-rt-worker TIDs)
                if proc_.thread_kind().is_some() {
                    continue;
                }
                let p = pid.as_u32();
                if p == self_pid || supervised_pids.contains(&p) {
                    continue;
                }
                let cwd_matches = proc_
                    .cwd()
                    .is_some_and(|c| c == ws_path || c.starts_with(ws_path));
                let has_ports = ports_by_pid.contains_key(&p);
                if cwd_matches {
                    external.push(ExternalProcessView {
                        pid: p,
                        name: proc_.name().to_string_lossy().into_owned(),
                        command: proc_
                            .cmd()
                            .iter()
                            .map(|s| s.to_string_lossy().into_owned())
                            .collect(),
                        cwd: proc_.cwd().map(|c| c.to_string_lossy().into_owned()),
                        listening_ports: if has_ports {
                            ports_by_pid.get(&p).cloned().unwrap_or_default()
                        } else {
                            vec![]
                        },
                        attribution: "unmanaged_os_process".into(),
                    });
                }
            }
        }

        (active_views, external)
    }
}

fn sync_trace_bytes(store: &Store, exec_id: &str) {
    if let Ok(len) = store.logs().len(exec_id, LogStream::Trace) {
        let _ = store.update_execution_bytes(exec_id, LogStream::Trace, len);
    }
}

fn push_ring(ring: &Mutex<VecDeque<u8>>, bytes: &[u8]) {
    let mut g = ring.lock().unwrap();
    for &b in bytes {
        if g.len() >= RING_BUFFER_MAX_BYTES {
            g.pop_front();
        }
        g.push_back(b);
    }
}

fn lookup_proc_start_time(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    let mut sys = System::new();
    let p = Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[p]),
        false,
        ProcessRefreshKind::everything(),
    );
    sys.process(p).map(|info| info.start_time())
}

#[cfg(unix)]
fn signal_from_status(status: &std::process::ExitStatus) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    status.signal().map(|s| format!("SIG({s})"))
}

#[cfg(not(unix))]
fn signal_from_status(_status: &std::process::ExitStatus) -> Option<String> {
    None
}

#[cfg(unix)]
pub fn send_signal_pgid(pgid: u32, signal: &str) -> DscrResult<()> {
    let sig = match signal.to_ascii_uppercase().as_str() {
        "SIGINT" | "INT" => libc::SIGINT,
        "SIGTERM" | "TERM" => libc::SIGTERM,
        "SIGKILL" | "KILL" => libc::SIGKILL,
        "SIGHUP" | "HUP" => libc::SIGHUP,
        "SIGUSR1" | "USR1" => libc::SIGUSR1,
        "SIGUSR2" | "USR2" => libc::SIGUSR2,
        other => {
            return Err(DscrError::InvalidInput(format!(
                "unsupported signal: {other}"
            )))
        }
    };
    let rc = unsafe { libc::kill(-(pgid as libc::pid_t), sig) };
    if rc != 0 {
        // Fallback to single PID if process is not a group leader
        let rc2 = unsafe { libc::kill(pgid as libc::pid_t, sig) };
        if rc2 != 0 {
            return Err(DscrError::Process(format!(
                "kill failed: {}",
                std::io::Error::last_os_error()
            )));
        }
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn send_signal_pgid(pgid: u32, _signal: &str) -> DscrResult<()> {
    let mut sys = System::new();
    let p = Pid::from_u32(pgid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[p]),
        false,
        ProcessRefreshKind::everything(),
    );
    if let Some(proc_) = sys.process(p) {
        proc_.kill();
        Ok(())
    } else {
        Err(DscrError::Process(format!("process {pgid} not found")))
    }
}
