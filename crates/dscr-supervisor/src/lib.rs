use dscr_core::{
    ActiveExecutionView, DscrError, DscrResult, Execution, ExecutionState, ExternalProcessView,
    ListeningPort, LogStream, Operation,
};
use dscr_store::Store;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc};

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
struct LiveExecution {
    pid: u32,
    pgid: u32,
    interactive: bool,
    owner_principal_id: String,
    controlled_by: Mutex<Option<String>>,
    ring_buffer: Mutex<VecDeque<u8>>,
    output_tx: broadcast::Sender<OutputFrame>,
    input_tx: Option<mpsc::Sender<InputCmd>>,
}

pub struct Supervisor {
    store: Arc<Store>,
    live: Arc<Mutex<HashMap<String, Arc<LiveExecution>>>>,
}

impl Supervisor {
    pub fn new(store: Arc<Store>) -> Self {
        Self {
            store,
            live: Arc::new(Mutex::new(HashMap::new())),
        }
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
        real_env: std::collections::BTreeMap<String, String>,
        on_settled: F,
    ) -> DscrResult<(u32, u32, Option<u64>)>
    where
        F: FnOnce(ExecutionOutcome) + Send + 'static,
    {
        if op.spec.command.is_empty() {
            return Err(DscrError::InvalidInput("command cannot be empty".into()));
        }
        if op.spec.interactive {
            self.spawn_pty(op, exec_id, real_env, on_settled)
        } else {
            self.spawn_piped(op, exec_id, real_env, on_settled)
        }
    }

    fn spawn_piped<F>(
        &self,
        op: Operation,
        exec_id: String,
        real_env: std::collections::BTreeMap<String, String>,
        on_settled: F,
    ) -> DscrResult<(u32, u32, Option<u64>)>
    where
        F: FnOnce(ExecutionOutcome) + Send + 'static,
    {
        let mut cmd = Command::new(&op.spec.command[0]);
        if op.spec.command.len() > 1 {
            cmd.args(&op.spec.command[1..]);
        }
        cmd.current_dir(&op.spec.cwd);
        for (k, v) in &real_env {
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
            .map_err(|e| DscrError::Process(format!("spawn '{}': {e}", op.spec.command[0])))?;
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
        real_env: std::collections::BTreeMap<String, String>,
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

        let mut cmd = CommandBuilder::new(&op.spec.command[0]);
        if op.spec.command.len() > 1 {
            cmd.args(&op.spec.command[1..]);
        }
        cmd.cwd(&op.spec.cwd);
        for (k, v) in &real_env {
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
        let op_id = op.id.clone();
        let eid = exec_id.clone();
        tokio::task::spawn_blocking(move || {
            let wait_res = child.wait();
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

            let controlled_by = live_guard
                .get(&exec.id)
                .and_then(|h| h.controlled_by.lock().unwrap().clone());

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
