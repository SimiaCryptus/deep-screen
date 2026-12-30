use crate::LiveExecution;
use dscr_core::{
    now_ms, DscrError, DscrResult, Execution, ListeningPort, LsofEntry, LsofQuery, LsofResponse,
    Operation, PidAttribution, Principal, ProcIoStats, ProcLimitEntry, ProcSnapshot,
    ProcStatSummary, PsEntry, PsQuery, PsResponse, SocketEndpointInfo, SystemSummary, TopQuery,
    TopResponse, TrackedPidRecord,
};
use dscr_store::Store;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::{Arc, Mutex};
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind,
    System,
};

/// Refresh and correlate all active supervised executions' process trees (root, sidecar, children)
/// with the persistent `execution_pids` table, returning a live `PID -> PidAttribution` map.
pub(crate) fn build_pid_attribution_map(
    store: &Store,
    live: &Mutex<HashMap<String, Arc<LiveExecution>>>,
    sys: &System,
) -> HashMap<u32, PidAttribution> {
    let mut map: HashMap<u32, PidAttribution> = HashMap::new();
    let active_pairs: Vec<(Execution, Operation)> =
        store.list_active_executions(None).unwrap_or_default();

    // Build parent -> children map from sysinfo
    let mut children_by_ppid: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, proc_) in sys.processes() {
        if proc_.thread_kind().is_some() {
            continue;
        }
        if let Some(ppid) = proc_.parent() {
            children_by_ppid
                .entry(ppid.as_u32())
                .or_default()
                .push(pid.as_u32());
        }
    }

    let sidecars_by_exec: HashMap<String, Vec<u32>> = {
        let guard = live.lock().unwrap();
        guard
            .iter()
            .map(|(eid, h)| (eid.clone(), h.sidecar_pids.lock().unwrap().clone()))
            .collect()
    };

    let ts = now_ms();
    for (exec, op) in &active_pairs {
        let mut alive_pids: Vec<u32> = Vec::new();
        if let Some(root_pid) = exec.pid {
            let mut stack = vec![root_pid];
            let mut seen = HashSet::new();
            while let Some(p) = stack.pop() {
                if !seen.insert(p) {
                    continue;
                }
                let role = if p == root_pid { "root" } else { "child" };
                let info = sys.process(Pid::from_u32(p));
                if let Some(proc_info) = info {
                    alive_pids.push(p);
                    let _ = store.upsert_execution_pid(&TrackedPidRecord {
                        exec_id: exec.id.clone(),
                        op_id: op.id.clone(),
                        pid: p,
                        ppid: proc_info.parent().map(|pp| pp.as_u32()),
                        role: role.into(),
                        comm: proc_info.name().to_string_lossy().into_owned(),
                        proc_start_time: Some(proc_info.start_time()),
                        first_seen_ms: ts,
                        last_seen_ms: ts,
                        alive: true,
                    });
                }
                map.insert(
                    p,
                    PidAttribution {
                        managed: true,
                        role: role.into(),
                        exec_id: Some(exec.id.clone()),
                        op_id: Some(op.id.clone()),
                        graph_id: Some(op.graph_id.clone()),
                        workspace: Some(op.workspace.clone()),
                        created_by: Some(op.created_by.clone()),
                        wrapper_id: exec.wrapper_id.clone(),
                        wrapper_ids: exec.wrapper_ids.clone(),
                    },
                );
                if let Some(kids) = children_by_ppid.get(&p) {
                    stack.extend(kids.iter().copied());
                }
            }
        }
        if let Some(spids) = sidecars_by_exec.get(&exec.id) {
            for &spid in spids {
                if let Some(proc_info) = sys.process(Pid::from_u32(spid)) {
                    alive_pids.push(spid);
                    let _ = store.upsert_execution_pid(&TrackedPidRecord {
                        exec_id: exec.id.clone(),
                        op_id: op.id.clone(),
                        pid: spid,
                        ppid: proc_info.parent().map(|pp| pp.as_u32()),
                        role: "sidecar".into(),
                        comm: proc_info.name().to_string_lossy().into_owned(),
                        proc_start_time: Some(proc_info.start_time()),
                        first_seen_ms: ts,
                        last_seen_ms: ts,
                        alive: true,
                    });
                }
                map.insert(
                    spid,
                    PidAttribution {
                        managed: true,
                        role: "sidecar".into(),
                        exec_id: Some(exec.id.clone()),
                        op_id: Some(op.id.clone()),
                        graph_id: Some(op.graph_id.clone()),
                        workspace: Some(op.workspace.clone()),
                        created_by: Some(op.created_by.clone()),
                        wrapper_id: exec.wrapper_id.clone(),
                        wrapper_ids: exec.wrapper_ids.clone(),
                    },
                );
            }
        }
        let _ = store.mark_execution_pids_dead(&exec.id, &alive_pids, ts);
    }

    // Also include any previously persisted active PID attributions not already in map
    if let Ok(persisted) = store.list_active_tracked_pid_attributions() {
        for (pid, attr) in persisted {
            map.entry(pid).or_insert(attr);
        }
    }

    map
}

pub(crate) fn snapshot_execution_pid_tree(
    store: &Store,
    exec_id: &str,
    op_id: &str,
    root_pid: u32,
    sidecar_pids: &[u32],
) {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing(),
    );

    let mut children_by_ppid: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, proc_) in sys.processes() {
        if proc_.thread_kind().is_some() {
            continue;
        }
        if let Some(ppid) = proc_.parent() {
            children_by_ppid
                .entry(ppid.as_u32())
                .or_default()
                .push(pid.as_u32());
        }
    }

    let ts = now_ms();
    let mut alive_pids = Vec::new();
    let mut stack = vec![root_pid];
    let mut seen = HashSet::new();
    while let Some(p) = stack.pop() {
        if !seen.insert(p) {
            continue;
        }
        if let Some(info) = sys.process(Pid::from_u32(p)) {
            alive_pids.push(p);
            let _ = store.upsert_execution_pid(&TrackedPidRecord {
                exec_id: exec_id.to_string(),
                op_id: op_id.to_string(),
                pid: p,
                ppid: info.parent().map(|pp| pp.as_u32()),
                role: if p == root_pid { "root" } else { "child" }.into(),
                comm: info.name().to_string_lossy().into_owned(),
                proc_start_time: Some(info.start_time()),
                first_seen_ms: ts,
                last_seen_ms: ts,
                alive: true,
            });
        }
        if let Some(kids) = children_by_ppid.get(&p) {
            stack.extend(kids.iter().copied());
        }
    }
    for &spid in sidecar_pids {
        if let Some(info) = sys.process(Pid::from_u32(spid)) {
            alive_pids.push(spid);
            let _ = store.upsert_execution_pid(&TrackedPidRecord {
                exec_id: exec_id.to_string(),
                op_id: op_id.to_string(),
                pid: spid,
                ppid: info.parent().map(|pp| pp.as_u32()),
                role: "sidecar".into(),
                comm: info.name().to_string_lossy().into_owned(),
                proc_start_time: Some(info.start_time()),
                first_seen_ms: ts,
                last_seen_ms: ts,
                alive: true,
            });
        }
    }
    let _ = store.mark_execution_pids_dead(exec_id, &alive_pids, ts);
}

fn can_principal_view_attribution(principal: &Principal, attr: &PidAttribution) -> bool {
    if principal.is_human() {
        return true;
    }
    if attr.managed {
        return attr
            .created_by
            .as_deref()
            .is_some_and(|owner| principal.can_access(owner));
    }
    // Option B: allow scoped agents read-only inspection of unmanaged host processes
    // (consistent with `inspect_environment`'s `external_observed`), while strictly
    // isolating other principals' managed executions.
    principal.has_scope("inspect") || principal.has_scope("proc:read")
}

/// Inspect `/proc/<pid>` data (with graceful cross-platform fallback via `sysinfo`),
/// redacting `environ` through `redact_env` when requested.
pub(crate) fn inspect_proc<F>(
    store: &Store,
    live: &Mutex<HashMap<String, Arc<LiveExecution>>>,
    principal: &Principal,
    pid: u32,
    include_env: bool,
    redact_env: F,
) -> DscrResult<ProcSnapshot>
where
    F: FnOnce(&BTreeMap<String, String>) -> BTreeMap<String, String>,
{
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::everything(),
    );
    let attr_map = build_pid_attribution_map(store, live, &sys);
    let attribution = attr_map
        .get(&pid)
        .cloned()
        .or_else(|| store.lookup_pid_attribution(pid).ok().flatten())
        .unwrap_or_else(PidAttribution::unmanaged);

    if !can_principal_view_attribution(principal, &attribution) {
        return Err(DscrError::PolicyDenied(format!(
            "principal '{}' cannot inspect process {pid}",
            principal.id
        )));
    }
    if include_env && !principal.is_human() && !attribution.managed {
        return Err(DscrError::PolicyDenied(format!(
            "principal '{}' cannot read /proc/{pid}/environ of unmanaged OS process {pid}",
            principal.id
        )));
    }

    let proc_dir = Path::new("/proc").join(pid.to_string());
    let proc_info = sys.process(Pid::from_u32(pid));
    if !proc_dir.is_dir() && proc_info.is_none() {
        return Err(DscrError::NotFound(format!("process {pid} not found")));
    }

    let comm = fs::read_to_string(proc_dir.join("comm"))
        .map(|s| s.trim_end_matches(['\n', '\r']).to_string())
        .ok()
        .or_else(|| proc_info.map(|p| p.name().to_string_lossy().into_owned()))
        .unwrap_or_default();

    let command = read_proc_cmdline(&proc_dir).unwrap_or_else(|| {
        proc_info
            .map(|p| {
                p.cmd()
                    .iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    });

    let exe = fs::read_link(proc_dir.join("exe"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| proc_info.and_then(|p| p.exe().map(|e| e.to_string_lossy().into_owned())));

    let cwd = fs::read_link(proc_dir.join("cwd"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| proc_info.and_then(|p| p.cwd().map(|c| c.to_string_lossy().into_owned())));

    let stat = read_proc_stat(&proc_dir);
    let status = read_proc_status(&proc_dir);
    let io = read_proc_io(&proc_dir);
    let limits = read_proc_limits(&proc_dir);
    let cgroup = fs::read_to_string(proc_dir.join("cgroup"))
        .map(|raw| raw.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let oom_score = fs::read_to_string(proc_dir.join("oom_score"))
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok());
    let oom_score_adj = fs::read_to_string(proc_dir.join("oom_score_adj"))
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok());
    let fd_count = count_dir_entries(&proc_dir.join("fd"));
    let thread_ids = read_thread_ids(&proc_dir);

    let environ = if include_env {
        read_proc_environ(&proc_dir).map(|env_map| redact_env(&env_map))
    } else {
        None
    };

    Ok(ProcSnapshot {
        pid,
        captured_at_ms: now_ms(),
        alive: true,
        comm,
        command,
        exe,
        cwd,
        stat,
        status,
        io,
        limits,
        cgroup,
        oom_score,
        oom_score_adj,
        fd_count,
        thread_ids,
        environ,
        attribution,
    })
}

/// Build `ps`-style process summaries correlated with Deep Screen executions.
pub(crate) fn query_ps(
    store: &Store,
    live: &Mutex<HashMap<String, Arc<LiveExecution>>>,
    principal: &Principal,
    query: &PsQuery,
) -> DscrResult<PsResponse> {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_memory(MemoryRefreshKind::everything())
            .with_processes(ProcessRefreshKind::everything()),
    );
    sys.refresh_memory();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::everything(),
    );

    let attr_map = build_pid_attribution_map(store, live, &sys);
    let ports_by_pid = collect_ports_by_pid();
    let total_mem = sys.total_memory().max(1) as f64;

    let mut entries = collect_ps_entries(&sys, &attr_map, &ports_by_pid, total_mem, principal);
    entries.retain(|e| matches_ps_filters(e, query));

    let sort_key = query.sort.as_deref().unwrap_or("pid").to_ascii_lowercase();
    let desc = query
        .order
        .as_deref()
        .map(|o| o.eq_ignore_ascii_case("desc"))
        .unwrap_or_else(|| matches!(sort_key.as_str(), "cpu" | "mem" | "memory" | "rss" | "vsz" | "io" | "fds" | "threads"));

    sort_ps_entries(&mut entries, &sort_key, desc);

    let total = entries.len();
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    entries.truncate(limit);

    Ok(PsResponse {
        captured_at_ms: now_ms(),
        total,
        processes: entries,
    })
}

/// Build a `top`-like system + top-N processes snapshot with real CPU delta sampling.
pub(crate) fn query_top(
    store: &Store,
    live: &Mutex<HashMap<String, Arc<LiveExecution>>>,
    principal: &Principal,
    query: &TopQuery,
) -> DscrResult<TopResponse> {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything())
            .with_processes(ProcessRefreshKind::everything()),
    );
    sys.refresh_cpu_all();
    sys.refresh_memory();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::everything(),
    );

    let sample_ms = query.sample_ms.unwrap_or(150).min(500);
    if sample_ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(sample_ms));
        sys.refresh_cpu_all();
        sys.refresh_memory();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::everything(),
        );
    }

    let attr_map = build_pid_attribution_map(store, live, &sys);
    let ports_by_pid = collect_ports_by_pid();
    let total_mem = sys.total_memory().max(1) as f64;

    let all_entries = collect_ps_entries(&sys, &attr_map, &ports_by_pid, total_mem, principal);
    let host_process_count = sys
        .processes()
        .values()
        .filter(|p| p.thread_kind().is_none())
        .count();
    let supervised_process_count = all_entries.iter().filter(|e| e.attribution.managed).count();

    let mut filtered: Vec<PsEntry> = all_entries
        .into_iter()
        .filter(|e| {
            if query.supervised_only && !e.attribution.managed {
                return false;
            }
            if let Some(ref ws) = query.workspace {
                let matches_attr = e.attribution.workspace.as_deref() == Some(ws.as_str());
                let matches_cwd = e
                    .cwd
                    .as_deref()
                    .is_some_and(|c| c == ws.as_str() || c.starts_with(ws.as_str()));
                if !matches_attr && !matches_cwd {
                    return false;
                }
            }
            if let Some(ref eid) = query.exec_id {
                if e.attribution.exec_id.as_deref() != Some(eid.as_str()) {
                    return false;
                }
            }
            true
        })
        .collect();

    let sort_by = query
        .sort_by
        .as_deref()
        .unwrap_or("cpu")
        .to_ascii_lowercase();
    sort_ps_entries(&mut filtered, &sort_by, true);

    let limit = query.limit.unwrap_or(25).clamp(1, 200);
    filtered.truncate(limit);

    let load = System::load_average();
    let system = SystemSummary {
        cpu_count: sys.cpus().len(),
        cpu_usage_percent: sys.global_cpu_usage(),
        load_avg: [load.one, load.five, load.fifteen],
        total_memory_bytes: sys.total_memory(),
        used_memory_bytes: sys.used_memory(),
        available_memory_bytes: sys.available_memory(),
        total_swap_bytes: sys.total_swap(),
        used_swap_bytes: sys.used_swap(),
        uptime_secs: System::uptime(),
        process_count: host_process_count,
        supervised_process_count,
    };

    Ok(TopResponse {
        captured_at_ms: now_ms(),
        sort_by,
        system,
        processes: filtered,
    })
}

/// Build `lsof`-style open file descriptor & socket inventory from `/proc/<pid>/fd` + `/proc/net/*`
/// correlated with Deep Screen executions.
pub(crate) fn query_lsof(
    store: &Store,
    live: &Mutex<HashMap<String, Arc<LiveExecution>>>,
    principal: &Principal,
    query: &LsofQuery,
) -> DscrResult<LsofResponse> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::everything(),
    );
    let attr_map = build_pid_attribution_map(store, live, &sys);
    let socket_map = parse_proc_net_sockets();

    // Determine candidate PIDs
    let mut target_pids: Vec<u32> = if let Some(pid) = query.pid {
        let attr = attr_map
            .get(&pid)
            .cloned()
            .unwrap_or_else(PidAttribution::unmanaged);
        if !can_principal_view_attribution(principal, &attr) {
            return Err(DscrError::PolicyDenied(format!(
                "principal '{}' cannot inspect open files for process {pid}",
                principal.id
            )));
        }
        vec![pid]
    } else {
        sys.processes()
            .iter()
            .filter_map(|(pid, proc_)| {
                if proc_.thread_kind().is_some() {
                    return None;
                }
                let p = pid.as_u32();
                let attr = attr_map
                    .get(&p)
                    .cloned()
                    .unwrap_or_else(PidAttribution::unmanaged);
                if !can_principal_view_attribution(principal, &attr) {
                    return None;
                }
                if query.supervised_only && !attr.managed {
                    return None;
                }
                if let Some(ref eid) = query.exec_id {
                    if attr.exec_id.as_deref() != Some(eid.as_str()) {
                        return None;
                    }
                }
                if let Some(ref oid) = query.op_id {
                    if attr.op_id.as_deref() != Some(oid.as_str()) {
                        return None;
                    }
                }
                if let Some(ref ws) = query.workspace {
                    let matches_attr = attr.workspace.as_deref() == Some(ws.as_str());
                    let matches_cwd = proc_.cwd().is_some_and(|c| {
                        let cs = c.to_string_lossy();
                        cs == ws.as_str() || cs.starts_with(ws.as_str())
                    });
                    if !matches_attr && !matches_cwd {
                        return None;
                    }
                }
                Some(p)
            })
            .collect()
    };
    target_pids.sort_unstable();

    let limit = query.limit.unwrap_or(500).clamp(1, 5000);
    let mut entries = Vec::new();
    let kind_filter = query.kind.as_deref().map(str::to_ascii_lowercase);
    let path_filter = query.path_contains.as_deref().map(str::to_ascii_lowercase);

    for pid in target_pids {
        let attr = attr_map
            .get(&pid)
            .cloned()
            .unwrap_or_else(PidAttribution::unmanaged);
        let proc_dir = Path::new("/proc").join(pid.to_string());
        let comm = fs::read_to_string(proc_dir.join("comm"))
            .map(|s| s.trim_end_matches(['\n', '\r']).to_string())
            .ok()
            .or_else(|| {
                sys.process(Pid::from_u32(pid))
                    .map(|p| p.name().to_string_lossy().into_owned())
            })
            .unwrap_or_default();

        let fd_dir = proc_dir.join("fd");
        let Ok(read_dir) = fs::read_dir(&fd_dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let fd_name = entry.file_name().to_string_lossy().into_owned();
            let Ok(target_path) = fs::read_link(entry.path()) else {
                continue;
            };
            let target = target_path.to_string_lossy().into_owned();
            let kind = classify_fd_target(&target);

            let socket = if kind == "socket" {
                parse_socket_inode(&target).and_then(|inode| socket_map.get(&inode).cloned())
            } else {
                None
            };

            if query.listening_only {
                let is_listen = socket
                    .as_ref()
                    .is_some_and(|s| s.state.eq_ignore_ascii_case("LISTEN"));
                if !is_listen {
                    continue;
                }
            }
            if let Some(ref kf) = kind_filter {
                if kind != kf.as_str() {
                    continue;
                }
            }
            if let Some(ref pf) = path_filter {
                let target_match = target.to_ascii_lowercase().contains(pf.as_str());
                let sock_match = socket.as_ref().is_some_and(|s| {
                    s.local_addr.to_ascii_lowercase().contains(pf.as_str())
                        || s.remote_addr
                            .as_deref()
                            .is_some_and(|r| r.to_ascii_lowercase().contains(pf.as_str()))
                });
                if !target_match && !sock_match {
                    continue;
                }
            }

            let (flags, pos) = read_fdinfo(&proc_dir.join("fdinfo").join(&fd_name));
            entries.push(LsofEntry {
                pid,
                comm: comm.clone(),
                fd: fd_name,
                kind: kind.into(),
                target,
                flags,
                pos,
                socket,
                attribution: attr.clone(),
            });
            if entries.len() >= limit {
                break;
            }
        }
        if entries.len() >= limit {
            break;
        }
    }

    let total = entries.len();
    Ok(LsofResponse {
        captured_at_ms: now_ms(),
        total,
        entries,
    })
}

fn collect_ps_entries(
    sys: &System,
    attr_map: &HashMap<u32, PidAttribution>,
    ports_by_pid: &HashMap<u32, Vec<ListeningPort>>,
    total_mem: f64,
    principal: &Principal,
) -> Vec<PsEntry> {
    let mut out = Vec::new();
    for (pid, proc_) in sys.processes() {
        if proc_.thread_kind().is_some() {
            continue;
        }
        let p = pid.as_u32();
        let attr = attr_map
            .get(&p)
            .cloned()
            .unwrap_or_else(PidAttribution::unmanaged);
        if !can_principal_view_attribution(principal, &attr) {
            continue;
        }
        let rss = proc_.memory();
        let vsz = proc_.virtual_memory();
        let disk = proc_.disk_usage();
        let proc_dir = Path::new("/proc").join(p.to_string());
        let fd_count = count_dir_entries(&proc_dir.join("fd"));
        let threads = count_dir_entries(&proc_dir.join("task")).max(1) as u32;
        out.push(PsEntry {
            pid: p,
            ppid: proc_.parent().map(|pp| pp.as_u32()),
            uid: proc_.user_id().map(|u| u.to_string()),
            state: format!("{:?}", proc_.status()),
            cpu_percent: proc_.cpu_usage(),
            mem_percent: ((rss as f64 / total_mem) * 100.0) as f32,
            rss_bytes: rss,
            vsz_bytes: vsz,
            read_bytes: disk.total_read_bytes,
            written_bytes: disk.total_written_bytes,
            threads,
            fd_count,
            start_time_secs: proc_.start_time(),
            run_time_secs: proc_.run_time(),
            name: proc_.name().to_string_lossy().into_owned(),
            command: proc_
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect(),
            cwd: proc_.cwd().map(|c| c.to_string_lossy().into_owned()),
            exe: proc_.exe().map(|e| e.to_string_lossy().into_owned()),
            listening_ports: ports_by_pid.get(&p).cloned().unwrap_or_default(),
            attribution: attr,
        });
    }
    out
}

fn matches_ps_filters(e: &PsEntry, q: &PsQuery) -> bool {
    if q.supervised_only && !e.attribution.managed {
        return false;
    }
    if let Some(pid) = q.pid {
        if e.pid != pid {
            return false;
        }
    }
    if let Some(ref eid) = q.exec_id {
        if e.attribution.exec_id.as_deref() != Some(eid.as_str()) {
            return false;
        }
    }
    if let Some(ref oid) = q.op_id {
        if e.attribution.op_id.as_deref() != Some(oid.as_str()) {
            return false;
        }
    }
    if let Some(ref gid) = q.graph_id {
        if e.attribution.graph_id.as_deref() != Some(gid.as_str()) {
            return false;
        }
    }
    if let Some(ref ws) = q.workspace {
        let matches_attr = e.attribution.workspace.as_deref() == Some(ws.as_str());
        let matches_cwd = e
            .cwd
            .as_deref()
            .is_some_and(|c| c == ws.as_str() || c.starts_with(ws.as_str()));
        if !matches_attr && !matches_cwd {
            return false;
        }
    }
    if let Some(ref st) = q.state {
        if !e.state.eq_ignore_ascii_case(st) {
            return false;
        }
    }
    if let Some(ref needle) = q.search {
        let n = needle.to_ascii_lowercase();
        let name_hit = e.name.to_ascii_lowercase().contains(&n);
        let cmd_hit = e.command.join(" ").to_ascii_lowercase().contains(&n);
        if !name_hit && !cmd_hit {
            return false;
        }
    }
    true
}

fn sort_ps_entries(entries: &mut [PsEntry], sort_key: &str, desc: bool) {
    entries.sort_by(|a, b| {
        let ord = match sort_key {
            "cpu" => a
                .cpu_percent
                .partial_cmp(&b.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.rss_bytes.cmp(&b.rss_bytes)),
            "mem" | "memory" | "rss" => a
                .rss_bytes
                .cmp(&b.rss_bytes)
                .then_with(|| a.vsz_bytes.cmp(&b.vsz_bytes)),
            "vsz" => a.vsz_bytes.cmp(&b.vsz_bytes),
            "io" => (a.read_bytes + a.written_bytes).cmp(&(b.read_bytes + b.written_bytes)),
            "fds" => a.fd_count.cmp(&b.fd_count),
            "threads" => a.threads.cmp(&b.threads),
            "start_time" => a.start_time_secs.cmp(&b.start_time_secs),
            "name" => a.name.cmp(&b.name),
            _ => a.pid.cmp(&b.pid),
        };
        if desc {
            ord.reverse()
        } else {
            ord
        }
    });
}

fn collect_ports_by_pid() -> HashMap<u32, Vec<ListeningPort>> {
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
    ports_by_pid
}

fn read_proc_cmdline(proc_dir: &Path) -> Option<Vec<String>> {
    let raw = fs::read(proc_dir.join("cmdline")).ok()?;
    if raw.is_empty() {
        return None;
    }
    let args: Vec<String> = raw
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    if args.is_empty() {
        None
    } else {
        Some(args)
    }
}

fn read_proc_stat(proc_dir: &Path) -> Option<ProcStatSummary> {
    let raw = fs::read_to_string(proc_dir.join("stat")).ok()?;
    // Fields after the last ')' are space-separated starting at field 3 (state).
    let rparen = raw.rfind(')')?;
    let rest = raw.get(rparen + 2..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.len() < 22 {
        return None;
    }
    Some(ProcStatSummary {
        state: fields[0].to_string(),
        ppid: fields[1].parse().ok(),
        pgrp: fields[2].parse().ok(),
        session: fields[3].parse().ok(),
        tty_nr: fields[4].parse().ok(),
        utime_ticks: fields[11].parse().unwrap_or(0),
        stime_ticks: fields[12].parse().unwrap_or(0),
        num_threads: fields[17].parse().unwrap_or(1),
        starttime_ticks: fields[19].parse().unwrap_or(0),
        vsize_bytes: fields[20].parse().unwrap_or(0),
        rss_pages: fields[21].parse().unwrap_or(0),
    })
}

fn read_proc_status(proc_dir: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(raw) = fs::read_to_string(proc_dir.join("status")) else {
        return map;
    };
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn read_proc_io(proc_dir: &Path) -> Option<ProcIoStats> {
    let raw = fs::read_to_string(proc_dir.join("io")).ok()?;
    let mut io = ProcIoStats::default();
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let val = v.trim().parse::<u64>().unwrap_or(0);
            match k.trim() {
                "rchar" => io.rchar = val,
                "wchar" => io.wchar = val,
                "syscr" => io.syscr = val,
                "syscw" => io.syscw = val,
                "read_bytes" => io.read_bytes = val,
                "write_bytes" => io.write_bytes = val,
                "cancelled_write_bytes" => io.cancelled_write_bytes = val,
                _ => {}
            }
        }
    }
    Some(io)
}

fn read_proc_limits(proc_dir: &Path) -> Vec<ProcLimitEntry> {
    let Ok(raw) = fs::read_to_string(proc_dir.join("limits")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in raw.lines().skip(1) {
        if line.len() < 26 {
            continue;
        }
        let resource = line[..25].trim().to_string();
        let rest: Vec<&str> = line[25..].split_whitespace().collect();
        if rest.len() >= 2 {
            out.push(ProcLimitEntry {
                resource,
                soft: rest[0].to_string(),
                hard: rest[1].to_string(),
                units: rest.get(2).map(|u| (*u).to_string()),
            });
        }
    }
    out
}

fn read_proc_environ(proc_dir: &Path) -> Option<BTreeMap<String, String>> {
    let raw = fs::read(proc_dir.join("environ")).ok()?;
    let mut map = BTreeMap::new();
    for item in raw.split(|&b| b == 0) {
        if item.is_empty() {
            continue;
        }
        let s = String::from_utf8_lossy(item);
        if let Some((k, v)) = s.split_once('=') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    Some(map)
}

fn count_dir_entries(path: &Path) -> usize {
    fs::read_dir(path).map(|rd| rd.count()).unwrap_or(0)
}

fn read_thread_ids(proc_dir: &Path) -> Vec<u32> {
    let Ok(rd) = fs::read_dir(proc_dir.join("task")) else {
        return Vec::new();
    };
    let mut tids: Vec<u32> = rd
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .collect();
    tids.sort_unstable();
    tids
}

fn classify_fd_target(target: &str) -> &'static str {
    if target.starts_with("socket:[") {
        "socket"
    } else if target.starts_with("pipe:[") {
        "pipe"
    } else if target.starts_with("anon_inode:") {
        "anon_inode"
    } else if target.starts_with("/dev/") {
        "device"
    } else if target.starts_with('/') {
        "file"
    } else {
        "other"
    }
}

fn parse_socket_inode(target: &str) -> Option<u64> {
    target
        .strip_prefix("socket:[")
        .and_then(|s| s.strip_suffix(']'))
        .and_then(|s| s.parse::<u64>().ok())
}

fn read_fdinfo(path: &Path) -> (Option<String>, Option<u64>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (None, None);
    };
    let mut flags = None;
    let mut pos = None;
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            match k.trim() {
                "flags" => flags = Some(v.trim().to_string()),
                "pos" => pos = v.trim().parse::<u64>().ok(),
                _ => {}
            }
        }
    }
    (flags, pos)
}

fn parse_proc_net_sockets() -> HashMap<u64, SocketEndpointInfo> {
    let mut map = HashMap::new();
    for (file, proto, is_v6) in [
        ("/proc/net/tcp", "tcp", false),
        ("/proc/net/tcp6", "tcp6", true),
        ("/proc/net/udp", "udp", false),
        ("/proc/net/udp6", "udp6", true),
    ] {
        if let Ok(raw) = fs::read_to_string(file) {
            for line in raw.lines().skip(1) {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() < 10 {
                    continue;
                }
                let Ok(inode) = cols[9].parse::<u64>() else {
                    continue;
                };
                if inode == 0 {
                    continue;
                }
                let local = decode_proc_net_addr(cols[1], is_v6);
                let remote = decode_proc_net_addr(cols[2], is_v6);
                let state = decode_tcp_state(cols[3]);
                map.insert(
                    inode,
                    SocketEndpointInfo {
                        protocol: proto.into(),
                        local_addr: local,
                        remote_addr: Some(remote),
                        state: state.into(),
                        inode,
                    },
                );
            }
        }
    }
    if let Ok(raw) = fs::read_to_string("/proc/net/unix") {
        for line in raw.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 7 {
                continue;
            }
            let Ok(inode) = cols[6].parse::<u64>() else {
                continue;
            };
            if inode == 0 {
                continue;
            }
            let path = cols.get(7).copied().unwrap_or("(anonymous)");
            let state = match cols[5] {
                "01" => "UNCONNECTED",
                "02" => "CONNECTING",
                "03" => "CONNECTED",
                "04" => "DISCONNECTING",
                _ => "UNKNOWN",
            };
            map.insert(
                inode,
                SocketEndpointInfo {
                    protocol: "unix".into(),
                    local_addr: path.into(),
                    remote_addr: None,
                    state: state.into(),
                    inode,
                },
            );
        }
    }
    map
}

fn decode_proc_net_addr(hex_addr_port: &str, is_v6: bool) -> String {
    let Some((ip_hex, port_hex)) = hex_addr_port.split_once(':') else {
        return hex_addr_port.to_string();
    };
    let port = u16::from_str_radix(port_hex, 16).unwrap_or(0);
    if !is_v6 {
        if let Ok(val) = u32::from_str_radix(ip_hex, 16) {
            let ip = Ipv4Addr::from(val.to_be_bytes().into_iter().rev().collect::<Vec<_>>().try_into().unwrap_or([0; 4]));
            return format!("{ip}:{port}");
        }
    } else if ip_hex.len() == 32 {
        let mut bytes = [0u8; 16];
        let mut ok = true;
        for chunk_idx in 0..4 {
            let slice = &ip_hex[chunk_idx * 8..(chunk_idx + 1) * 8];
            if let Ok(word) = u32::from_str_radix(slice, 16) {
                // /proc/net/tcp6 stores four 32-bit words in host endianness
                let le = word.to_le_bytes();
                bytes[chunk_idx * 4..chunk_idx * 4 + 4].copy_from_slice(&le);
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            let ip = Ipv6Addr::from(bytes);
            return format!("[{ip}]:{port}");
        }
    }
    format!("{ip_hex}:{port}")
}

fn decode_tcp_state(hex: &str) -> &'static str {
    match hex {
        "01" => "ESTABLISHED",
        "02" => "SYN_SENT",
        "03" => "SYN_RECV",
        "04" => "FIN_WAIT1",
        "05" => "FIN_WAIT2",
        "06" => "TIME_WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE_WAIT",
        "09" => "LAST_ACK",
        "0A" | "0a" => "LISTEN",
        "0B" | "0b" => "CLOSING",
        _ => "UNKNOWN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_proc_net_ipv4_and_tcp_states() {
        // 0100007F:1ED2 -> 127.0.0.1:7890
        assert_eq!(decode_proc_net_addr("0100007F:1ED2", false), "127.0.0.1:7890");
        assert_eq!(decode_tcp_state("0A"), "LISTEN");
        assert_eq!(decode_tcp_state("01"), "ESTABLISHED");
    }

    #[test]
    fn inspects_self_process_proc_and_lsof() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let live: Mutex<HashMap<String, Arc<LiveExecution>>> = Mutex::new(HashMap::new());
        let human = Principal::human("tester");
        let self_pid = std::process::id();

        let snap = inspect_proc(&store, &live, &human, self_pid, true, |m| m.clone()).unwrap();
        assert_eq!(snap.pid, self_pid);
        assert!(snap.alive);
        assert!(!snap.comm.is_empty());
        assert!(snap.fd_count > 0);
        assert!(snap.environ.is_some());

        let lsof = query_lsof(
            &store,
            &live,
            &human,
            &LsofQuery {
                pid: Some(self_pid),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(lsof.total > 0);
        assert!(lsof.entries.iter().all(|e| e.pid == self_pid));
    }

    #[test]
    fn agent_principal_can_inspect_unmanaged_host_processes_without_environ() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let live: Mutex<HashMap<String, Arc<LiveExecution>>> = Mutex::new(HashMap::new());
        let agent = Principal::agent("dscr-chat", Some("sess_1".into()));
        let self_pid = std::process::id();

        // Read-only /proc inspection succeeds for unmanaged PID when include_env = false
        let snap = inspect_proc(&store, &live, &agent, self_pid, false, |m| m.clone()).unwrap();
        assert_eq!(snap.pid, self_pid);
        assert!(!snap.attribution.managed);
        assert!(snap.environ.is_none());

        // Reading /proc/<pid>/environ on an unmanaged PID is denied for non-human principals
        let env_err = inspect_proc(&store, &live, &agent, self_pid, true, |m| m.clone());
        assert!(matches!(env_err, Err(DscrError::PolicyDenied(_))));

        // ps, top, and lsof return unmanaged host processes with accurate host process_count
        let ps = query_ps(&store, &live, &agent, &PsQuery { limit: Some(10), ..Default::default() }).unwrap();
        assert!(ps.total > 0);
        assert!(!ps.processes.is_empty());

        let top = query_top(
            &store,
            &live,
            &agent,
            &TopQuery {
                limit: Some(10),
                sample_ms: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(top.system.process_count > 0);
        assert!(!top.processes.is_empty());

        let lsof = query_lsof(
            &store,
            &live,
            &agent,
            &LsofQuery {
                pid: Some(self_pid),
                limit: Some(10),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(lsof.total > 0);

        // Restricted agent without `inspect` or `proc:read` scope cannot inspect unmanaged PIDs
        let mut restricted = Principal::agent("restricted", Some("s2".into()));
        restricted.scopes = vec!["execute".into()];
        let denied = inspect_proc(&store, &live, &restricted, self_pid, false, |m| m.clone());
        assert!(matches!(denied, Err(DscrError::PolicyDenied(_))));
    }
}
