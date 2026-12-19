//! labui-engine — one binary, two modes (docs/DESKTOP_APP_PLAN.md §1):
//!
//!   labui-engine serve                     # headless server mode (Tailscale)
//!   labui-engine serve --token-stdin --port <p>   # desktop mode (Tauri spawns)
//!
//! M0 skeleton: config + data lock + /api/ready + SPA serving.

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use labui_core::{lock, Config};

#[derive(Parser, Debug)]
#[command(name = "labui-engine", version, about = "LabUI Rust engine")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Serve the API + SPA (default when no subcommand is given).
    Serve(ServeArgs),
}

#[derive(clap::Args, Debug)]
struct ServeArgs {
    #[arg(long)]
    host: Option<String>,
    #[arg(long)]
    port: Option<u16>,
    /// Bearer token for loopback auth (desktop mode). Omit for server mode.
    #[arg(long)]
    token: Option<String>,
    /// Read the launch credential from the parent pipe, never the command line.
    #[arg(long, conflicts_with = "token")]
    token_stdin: bool,
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Built React SPA directory.
    #[arg(long)]
    spa: Option<PathBuf>,
    /// labui.env file (defaults to ~/.config/labui/labui.env when present).
    #[arg(long)]
    env_file: Option<PathBuf>,
    /// Independent app library: ignore legacy environment/config and repo data.
    #[arg(long, requires = "data_dir", conflicts_with = "env_file")]
    standalone: bool,
    /// Skip the single-writer lock (read-only development only).
    #[arg(long, default_value_t = false)]
    no_lock: bool,
    /// Enable write paths (sessions on disk). Only after the adoption wizard
    /// has stopped the Python service for this data dir.
    #[arg(long, default_value_t = false)]
    allow_writes: bool,
    /// Exit when stdin closes (desktop shell holds the pipe; guarantees the
    /// engine dies with its parent even on SIGKILL — cross-platform).
    #[arg(long, default_value_t = false)]
    watch_stdin: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "labui_engine=info,labui_api=info,labui_core=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let args = match cli.command {
        Some(Command::Serve(a)) => a,
        None => ServeArgs {
            host: None,
            port: None,
            token: None,
            token_stdin: false,
            data_dir: None,
            spa: None,
            env_file: None,
            standalone: false,
            no_lock: false,
            allow_writes: false,
            watch_stdin: false,
        },
    };

    let env_file = args.env_file.or_else(|| {
        if args.standalone { return None; }
        let home = std::env::var("HOME").ok()?;
        let p = PathBuf::from(home).join(".config/labui/labui.env");
        p.exists().then_some(p)
    });
    let mut cfg = if args.standalone {
        Config::try_standalone(args.data_dir.clone().expect("--standalone requires --data-dir"))?
    } else {
        Config::load(env_file.as_deref())
    };
    if let Some(h) = args.host {
        cfg.host = h;
    }
    if let Some(p) = args.port {
        cfg.port = p;
    }
    cfg.token = if args.token_stdin {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        anyhow::ensure!(line.ends_with('\n'), "missing launch credential");
        Some(line.trim_end_matches(['\r', '\n']).to_owned())
    } else {
        args.token.or_else(|| std::env::var("LABUI_TOKEN").ok())
    };
    if let Some(t) = &cfg.token {
        anyhow::ensure!(!t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic()), "invalid engine token");
    }
    if let Some(d) = args.data_dir {
        cfg.data_dir = d;
    }
    cfg.allow_writes = args.allow_writes;
    cfg.spa_dir = args.spa.or_else(labui_api::default_spa_dir);
    // Tauri packages the reference Markdown beside the SPA. Keep user-installed
    // standards in the independent library ahead of the bundled default.
    if cfg.standalone && cfg.skills_dir_override.is_none() && !cfg.rag_data_dir().join("skills").exists() {
        if let Some(resources) = cfg.spa_dir.as_deref().and_then(std::path::Path::parent) {
            let bundled = resources.join("writing-standards");
            if bundled.join("nanobubble-paper-writer/SKILL.md").is_file() {
                cfg.skills_dir_override = Some(bundled);
            }
        }
    }
    anyhow::ensure!(!(args.no_lock && cfg.allow_writes), "--no-lock is read-only; it cannot be combined with --allow-writes");
    let loopback = cfg.host == "localhost" || cfg.host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    anyhow::ensure!(loopback || cfg.token.as_ref().is_some_and(|t| !t.is_empty()),
        "non-loopback binding requires --token (or LABUI_TOKEN); prefer loopback behind Tailscale Serve");

    let _lock = if args.no_lock {
        tracing::warn!("running without the single-writer data lock (dev only)");
        None
    } else {
        Some(lock::acquire(&cfg.data_dir)?)
    };

    let listener = tokio::net::TcpListener::bind((cfg.host.as_str(), cfg.port)).await?;
    let addr = listener.local_addr()?;
    let announce = cfg.port == 0;
    cfg.port = addr.port();
    let (app, state) = labui_api::router_with_state(cfg.clone());
    tracing::info!(data_dir = %cfg.data_dir.display(), spa = ?cfg.spa_dir,
        auth = cfg.token.is_some(), "labui-engine listening on http://{addr}");
    if announce {
        use std::io::Write;
        writeln!(std::io::stdout(), "LABUI_PORT={}", addr.port())?;
        std::io::stdout().flush()?;
    }
    let scout = state.scout.clone();
    let scheduler = tokio::spawn(scout.clone().schedule());
    let journals=state.journals.clone();
    let corpus_scheduler=tokio::spawn(journals.clone().schedule());
    // Auto-index watcher (RAG_INGEST_POLL_INTERVAL, default 120s) — write-gated.
    if cfg.allow_writes {
        let st = state.ingest.clone();
        let poll = cfg.setting("RAG_INGEST_POLL_INTERVAL", "120")
            .parse::<u64>().ok()
            .unwrap_or(120);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(poll)).await;
                if let Err(e) = labui_ingest::pipeline::run_scan(&cfg, st.clone(), None).await {
                    tracing::warn!("auto-index: {e}");
                }
            }
        });
    }
    let (stdin_tx, stdin_rx) = tokio::sync::oneshot::channel::<()>();
    if args.watch_stdin {
        std::thread::spawn(move || {
            // Blocks until the parent shell closes the pipe (or dies).
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            tracing::info!("stdin closed — parent shell gone, shutting down");
            let _ = stdin_tx.send(());
        });
    }
    let app = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(stdin_rx))
        .await;
    scheduler.abort();
    corpus_scheduler.abort();
    journals.stop();
    scout.stop()?;
    result?;
    Ok(())
}

async fn shutdown_signal(stdin_rx: tokio::sync::oneshot::Receiver<()>) {
    let ctrl_c = async {
        tokio::signal::ctrl_c().await.expect("install Ctrl-C handler");
    };
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
        _ = stdin_rx => {},
    }
    tracing::info!("shutting down");
}
