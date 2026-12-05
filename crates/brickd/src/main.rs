//! brickd : démon qui pilote des hubs Bluetooth (LEGO Powered Up…) avec des
//! manettes de jeu. Se configure avec `brickctl`.

mod bt;
mod daemon;
mod firmware;
mod hubs;
mod input;
mod server;

use anyhow::Result;
use brick_core::config;
use std::sync::Arc;
use tracing_subscriber::prelude::*;
use tracing_subscriber::{EnvFilter, fmt};

fn init_logging(level: &str) {
    let filter = EnvFilter::try_from_env("BRICKD_LOG")
        .unwrap_or_else(|_| EnvFilter::new(format!("brickd={level},warn")));
    let registry = tracing_subscriber::registry().with(filter);
    // Sous systemd, on écrit directement dans le journal.
    if stderr_is_journal()
        && let Ok(j) = tracing_journald::layer()
    {
        registry.with(j.with_syslog_identifier("brickd".into())).init();
        return;
    }
    registry.with(fmt::layer().with_target(false)).init();
}

/// Vrai si la sortie d'erreur est reliée au journal (et pas seulement si
/// JOURNAL_STREAM est hérité d'un terminal lancé par systemd).
fn stderr_is_journal() -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(v) = std::env::var_os("JOURNAL_STREAM") else {
        return false;
    };
    let Some((dev, ino)) = v.to_str().and_then(|s| s.split_once(':')) else {
        return false;
    };
    let Ok(meta) = std::fs::metadata("/proc/self/fd/2") else {
        return false;
    };
    dev.parse::<u64>() == Ok(meta.dev()) && ino.parse::<u64>() == Ok(meta.ino())
}

#[tokio::main]
async fn main() -> Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("brickd {}", brick_core::VERSION);
        return Ok(());
    }
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "brickd {} — pilote des hubs Bluetooth avec des manettes.\n\n\
             Se lance comme service (systemctl start brickd) et se configure avec brickctl.\n\n\
             Variables d'environnement :\n  \
             BRICKD_CONFIG_DIR  configuration (défaut /etc/brickd)\n  \
             BRICKD_STATE_DIR   état (défaut /var/lib/brickd)\n  \
             BRICKD_SOCKET      socket de contrôle (défaut /run/brickd/brickd.sock)\n  \
             BRICKD_LOG         filtre de journalisation (ex. brickd=debug)",
            brick_core::VERSION
        );
        return Ok(());
    }

    let settings = match config::load_settings() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            config::Settings::default()
        }
    };
    init_logging(&settings.log_level);
    tracing::info!("brickd {} démarre", brick_core::VERSION);

    let bt = bt::Bt::new(settings.adapter.as_deref()).await?;
    // Agent d'appairage « sans saisie » : suffisant pour les manettes.
    let _agent = match bt
        .session
        .register_agent(bluer::agent::Agent {
            request_default: false,
            ..Default::default()
        })
        .await
    {
        Ok(h) => Some(h),
        Err(e) => {
            tracing::warn!("agent d'appairage non enregistré : {e}");
            None
        }
    };

    let (input_tx, input_rx) = tokio::sync::mpsc::channel(1024);
    let inputs = input::Inputs::start(input_tx.clone(), settings.keyboards);
    let d = Arc::new(daemon::Daemon::new(bt, inputs, settings, input_tx));

    let state = config::load_state();
    d.load(state.active_creation.clone());

    let listener = server::bind(&config::paths::socket())?;
    tracing::info!("socket de contrôle : {}", config::paths::socket().display());
    tokio::spawn(server::serve(d.clone(), listener));
    tokio::spawn(d.clone().run(input_rx));

    let _ = sd_notify::notify(&[sd_notify::NotifyState::Ready]);

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
    loop {
        tokio::select! {
            _ = term.recv() => break,
            _ = tokio::signal::ctrl_c() => break,
            _ = hup.recv() => {
                tracing::info!("rechargement de la configuration");
                d.reload();
            }
        }
    }
    tracing::info!("arrêt : moteurs à zéro");
    let _ = sd_notify::notify(&[sd_notify::NotifyState::Stopping]);
    d.shutdown().await;
    let _ = std::fs::remove_file(config::paths::socket());
    Ok(())
}
