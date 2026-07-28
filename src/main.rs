//! jackfield entrypoint: env config + simple flags (--validate, --port),
//! tracing init, boot sequence, serve with graceful shutdown.

use jackfield::billing;
use jackfield::catalog::Catalog;
use jackfield::config::Config;
use jackfield::state::AppState;
use std::net::SocketAddr;
use std::process::ExitCode;

fn init_tracing(config: &Config) {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,jackfield=info"));
    if config.log_format == "json" {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
}

fn main() -> ExitCode {
    let mut config = Config::from_env();
    let mut validate_only = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--validate" => validate_only = true,
            "--port" => match args.next().and_then(|p| p.parse::<u16>().ok()) {
                Some(p) => config.port = p,
                None => {
                    eprintln!("--port requires a number");
                    return ExitCode::from(2);
                }
            },
            "--help" | "-h" => {
                println!("jackfield {} — the patchbay for AI agents", jackfield::VERSION);
                println!("usage: jackfield [--validate] [--port <n>]");
                println!("config via JF_* env vars (see docs).");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown flag '{}'; try --help", other);
                return ExitCode::from(2);
            }
        }
    }

    // --validate: load + validate the catalog, list every problem, exit.
    if validate_only {
        let (catalog, report) = Catalog::load(&config.catalog_dir);
        println!(
            "catalog source: {} ({})",
            report.source,
            config.catalog_dir.display()
        );
        for w in &report.warnings {
            println!("warn: {}", w);
        }
        for p in &report.problems {
            println!("PROBLEM: {}", p);
        }
        println!(
            "{} tool(s) loaded, {} problem(s), {} warning(s)",
            catalog.tools.len(),
            report.problems.len(),
            report.warnings.len()
        );
        return if report.problems.is_empty() {
            println!("catalog OK");
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    init_tracing(&config);

    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("failed to start tokio runtime: {}", e);
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fatal: {:#}", e);
            ExitCode::FAILURE
        }
    }
}

async fn run(config: Config) -> anyhow::Result<()> {
    // Load + validate catalog (invalid manifests: warn + skip at boot).
    let (catalog, report) = Catalog::load(&config.catalog_dir);
    for w in &report.warnings {
        tracing::warn!("catalog: {}", w);
    }
    for p in &report.problems {
        tracing::warn!("catalog: manifest skipped: {}", p);
    }
    tracing::info!(
        tools = catalog.tools.len(),
        source = report.source,
        "catalog loaded"
    );

    let dev_mode = config.dev_mode;
    let admin_token_generated = config.admin_token_generated;
    let state = AppState::build(config, catalog).await?;

    // Seed a dev key when dev mode is on and no keys exist.
    if dev_mode && billing::key_count(&state.db).await? == 0 {
        let (plaintext, record) = billing::create_key(&state.db, "dev key").await?;
        let seed_micro = 100_000 * billing::MICRO_PER_CREDIT;
        billing::credit(&state.db, &record.id, seed_micro, "seed", "dev mode seed").await?;
        println!("dev key (100000 credits, printed once): {}", plaintext);
    }
    if admin_token_generated {
        println!("admin token (generated this boot): {}", state.config.admin_token);
    }
    if dev_mode && state.config.facilitator_url.is_none() {
        println!(
            "dev pay token (x402 dev facilitator; put in payload.devToken): {}",
            state.config.dev_pay_token
        );
    }

    let addr = SocketAddr::from(([0, 0, 0, 0], state.config.port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!(
        "jackfield {} — {} tool(s) on the field — listening on http://{}",
        jackfield::VERSION,
        state.catalog.tools.len(),
        addr
    );

    let app = jackfield::api::router(state);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    tracing::info!("shutdown complete");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
