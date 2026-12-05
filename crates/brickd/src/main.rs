//! brickd : démon qui pilote des hubs Bluetooth (LEGO Powered Up…) avec des
//! manettes de jeu. Se configure avec `brickctl`.

#[macro_use]
extern crate brick_core;

mod bt;
mod control;
mod daemon;
mod firmware;
mod hubs;
mod input;
mod links;
mod server;
mod sync;
#[cfg(test)]
mod uinput_tests;

use anyhow::Result;
use brick_core::config;
use std::os::unix::fs::MetadataExt as _;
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
            "{}",
            trf!(
                "brickd {} — pilote des hubs Bluetooth avec des manettes.\n\nSe lance comme service (systemctl start brickd) et se configure avec brickctl.\n\nVariables d'environnement :\n  BRICKD_CONFIG_DIR  configuration (défaut /etc/brickd)\n  BRICKD_STATE_DIR   état (défaut /var/lib/brickd)\n  BRICKD_SOCKET      socket de contrôle (défaut /run/brickd/brickd.sock)\n  BRICKD_LOG         filtre de journalisation (ex. brickd=debug)",
                "brickd {} — drives Bluetooth hubs with gamepads.\n\nRuns as a service (systemctl start brickd) and is configured with brickctl.\n\nEnvironment variables:\n  BRICKD_CONFIG_DIR  configuration (default /etc/brickd)\n  BRICKD_STATE_DIR   state (default /var/lib/brickd)\n  BRICKD_SOCKET      control socket (default /run/brickd/brickd.sock)\n  BRICKD_LOG         log filter (e.g. brickd=debug)\n  BRICKD_LANG        message language (fr or en; default: system locale)",
                brick_core::VERSION
            )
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
    if let Some(l) = settings
        .language
        .as_deref()
        .and_then(brick_core::i18n::Lang::from_locale)
    {
        brick_core::i18n::set(l);
    }
    init_logging(&settings.log_level);
    tracing::info!(
        "{}",
        trf!("brickd {} démarre", "brickd {} starting", brick_core::VERSION)
    );

    let bt = bt::Bt::new(settings.adapter.as_deref()).await?;
    // Agent d'appairage « sans saisie » : il accepte les confirmations
    // demandées par BlueZ (appairage « Just Works » des manettes). Ce n'est
    // pas l'agent par défaut : il ne sert qu'aux appairages lancés par brickd.
    let _agent = match bt
        .session
        .register_agent(bluer::agent::Agent {
            request_default: false,
            request_confirmation: Some(Box::new(|r| {
                tracing::info!(
                    "{}",
                    trf!(
                        "confirmation d'appairage acceptée : {}",
                        "pairing confirmation accepted: {}",
                        r.device
                    )
                );
                Box::pin(async { Ok(()) })
            })),
            request_authorization: Some(Box::new(|r| {
                tracing::info!(
                    "{}",
                    trf!(
                        "autorisation d'appairage accordée : {}",
                        "pairing authorization granted: {}",
                        r.device
                    )
                );
                Box::pin(async { Ok(()) })
            })),
            authorize_service: Some(Box::new(|_| Box::pin(async { Ok(()) }))),
            ..Default::default()
        })
        .await
    {
        Ok(h) => Some(h),
        Err(e) => {
            tracing::warn!(
                "{}",
                trf!(
                    "agent d'appairage non enregistré : {e}",
                    "pairing agent not registered: {e}"
                )
            );
            None
        }
    };

    let (input_tx, input_rx) = tokio::sync::mpsc::channel(1024);
    let inputs = input::Inputs::start(input_tx.clone(), settings.keyboards);
    let d = Arc::new(daemon::Daemon::new(bt, inputs, settings, input_tx));

    let state = config::load_state();
    d.load(state.active_creation.clone());

    let listener = server::bind(&config::paths::socket())?;
    // Identité du socket créé : à l'arrêt, on ne supprime que le nôtre (un
    // nouveau démon a pu le remplacer entre-temps).
    let socket_id = std::fs::metadata(config::paths::socket())
        .ok()
        .map(|m| (m.dev(), m.ino()));
    tracing::info!(
        "{}",
        trf!(
            "socket de contrôle : {}",
            "control socket: {}",
            config::paths::socket().display()
        )
    );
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
                tracing::info!("{}", tr!("rechargement de la configuration", "reloading the configuration"));
                d.reload();
            }
        }
    }
    tracing::info!(
        "{}",
        tr!("arrêt : moteurs à zéro", "stopping: motors set to zero")
    );
    let _ = sd_notify::notify(&[sd_notify::NotifyState::Stopping]);
    d.shutdown().await;
    let current = std::fs::metadata(config::paths::socket())
        .ok()
        .map(|m| (m.dev(), m.ino()));
    if current.is_some() && current == socket_id {
        let _ = std::fs::remove_file(config::paths::socket());
    }
    Ok(())
}
