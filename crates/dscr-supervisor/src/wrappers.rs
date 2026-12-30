use dscr_core::{
    DscrError, DscrResult, WrapperConfig, WrapperDefinition, WrapperMode, WrapperRequest,
    WrapperStatusView,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

pub struct WrapperRegistry {
    config_path: Option<PathBuf>,
    config: RwLock<WrapperConfig>,
}

impl Default for WrapperRegistry {
    fn default() -> Self {
        Self::new(WrapperConfig::default(), None)
    }
}

impl WrapperRegistry {
    pub fn new(config: WrapperConfig, config_path: Option<PathBuf>) -> Self {
        Self {
            config_path,
            config: RwLock::new(config),
        }
    }

    pub fn load_or_default(config_path: Option<PathBuf>) -> DscrResult<Self> {
        let cfg = if let Some(ref p) = config_path {
            if p.is_file() {
                let raw = fs::read_to_string(p).map_err(|e| {
                    DscrError::InvalidInput(format!("read wrappers config {}: {e}", p.display()))
                })?;
                toml::from_str::<WrapperConfig>(&raw).map_err(|e| {
                    DscrError::InvalidInput(format!("parse wrappers config {}: {e}", p.display()))
                })?
            } else {
                WrapperConfig::default()
            }
        } else {
            WrapperConfig::default()
        };
        Ok(Self::new(cfg, config_path))
    }

    pub fn config_path(&self) -> Option<&Path> {
        self.config_path.as_deref()
    }

    pub fn config_snapshot(&self) -> WrapperConfig {
        self.config.read().unwrap().clone()
    }

    pub fn list(&self) -> Vec<WrapperStatusView> {
        let cfg = self.config.read().unwrap();
        cfg.wrappers.iter().map(status_view_for).collect()
    }

    pub fn get(&self, id: &str) -> Option<WrapperDefinition> {
        let cfg = self.config.read().unwrap();
        find_wrapper(&cfg.wrappers, id).cloned()
    }

    pub fn get_status(&self, id: &str) -> Option<WrapperStatusView> {
        self.get(id).map(|def| status_view_for(&def))
    }

    pub fn upsert(&self, mut def: WrapperDefinition, persist: bool) -> DscrResult<WrapperStatusView> {
        def.id = def.id.trim().to_string();
        def.name = def.name.trim().to_string();
        def.binary = def.binary.trim().to_string();
        validate_wrapper_definition(&def)?;
        if def.name.is_empty() {
            def.name = def.id.clone();
        }
        let view = status_view_for(&def);
        let mut cfg = self.config.write().unwrap();
        if let Some(existing) = cfg.wrappers.iter_mut().find(|w| w.id == def.id) {
            *existing = def;
        } else {
            cfg.wrappers.push(def);
        }
        if persist {
            self.persist_locked(&cfg)?;
        }
        Ok(view)
    }

    pub fn remove(&self, id: &str, persist: bool) -> DscrResult<bool> {
        let mut cfg = self.config.write().unwrap();
        let before = cfg.wrappers.len();
        cfg.wrappers.retain(|w| w.id != id);
        let removed = cfg.wrappers.len() < before;
        if removed && persist {
            self.persist_locked(&cfg)?;
        }
        Ok(removed)
    }

    pub fn reset_defaults(&self, persist: bool) -> DscrResult<Vec<WrapperStatusView>> {
        let defaults = WrapperConfig::default();
        let views: Vec<WrapperStatusView> = defaults.wrappers.iter().map(status_view_for).collect();
        let mut cfg = self.config.write().unwrap();
        *cfg = defaults;
        if persist {
            self.persist_locked(&cfg)?;
        }
        Ok(views)
    }

    pub fn resolve_request(
        &self,
        req: &WrapperRequest,
        interactive: bool,
    ) -> DscrResult<WrapperDefinition> {
        let id = req.id.trim();
        if id.is_empty() {
            return Err(DscrError::InvalidInput("wrapper id cannot be empty".into()));
        }
        let def = self
            .get(id)
            .ok_or_else(|| DscrError::NotFound(format!("wrapper '{id}' is not configured")))?;
        if !def.enabled {
            return Err(DscrError::InvalidInput(format!(
                "wrapper '{}' is disabled",
                def.id
            )));
        }
        if !req.args.is_empty() && !def.allow_extra_args {
            return Err(DscrError::InvalidInput(format!(
                "wrapper '{}' does not allow extra arguments",
                def.id
            )));
        }
        if interactive && !def.supports_interactive {
            return Err(DscrError::InvalidInput(format!(
                "wrapper '{}' does not support interactive PTY executions",
                def.id
            )));
        }
        Ok(def)
    }

    fn persist_locked(&self, cfg: &WrapperConfig) -> DscrResult<()> {
        if let Some(ref p) = self.config_path {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let serialized = toml::to_string_pretty(cfg)
                .map_err(|e| DscrError::Storage(format!("serialize wrappers config: {e}")))?;
            fs::write(p, serialized).map_err(|e| {
                DscrError::Storage(format!("write wrappers config {}: {e}", p.display()))
            })?;
        }
        Ok(())
    }
}

fn find_wrapper<'a>(wrappers: &'a [WrapperDefinition], query: &str) -> Option<&'a WrapperDefinition> {
    let q = query.trim();
    if let Some(exact) = wrappers.iter().find(|w| w.id == q) {
        return Some(exact);
    }
    let normalized = q.to_ascii_lowercase().replace([' ', '-'], "_");
    wrappers.iter().find(|w| {
        w.id.eq_ignore_ascii_case(q)
            || w.name.eq_ignore_ascii_case(q)
            || w.id.to_ascii_lowercase().replace([' ', '-'], "_") == normalized
    })
}

fn validate_wrapper_definition(def: &WrapperDefinition) -> DscrResult<()> {
    if def.id.is_empty() {
        return Err(DscrError::InvalidInput("wrapper id cannot be empty".into()));
    }
    if !def
        .id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(DscrError::InvalidInput(format!(
            "wrapper id '{}' must contain only ASCII alphanumeric, '-' or '_'",
            def.id
        )));
    }
    if def.binary.is_empty() {
        return Err(DscrError::InvalidInput(format!(
            "wrapper '{}' binary cannot be empty",
            def.id
        )));
    }
    Ok(())
}

fn status_view_for(def: &WrapperDefinition) -> WrapperStatusView {
    let resolved = resolve_binary_in_path(&def.binary);
    WrapperStatusView {
        definition: def.clone(),
        available: resolved.is_some(),
        resolved_path: resolved.map(|p| p.to_string_lossy().into_owned()),
    }
}

pub fn resolve_binary_in_path(binary: &str) -> Option<PathBuf> {
    let p = Path::new(binary);
    if p.components().count() > 1 {
        return is_executable_file(p).then(|| p.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[derive(Debug, Clone)]
pub struct RenderedWrapperCommand {
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[allow(clippy::too_many_arguments)]
pub fn render_wrapper_command(
    def: &WrapperDefinition,
    req: &WrapperRequest,
    target_command: &[String],
    trace_file: &Path,
    cwd: &Path,
    exec_id: &str,
    op_id: &str,
    pid: Option<u32>,
) -> DscrResult<RenderedWrapperCommand> {
    let trace_str = trace_file.to_string_lossy().into_owned();
    let cwd_str = cwd.to_string_lossy().into_owned();
    let cmd_shell = shell_join_posix(target_command);
    let pid_str = pid.map(|p| p.to_string()).unwrap_or_default();

    let mut argv = Vec::with_capacity(def.args.len() + target_command.len() + 2);
    argv.push(def.binary.clone());

    let mut saw_command_placeholder = false;
    for raw in &def.args {
        if raw == "{command}" {
            saw_command_placeholder = true;
            argv.extend(target_command.iter().cloned());
        } else if raw == "{extra_args}" {
            if !req.args.is_empty() {
                argv.extend(req.args.iter().cloned());
            } else {
                argv.extend(def.default_extra_args.iter().cloned());
            }
        } else {
            if raw.contains("{command_shell}") {
                saw_command_placeholder = true;
            }
            let rendered = raw
                .replace("{trace_file}", &trace_str)
                .replace("{command_shell}", &cmd_shell)
                .replace("{cwd}", &cwd_str)
                .replace("{exec_id}", exec_id)
                .replace("{op_id}", op_id)
                .replace("{pid}", &pid_str);
            argv.push(rendered);
        }
    }

    if def.mode == WrapperMode::Wrap && !saw_command_placeholder {
        argv.extend(target_command.iter().cloned());
    }

    Ok(RenderedWrapperCommand {
        command: argv,
        env: def.env.clone(),
    })
}

pub fn shell_join_posix(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| shell_quote_posix(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

fn shell_quote_posix(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    if s.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'_' | b'.' | b'/' | b':' | b'@' | b'%' | b'+' | b'=' | b',' | b'-'
            )
    }) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_wrappers_include_strace_perf_trace_and_bpftrace() {
        let reg = WrapperRegistry::default();
        let ids: Vec<String> = reg.list().into_iter().map(|w| w.definition.id).collect();
        assert_eq!(
            ids,
            vec!["strace", "perf_trace", "bpftrace", "jai", "jai_strict", "jai_bare"]
        );
        // Alias lookup works for "perf trace" and "jai (strict)"
        assert_eq!(reg.get("perf trace").unwrap().id, "perf_trace");
        assert_eq!(reg.get("jai (strict)").unwrap().id, "jai_strict");
    }

    #[test]
    fn renders_jai_sandbox_modes_safely() {
        let reg = WrapperRegistry::default();
        let target = vec!["python3".into(), "agent.py".into(), "--flag".into()];
        let trace_file = Path::new("/tmp/exec_jai.trace");
        let cwd = Path::new("/ws");

        let jai_strict = reg.get("jai_strict").unwrap();
        assert_eq!(jai_strict.output_mode, dscr_core::WrapperOutputMode::None);
        let rendered = render_wrapper_command(
            &jai_strict,
            &WrapperRequest {
                id: "jai_strict".into(),
                args: vec!["--dir".into(), "/data/shared".into()],
            },
            &target,
            trace_file,
            cwd,
            "exec_jai",
            "op_jai",
            None,
        )
        .unwrap();
        assert_eq!(
            rendered.command,
            vec![
                "jai",
                "-m",
                "strict",
                "--dir",
                "/data/shared",
                "--",
                "python3",
                "agent.py",
                "--flag"
            ]
        );
    }

    #[test]
    fn renders_strace_and_bpftrace_templates_safely() {
        let reg = WrapperRegistry::default();
        let target = vec!["echo".into(), "hello world".into()];
        let trace_file = Path::new("/tmp/exec_1.trace");
        let cwd = Path::new("/ws");

        let strace_def = reg.get("strace").unwrap();
        let rendered = render_wrapper_command(
            &strace_def,
            &WrapperRequest {
                id: "strace".into(),
                args: vec!["-e".into(), "trace=write".into()],
            },
            &target,
            trace_file,
            cwd,
            "exec_1",
            "op_1",
            None,
        )
        .unwrap();
        assert_eq!(
            rendered.command,
            vec![
                "strace",
                "-f",
                "-o",
                "/tmp/exec_1.trace",
                "-e",
                "trace=write",
                "--",
                "echo",
                "hello world"
            ]
        );

        let bpf_def = reg.get("bpftrace").unwrap();
        let rendered_bpf = render_wrapper_command(
            &bpf_def,
            &WrapperRequest {
                id: "bpftrace".into(),
                args: vec![],
            },
            &target,
            trace_file,
            cwd,
            "exec_1",
            "op_1",
            None,
        )
        .unwrap();
        assert_eq!(rendered_bpf.command[0], "bpftrace");
        assert_eq!(rendered_bpf.command[1], "-o");
        assert_eq!(rendered_bpf.command[2], "/tmp/exec_1.trace");
        assert_eq!(rendered_bpf.command[3], "-c");
        assert_eq!(rendered_bpf.command[4], "echo 'hello world'");
        assert_eq!(rendered_bpf.command[5], "-e");
    }

    #[test]
    fn persists_custom_wrappers_to_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrappers.toml");
        let reg = WrapperRegistry::load_or_default(Some(path.clone())).unwrap();
        reg.upsert(
            WrapperDefinition {
                id: "ltrace".into(),
                name: "ltrace".into(),
                description: "Library call tracer".into(),
                binary: "ltrace".into(),
                args: vec!["-o".into(), "{trace_file}".into(), "--".into(), "{command}".into()],
                default_extra_args: vec![],
                mode: WrapperMode::Wrap,
                output_mode: dscr_core::WrapperOutputMode::File,
                enabled: true,
                allow_extra_args: true,
                supports_interactive: true,
                env: BTreeMap::new(),
            },
            true,
        )
        .unwrap();

        let reloaded = WrapperRegistry::load_or_default(Some(path)).unwrap();
        assert!(reloaded.get("ltrace").is_some());
        assert_eq!(reloaded.list().len(), 7);
    }
}
