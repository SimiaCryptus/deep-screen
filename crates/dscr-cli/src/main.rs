mod plugins;
mod server;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use dscr_chat::{
    create_session, discover_providers, list_provider_models, run_chat_turn, ChatStreamEvent,
};
use dscr_core::{
    new_id, new_secret_token, now_ms, Intent, JoinMode, LogStream, LsofQuery, OperationState,
    Principal, PsQuery, SubmitOperationRequest, TopQuery, WrapperRequest,
};
use dscr_graph::Engine;
use dscr_mcp::handle_jsonrpc;
use dscr_policy::PolicyEngine;
use dscr_store::Store;
use dscr_supervisor::WrapperRegistry;
use plugins::PluginRegistry;
use serde_json::Value;
use server::{
    build_router, generate_human_session_token, generate_login_otp, AppState, HUMAN_TOKEN_HEADER,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(
    name = "dscr",
    version,
    about = "Deep Screen — persistent execution supervisor, dynamic execution graph, authorization broker, and Rust-hosted Web UI"
)]
struct Cli {
    /// Override data directory (default: ~/.local/share/deep-screen)
    #[arg(long, env = "DEEP_SCREEN_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Override policy TOML file (default: ~/.config/deep-screen/policy.toml)
    #[arg(long, env = "DEEP_SCREEN_POLICY")]
    policy: Option<PathBuf>,

    /// Override wrappers TOML file (default: ~/.config/deep-screen/wrappers.toml)
    #[arg(long, env = "DEEP_SCREEN_WRAPPERS")]
    wrappers: Option<PathBuf>,

    /// Daemon HTTP base URL for client commands
    #[arg(long, env = "DEEP_SCREEN_URL", default_value = "http://127.0.0.1:7890")]
    url: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start or manage the local Deep Screen daemon & Web UI
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// Inspect active supervised executions, bound ports, pending ops, and external processes
    Inspect {
        /// Workspace path (default: current working directory)
        workspace: Option<PathBuf>,
        #[arg(long, default_value_t = true)]
        include_external: bool,
    },
    /// Submit and execute a command via Deep Screen
    Run {
        /// Declared operational intent
        #[arg(long, default_value = "")]
        intent: String,
        /// Allocate an interactive PTY
        #[arg(short, long)]
        interactive: bool,
        /// Timeout in milliseconds
        #[arg(long)]
        timeout_ms: Option<u64>,
        /// Explicitly run as an agent principal (defaults to human on TTY, agent:cli-noninteractive when non-TTY)
        #[arg(long)]
        agent: Option<String>,
        /// Agent bearer token (for authenticating against a running daemon)
        #[arg(long, env = "DEEP_SCREEN_TOKEN")]
        token: Option<String>,
        /// Optional wrapper id(s), repeatable and composable outermost-to-innermost (e.g. --wrapper strace --wrapper jai_strict)
        #[arg(long = "wrapper")]
        wrappers: Vec<String>,
        /// Extra argument(s) passed to the first configured wrapper (repeatable)
        #[arg(long = "wrapper-arg")]
        wrapper_args: Vec<String>,
        /// Command and arguments
        #[arg(last = true, required = true)]
        cmd: Vec<String>,
    },
    /// List configured tracing wrappers and host availability
    Wrappers,
    /// List active or recent operations, or ps-style OS process summaries (--sys)
    Ps {
        #[arg(long)]
        all: bool,
        /// Show ps-style OS process summaries correlated with Deep Screen executions
        #[arg(long)]
        sys: bool,
        #[arg(long)]
        supervised_only: bool,
        #[arg(long)]
        sort: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Run a top-like system & process resource query
    Top {
        #[arg(long, default_value = "cpu")]
        sort_by: String,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        #[arg(long)]
        supervised_only: bool,
        #[arg(long, default_value_t = 150)]
        sample_ms: u64,
    },
    /// Inspect open files, pipes, and TCP/UDP/Unix sockets (lsof-style)
    Lsof {
        #[arg(long)]
        pid: Option<u32>,
        #[arg(long)]
        exec_id: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        path_contains: Option<String>,
        #[arg(long)]
        listening_only: bool,
        #[arg(long)]
        supervised_only: bool,
        #[arg(long, default_value_t = 200)]
        limit: usize,
    },
    /// Inspect detailed /proc/<pid> data correlated with Deep Screen executions
    Proc {
        pid: u32,
        #[arg(long)]
        include_env: bool,
    },
    /// Show historical logs for an execution
    Logs {
        exec_id: String,
        #[arg(long)]
        stderr: bool,
        #[arg(long)]
        pty: bool,
        #[arg(long)]
        trace: bool,
    },
    /// Inspect an execution graph
    Graph { graph_id: String },
    /// Approve or deny a pending HITL approval request (requires an interactive TTY)
    Approve {
        approval_id: String,
        #[arg(long)]
        deny: bool,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        save_rule: bool,
        /// Optional wrapper id (e.g. jai, jai_strict) to require for this approval and saved rule
        #[arg(long)]
        require_wrapper: Option<String>,
        /// Skip interactive y/N confirmation prompt (still requires an interactive TTY)
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Cancel a pending or running operation
    Cancel { op_id: String },
    /// Send a signal to a running execution
    Kill {
        exec_id: String,
        #[arg(long, default_value = "SIGTERM")]
        signal: String,
    },
    /// Mint a scoped bearer token for an AI agent principal
    Token {
        #[arg(long)]
        principal: String,
        #[arg(long)]
        session: Option<String>,
    },
    /// Run MCP stdio server (authenticates with --token or auto-assigns a unique agent key)
    Mcp {
        #[arg(long, default_value = "mcp-stdio")]
        agent: String,
        /// Agent bearer token coined by the Web UI or `dscr token`
        #[arg(long, env = "DEEP_SCREEN_TOKEN")]
        token: Option<String>,
    },
    /// Start an interactive CLI chat session using genai + in-process MCP tools
    Chat {
        #[arg(long)]
        workspace: Option<PathBuf>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Export a portable .dscr-audit.json bundle
    Export {
        #[arg(long)]
        workspace: Option<String>,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Internal per-execution detached shim sentinel (Phase 4)
    #[command(hide = true)]
    Shim {
        exec_id: String,
        #[arg(last = true, required = true)]
        cmd: Vec<String>,
    },
}

#[derive(Subcommand)]
enum DaemonAction {
    /// Start the HTTP/SSE/WS/MCP daemon and Rust-hosted Web UI
    Start {
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 7890)]
        port: u16,
        /// Mount a UI plugin directory (repeatable: `<dir>` or `<id>=<dir>`)
        #[arg(long = "plugin", value_name = "SPEC")]
        plugins: Vec<String>,
        /// Serve the named plugin id at `/` instead of the built-in Deep Screen UI (built-in UI remains at `/_dscr/`)
        #[arg(long, value_name = "PLUGIN_ID")]
        default_ui: Option<String>,
        /// Escape hatch for automated test harnesses: allow unauthenticated /api/v1/* requests as human
        #[arg(long, hide = true)]
        allow_unauthenticated_human: bool,
    },
    /// Check daemon health
    Status,
}

fn default_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("deep-screen");
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local/share/deep-screen")
}

fn default_policy_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("deep-screen/policy.toml");
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config/deep-screen/policy.toml")
}

fn default_wrappers_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("deep-screen/wrappers.toml");
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config/deep-screen/wrappers.toml")
}

fn resolved_data_dir(data_dir: Option<PathBuf>) -> PathBuf {
    data_dir.unwrap_or_else(default_data_dir)
}

fn human_token_path(data_dir: Option<PathBuf>) -> PathBuf {
    resolved_data_dir(data_dir).join("daemon.human.token")
}

fn write_human_token_file(data_dir: Option<PathBuf>, token: &str) -> Result<PathBuf> {
    let path = human_token_path(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, token)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

fn read_human_token_file(data_dir: Option<PathBuf>) -> Option<String> {
    let raw = std::fs::read_to_string(human_token_path(data_dir)).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn init_engine(
    data_dir: Option<PathBuf>,
    policy_path: Option<PathBuf>,
    wrappers_path: Option<PathBuf>,
) -> Result<Arc<Engine>> {
    let dir = resolved_data_dir(data_dir);
    let pol = policy_path.unwrap_or_else(default_policy_path);
    let wrp = wrappers_path.unwrap_or_else(default_wrappers_path);
    let store = Arc::new(Store::open(&dir)?);
    let policy = Arc::new(PolicyEngine::load_or_default(Some(pol))?);
    let wrappers = Arc::new(WrapperRegistry::load_or_default(Some(wrp))?);
    Ok(Engine::with_wrappers(store, policy, wrappers))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "dscr=info,tower_http=warn".into()),
        )
        .with_writer(io::stderr)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Daemon { action } => match action {
            DaemonAction::Start {
                host,
                port,
                plugins,
                default_ui,
                allow_unauthenticated_human,
            } => {
                let plugin_registry = PluginRegistry::load(&plugins)?;
                if let Some(ref def_id) = default_ui {
                    if plugin_registry.get(def_id).is_none() {
                        anyhow::bail!(
                            "--default-ui '{def_id}' does not match any mounted --plugin"
                        );
                    }
                }
                let plugin_infos = plugin_registry.list_info(default_ui.as_deref());
                let engine = init_engine(cli.data_dir.clone(), cli.policy, cli.wrappers)?;
                let human_session_token = generate_human_session_token();
                let startup_otp = generate_login_otp();
                let mut pending_otps = HashSet::new();
                pending_otps.insert(startup_otp.clone());
                let _ = write_human_token_file(cli.data_dir.clone(), &human_session_token);
                let addr = format!("{host}:{port}");
                let listener = TcpListener::bind(&addr)
                    .await
                    .with_context(|| format!("failed to bind {addr}"))?;
                let state = AppState {
                    engine,
                    started_at_ms: now_ms(),
                    chat_cancels: Arc::new(Mutex::new(HashMap::new())),
                    human_session_token,
                    pending_otps: Arc::new(Mutex::new(pending_otps)),
                    human_session_cookies: Arc::new(Mutex::new(HashSet::new())),
                    allow_unauthenticated_human,
                    plugins: Arc::new(plugin_registry),
                    default_ui: default_ui.clone(),
                };
                let app = build_router(state);
                eprintln!("Deep Screen daemon listening on http://{addr}");
                eprintln!("  Web UI (one-time login link): http://{addr}/?otp={startup_otp}");
                for p in &plugin_infos {
                    let suffix = if p.is_default { " (default /)" } else { "" };
                    eprintln!("  Plugin [{}]: http://{addr}{}{suffix}", p.id, p.mount_url);
                }
                if default_ui.is_some() {
                    eprintln!("  Built-in UI: http://{addr}/_dscr/");
                }
                eprintln!("  API:     http://{addr}/api/v1/health");
                eprintln!("  MCP:     http://{addr}/mcp");
                axum::serve(listener, app).await?;
            }
            DaemonAction::Status => {
                let resp = reqwest::get(format!("{}/api/v1/health", cli.url)).await?;
                println!("{}", resp.text().await?);
            }
        },
        Commands::Inspect {
            workspace,
            include_external,
        } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let ws = workspace
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
                .to_string_lossy()
                .into_owned();
            let human = Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
            let snap = engine.inspect_environment(&human, &ws, include_external)?;
            println!("{}", serde_json::to_string_pretty(&snap)?);
        }
        Commands::Run {
            intent,
            interactive,
            timeout_ms,
            agent,
            token,
            wrappers,
            wrapper_args,
            cmd,
        } => {
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let wrapper_reqs: Vec<WrapperRequest> = wrappers
                .into_iter()
                .enumerate()
                .map(|(i, id)| WrapperRequest {
                    id,
                    args: if i == 0 { wrapper_args.clone() } else { vec![] },
                })
                .collect();
            let req = SubmitOperationRequest {
                command: cmd,
                cwd: Some(cwd.clone()),
                workspace: Some(cwd.to_string_lossy().into_owned()),
                env_overrides: BTreeMap::new(),
                interactive,
                timeout_ms,
                max_retries: 0,
                pty_size: None,
                locks: vec![],
                allocate_port_envs: vec![],
                wrapper: wrapper_reqs.first().cloned(),
                wrappers: wrapper_reqs,
                intent: Intent {
                    summary: intent,
                    ..Default::default()
                },
                graph_id: None,
                join_mode: JoinMode::All,
                depends_on: vec![],
                on_success: None,
                on_failure: None,
                reject_if_impossible: false,
            };
            let is_tty = io::stdin().is_terminal();
            let effective_agent = agent.or_else(|| {
                if is_tty {
                    None
                } else {
                    Some("cli-noninteractive".into())
                }
            });
            // Try running daemon first; fall back to local one-shot engine
            let client = reqwest::Client::new();
            let mut http_req = client
                .post(format!("{}/api/v1/operations", cli.url))
                .json(&req);
            if let Some(ref tok) = token {
                http_req = http_req.header(reqwest::header::AUTHORIZATION, format!("Bearer {tok}"));
            } else if effective_agent.is_none() {
                if let Some(tok) = read_human_token_file(cli.data_dir.clone()) {
                    http_req = http_req.header(HUMAN_TOKEN_HEADER, tok);
                }
            }
            if let Ok(resp) = http_req.send().await {
                if resp.status().is_success() {
                    println!("{}", resp.text().await?);
                    return Ok(());
                }
            }
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let principal = match effective_agent {
                Some(agent_name) => Principal::agent(agent_name, None),
                None => Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into())),
            };
            let res = engine.submit_operation(&principal, req)?;
            if res.operation.state == OperationState::AwaitingApproval {
                println!("{}", serde_json::to_string_pretty(&res)?);
                return Ok(());
            }
            let op_id = res.operation.id.clone();
            // Wait for settlement in standalone mode
            loop {
                let op = engine.store.get_operation(&op_id)?;
                if op.state.is_settled() {
                    let execs = engine.store.list_executions_for_op(&op_id)?;
                    if let Some(ex) = execs.last() {
                        let stream = if interactive {
                            LogStream::Pty
                        } else {
                            LogStream::Stdout
                        };
                        let out = engine.store.logs().read_tail(&ex.id, stream, 1024 * 1024)?;
                        io::stdout().write_all(&out.data)?;
                        let err = engine.store.logs().read_tail(
                            &ex.id,
                            LogStream::Stderr,
                            1024 * 1024,
                        )?;
                        io::stderr().write_all(&err.data)?;
                        if let Some(code) = ex.exit_code {
                            if code != 0 {
                                std::process::exit(code);
                            }
                        }
                    }
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        Commands::Wrappers => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            println!("{}", serde_json::to_string_pretty(&engine.wrappers().list())?);
        }
        Commands::Ps {
            all,
            sys,
            supervised_only,
            sort,
            limit,
        } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            if sys || supervised_only || sort.is_some() {
                let human =
                    Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
                let resp = engine.query_ps(
                    &human,
                    &PsQuery {
                        supervised_only,
                        sort,
                        limit,
                        ..Default::default()
                    },
                )?;
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else if all {
                let ops = engine.store.list_operations(None, 50)?;
                println!("{}", serde_json::to_string_pretty(&ops)?);
            } else {
                let active = engine.store.list_active_executions(None)?;
                println!("{}", serde_json::to_string_pretty(&active)?);
            }
        }
        Commands::Top {
            sort_by,
            limit,
            supervised_only,
            sample_ms,
        } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let human = Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
            let resp = engine.query_top(
                &human,
                &TopQuery {
                    sort_by: Some(sort_by),
                    limit: Some(limit),
                    supervised_only,
                    sample_ms: Some(sample_ms),
                    ..Default::default()
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&resp)?);
        }
        Commands::Lsof {
            pid,
            exec_id,
            kind,
            path_contains,
            listening_only,
            supervised_only,
            limit,
        } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let human = Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
            let resp = engine.query_lsof(
                &human,
                &LsofQuery {
                    pid,
                    exec_id,
                    kind,
                    path_contains,
                    listening_only,
                    supervised_only,
                    limit: Some(limit),
                    ..Default::default()
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&resp)?);
        }
        Commands::Proc { pid, include_env } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let human = Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
            let snap = engine.inspect_proc(&human, pid, include_env)?;
            println!("{}", serde_json::to_string_pretty(&snap)?);
        }
        Commands::Logs {
            exec_id,
            stderr,
            pty,
            trace,
        } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let stream = if trace {
                LogStream::Trace
            } else if pty {
                LogStream::Pty
            } else if stderr {
                LogStream::Stderr
            } else {
                LogStream::Stdout
            };
            let chunk = engine
                .store
                .logs()
                .read_tail(&exec_id, stream, 1024 * 1024)?;
            io::stdout().write_all(&chunk.data)?;
        }
        Commands::Graph { graph_id } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let g = engine.store.get_graph(&graph_id)?;
            println!("{}", serde_json::to_string_pretty(&g)?);
        }
        Commands::Approve {
            approval_id,
            deny,
            note,
            save_rule,
            require_wrapper,
            yes,
        } => {
            let allow_noninteractive =
                std::env::var("DEEP_SCREEN_ALLOW_NONINTERACTIVE_APPROVE").as_deref() == Ok("1");
            let is_tty = io::stdin().is_terminal();
            if !is_tty && !allow_noninteractive {
                anyhow::bail!(
                    "refusing to run `dscr approve` without an interactive TTY (footgun shield: approvals must be decided by a human in the Web UI or an interactive terminal)"
                );
            }
            if is_tty && !yes {
                let verb = if deny { "Deny" } else { "Approve" };
                eprint!("{verb} approval request {approval_id}? [y/N]: ");
                io::stderr().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                let ans = answer.trim().to_ascii_lowercase();
                if ans != "y" && ans != "yes" {
                    anyhow::bail!("aborted by user");
                }
            }
            // Prefer the running daemon so newly approved operations are dispatched immediately.
            if let Some(tok) = read_human_token_file(cli.data_dir.clone()) {
                let client = reqwest::Client::new();
                let resp = client
                    .post(format!(
                        "{}/api/v1/approvals/{}/decide",
                        cli.url, approval_id
                    ))
                    .header(HUMAN_TOKEN_HEADER, tok)
                    .json(&serde_json::json!({
                        "approve": !deny,
                        "note": note,
                        "save_rule": save_rule,
                        "require_wrapper": require_wrapper,
                    }))
                    .send()
                    .await;
                if let Ok(r) = resp {
                    if r.status().is_success() {
                        println!("{}", r.text().await?);
                        return Ok(());
                    }
                }
            }
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let human = Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
            let res = engine.decide_approval(
                &human,
                &approval_id,
                !deny,
                note,
                save_rule,
                require_wrapper,
            )?;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }
        Commands::Cancel { op_id } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let human = Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
            let op = engine.cancel_operation(&human, &op_id)?;
            println!("{}", serde_json::to_string_pretty(&op)?);
        }
        Commands::Kill { exec_id, signal } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let human = Principal::human(std::env::var("USER").unwrap_or_else(|_| "local".into()));
            engine.signal_execution(&human, &exec_id, &signal)?;
            println!("{{\"ok\":true}}");
        }
        Commands::Token { principal, session } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let p = Principal::agent(principal, session.or_else(|| Some(new_id("key"))));
            let raw = new_secret_token("dscr_tok");
            let record = engine.store.store_token_with_meta(&raw, &p, None, "cli")?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "token": raw,
                    "record": record,
                    "principal": p,
                }))?
            );
        }
        Commands::Mcp { agent, token } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let principal = if let Some(ref raw_tok) = token {
                match engine.store.lookup_token(raw_tok)? {
                    Some(p) if !p.is_human() => p,
                    Some(_) => anyhow::bail!("human tokens are not permitted for `dscr mcp`"),
                    None => anyhow::bail!("invalid or revoked agent token"),
                }
            } else {
                // Auto-assign a unique per-session agent key and principal
                let p = Principal::agent(&agent, Some(new_id("auto")));
                let raw_key = new_secret_token("dscr_tok");
                let _ = engine.store.store_token_with_meta(
                    &raw_key,
                    &p,
                    Some(format!("Auto-assigned MCP stdio ({agent})")),
                    "auto",
                );
                eprintln!(
                    "Deep Screen MCP stdio auto-assigned principal={} key={}",
                    p.id, raw_key
                );
                p
            };
            let stdin = io::stdin();
            let mut stdout = io::stdout();
            for line in stdin.lock().lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                let req: Value = match serde_json::from_str(&line) {
                    Ok(v) => v,
                    Err(e) => {
                        let err = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": Value::Null,
                            "error": { "code": -32700, "message": format!("parse error: {e}") }
                        });
                        writeln!(stdout, "{err}")?;
                        stdout.flush()?;
                        continue;
                    }
                };
                if let Some(resp) = handle_jsonrpc(&engine, &principal, req).await {
                    writeln!(stdout, "{resp}")?;
                    stdout.flush()?;
                }
            }
        }
        Commands::Chat { workspace, model } => {
            let providers = discover_providers();
            let active = providers.into_iter().find(|p| p.configured);
            let Some(prov) = active else {
                anyhow::bail!(
                    "No LLM provider API keys found in environment (set OPENAI_API_KEY, ANTHROPIC_API_KEY, GEMINI_API_KEY, etc.)"
                );
            };
            let chosen_model = match model {
                Some(m) => m,
                None => {
                    let live = list_provider_models(&prov.provider, false).await?;
                    live.into_iter()
                        .next()
                        .context("provider returned no available models; pass --model explicitly")?
                }
            };
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let ws = workspace
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
                .to_string_lossy()
                .into_owned();
            let session = create_session(
                &engine,
                ws,
                Some("CLI Chat".into()),
                prov.provider,
                chosen_model,
            )?;
            eprintln!(
                "Deep Screen chat session {} (type 'exit' to quit)",
                session.id
            );
            let stdin = io::stdin();
            loop {
                eprint!("\n> ");
                io::stderr().flush()?;
                let mut line = String::new();
                if stdin.read_line(&mut line)? == 0 {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed == "exit" || trimmed == "quit" {
                    break;
                }
                let cancel = CancellationToken::new();
                run_chat_turn(&engine, &session.id, trimmed, 10, cancel, |ev| match ev {
                    ChatStreamEvent::TextDelta { text } => print!("{text}"),
                    ChatStreamEvent::ToolCall { name, .. } => eprintln!("[tool] {name}"),
                    ChatStreamEvent::ApprovalRequired { approval_id, .. } => {
                        eprintln!("[approval required] run: dscr approve {approval_id}");
                    }
                    ChatStreamEvent::Error { message } => eprintln!("[error] {message}"),
                    _ => {}
                })
                .await?;
                println!();
            }
        }
        Commands::Export { workspace, out } => {
            let engine = init_engine(cli.data_dir, cli.policy, cli.wrappers)?;
            let bundle = engine.store.export_audit_bundle(workspace.as_deref())?;
            let json = serde_json::to_string_pretty(&bundle)?;
            if let Some(p) = out {
                std::fs::write(&p, json)?;
                eprintln!("Exported audit bundle to {}", p.display());
            } else {
                println!("{json}");
            }
        }
        Commands::Shim { exec_id, cmd } => {
            let status = std::process::Command::new(&cmd[0])
                .args(&cmd[1..])
                .status()
                .with_context(|| format!("shim failed to spawn {} for {exec_id}", cmd[0]))?;
            std::process::exit(status.code().unwrap_or(1));
        }
    }
    Ok(())
}
