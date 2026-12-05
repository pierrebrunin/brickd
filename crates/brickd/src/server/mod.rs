//! Socket de contrôle (JSON par ligne) utilisée par `brickctl`.
//!
//! Ce fichier lit les requêtes et les aiguille ; chaque domaine a son module.

mod controllers;
mod creations;
mod hubs;
mod watch;

use crate::daemon::Daemon;
use anyhow::{Context, Result, anyhow, bail};
use brick_core::ipc::{Reply, Request, method};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

pub fn bind(path: &Path) -> Result<UnixListener> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| trf!("création de {}", "creating {}", dir.display()))?;
    }
    let _ = std::fs::remove_file(path);
    let l =
        UnixListener::bind(path).with_context(|| trf!("écoute sur {}", "listening on {}", path.display()))?;
    // Accès réservé au propriétaire et au groupe (groupe `brickd` en service).
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    Ok(l)
}

pub async fn serve(d: Arc<Daemon>, l: UnixListener) {
    loop {
        match l.accept().await {
            Ok((s, _)) => {
                tokio::spawn(client(d.clone(), s));
            }
            Err(e) => {
                tracing::warn!("{}", trf!("socket de contrôle : {e}", "control socket: {e}"));
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// Canal de sortie d'une requête : événements de flux puis réponse finale.
#[derive(Clone)]
pub(crate) struct Out {
    id: u64,
    tx: mpsc::Sender<Reply>,
}

impl Out {
    pub(crate) async fn event<T: Serialize>(&self, v: &T) -> bool {
        let r = Reply {
            id: self.id,
            event: serde_json::to_value(v).ok(),
            ..Default::default()
        };
        self.tx.send(r).await.is_ok()
    }
    pub(crate) async fn closed(&self) {
        self.tx.closed().await
    }
}

async fn client(d: Arc<Daemon>, s: UnixStream) {
    let (r, mut w) = s.into_split();
    let (tx, mut rx) = mpsc::channel::<Reply>(256);
    let writer = tokio::spawn(async move {
        while let Some(rep) = rx.recv().await {
            let mut line = serde_json::to_vec(&rep).unwrap_or_default();
            line.push(b'\n');
            if w.write_all(&line).await.is_err() {
                break;
            }
        }
    });
    let mut lines = BufReader::new(r).lines();
    let mut tasks = vec![];
    while let Ok(Some(line)) = lines.next_line().await {
        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx
                    .send(Reply {
                        id: 0,
                        error: Some(trf!("requête illisible : {e}", "unreadable request: {e}")),
                        ..Default::default()
                    })
                    .await;
                continue;
            }
        };
        let out = Out {
            id: req.id,
            tx: tx.clone(),
        };
        let d = d.clone();
        tasks.push(tokio::spawn(async move {
            let id = req.id;
            let m = req.method.clone();
            let rep = match dispatch(d, req, out.clone()).await {
                Ok(v) => Reply {
                    id,
                    result: Some(v),
                    ..Default::default()
                },
                Err(e) => {
                    tracing::debug!("{m} : {e:#}");
                    Reply {
                        id,
                        error: Some(format!("{e:#}")),
                        ..Default::default()
                    }
                }
            };
            let _ = out.tx.send(rep).await;
        }));
    }
    // Client parti : on arrête ses flux en cours.
    for t in tasks {
        t.abort();
    }
    drop(tx);
    let _ = writer.await;
}

pub(crate) fn params<T: DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|e| {
        anyhow!(
            "{}",
            trf!("paramètres invalides : {e}", "invalid parameters: {e}")
        )
    })
}

pub(crate) fn ok() -> Result<Value> {
    Ok(Value::Null)
}

pub(crate) fn json<T: Serialize>(v: T) -> Result<Value> {
    Ok(serde_json::to_value(v)?)
}

/// Remet le pilotage en route quand un client exclusif se termine.
async fn dispatch(d: Arc<Daemon>, req: Request, out: Out) -> Result<Value> {
    let p = req.params;
    match req.method.as_str() {
        method::STATUS => json(d.status()),
        method::RELOAD => creations::reload(&d),
        method::CREATION_USE => creations::use_creation(&d, p),
        method::CREATION_SAVE => creations::creation_save(&d, params(p)?),
        method::CREATION_DELETE => creations::delete(&d, p),
        method::PROFILE_USE => creations::use_profile(&d, p),
        method::SEQUENCE_RUN => creations::run_sequence(&d, p),
        method::SEQUENCE_STOP => creations::stop_sequences(&d),
        method::STOP_ALL => creations::stop_all(&d),
        method::HUB_SCAN => hubs::hub_scan(&d, params(p)?, out).await,
        method::HUB_IDENTIFY => hubs::hub_identify(&d, params(p)?).await,
        method::HUB_RENAME => hubs::rename(&d, p).await,
        method::HUB_OFF => hubs::off(&d, p).await,
        method::HUB_RELEASE => hubs::release(&d, p),
        method::HUB_TEST => hubs::test(&d, p).await,
        method::HUB_FIRMWARE_INFO => hubs::firmware_info(&d, p).await,
        method::HUB_FIRMWARE_FLASH => hubs::firmware_flash(&d, p, out).await,
        method::CONTROLLER_LIST => json(controllers::controller_list(&d).await),
        method::CONTROLLER_SCAN => controllers::controller_scan(&d, out).await,
        method::CONTROLLER_PAIR => controllers::controller_pair(&d, params(p)?).await,
        method::CONTROLLER_CONNECT => controllers::controller_connect(&d, params(p)?).await,
        method::CONTROLLER_FORGET => controllers::forget(&d, p).await,
        method::CONTROLLER_RUMBLE => controllers::rumble(&d, p).await,
        method::INPUT_WATCH => watch::inputs(&d, p, out).await,
        method::OUTPUT_WATCH => watch::outputs(&d, out).await,
        method::DEBUG_ADVERTS => watch::debug_adverts(&d, out).await,
        m => bail!("{}", trf!("méthode inconnue : {m}", "unknown method: {m}")),
    }
}
