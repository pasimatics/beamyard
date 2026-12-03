//! `beamyard-mcp`: MCP server for building Beamyard stages.

use anyhow::Context;
use by_mcp::backend::{Backend, FileBackend};
use by_mcp::control_client::ControlClient;
use by_mcp::fixtures::FixtureLibrary;
use by_mcp::{BeamyardServer, default_assets_dir};
use clap::Parser;
use rmcp::ServiceExt;
use std::path::PathBuf;

/// MCP server that lets AI assistants build Beamyard stages, truss and
/// lighting rigs.
#[derive(Parser, Debug)]
#[command(name = "beamyard-mcp", version)]
struct Args {
    /// Edit this project file (.byard); created on first save if missing.
    #[arg(long, conflicts_with = "live")]
    project: Option<PathBuf>,
    /// Save the project after every change (with --project).
    #[arg(long)]
    autosave: bool,
    /// Control the running app instead of a file, e.g. ws://127.0.0.1:7800/control.
    #[arg(long, value_name = "URL")]
    live: Option<String>,
    /// Serve streamable HTTP on this address (e.g. 127.0.0.1:7801) instead of stdio.
    #[arg(long, value_name = "ADDR")]
    http: Option<String>,
    /// Library asset directory (default: auto-detected assets/library).
    #[arg(long)]
    assets: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Logs go to stderr: stdout carries the MCP protocol in stdio mode.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();

    let backend = match &args.live {
        Some(url) => Backend::Live(ControlClient::connect(url).await?),
        None => Backend::File(FileBackend::open(args.project.clone(), args.autosave)?),
    };
    let assets = args.assets.clone().unwrap_or_else(default_assets_dir);
    let fixtures = FixtureLibrary::scan(&assets.join("fixtures"));
    for (f, e) in &fixtures.errors {
        tracing::warn!("cannot read fixture {f}: {e}");
    }
    tracing::info!(
        "beamyard-mcp: {} ({} fixture types from {})",
        backend.describe(),
        fixtures.types.len(),
        assets.display()
    );
    let server = BeamyardServer::new(backend, by_library::Catalog::builtin(), fixtures);

    match &args.http {
        None => {
            let service = server
                .serve(rmcp::transport::stdio())
                .await
                .context("starting stdio transport")?;
            service.waiting().await?;
        }
        Some(addr) => serve_http(server, addr).await?,
    }
    Ok(())
}

async fn serve_http(server: BeamyardServer, addr: &str) -> anyhow::Result<()> {
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    };
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default(),
    );
    let router = axum::Router::new().nest_service("/mcp", service);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(
        "streamable HTTP MCP endpoint: http://{}/mcp",
        listener.local_addr()?
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
