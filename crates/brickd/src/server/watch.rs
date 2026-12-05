//! Flux continus : entrées des manettes, sorties, annonces Bluetooth.

use super::{Out, ok, params};
use crate::bt;
use crate::daemon::Daemon;
use crate::sync::LockExt;
use anyhow::Result;
use brick_core::ipc::{self};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub(super) async fn debug_adverts(d: &Arc<Daemon>, out: Out) -> Result<Value> {
    let _guard = d.bt.discover();
    let mut seen = d.bt.seen();
    loop {
        tokio::select! {
            _ = out.closed() => break,
            a = seen.recv() => {
                let Ok(addr) = a else { continue };
                let Ok(dev) = d.bt.device(addr) else { continue };
                let name = dev.name().await.ok().flatten().unwrap_or_default();
                let rssi = dev.rssi().await.ok().flatten();
                let mdata = dev.manufacturer_data().await.ok().flatten().unwrap_or_default();
                let uuids = dev.uuids().await.ok().flatten().unwrap_or_default();
                let mut line = trf!("{} rssi={:?} nom={name:?}", "{} rssi={:?} name={name:?}", bt::fmt_addr(addr), rssi);
                for (id, data) in mdata {
                    let hex: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
                    line.push_str(&trf!(" fabricant[{id:#06x}]={}", " manufacturer[{id:#06x}]={}", hex.join("")));
                }
                for u in uuids {
                    line.push_str(&format!(" service={u}"));
                }
                if !out.event(&line).await { break }
            }
        }
    }
    ok()
}

/// Pilotage suspendu tant qu'un assistant écoute en mode exclusif.
struct PauseGuard(Arc<Daemon>);

impl Drop for PauseGuard {
    fn drop(&mut self) {
        let mut c = self.0.core.locked();
        c.ctl.pause = c.ctl.pause.saturating_sub(1);
        if c.ctl.pause == 0 {
            tracing::info!("{}", tr!("pilotage repris", "control resumed"));
        }
    }
}

pub(super) async fn inputs(d: &Arc<Daemon>, p: Value, out: Out) -> Result<Value> {
    let w: ipc::WatchInputs = params(p).unwrap_or_default();
    let _guard = if w.exclusive {
        d.core.locked().ctl.pause += 1;
        tracing::info!(
            "{}",
            tr!(
                "pilotage suspendu (assistant en cours)",
                "control suspended (wizard running)"
            )
        );
        Some(PauseGuard(d.clone()))
    } else {
        None
    };
    let mut rx = d.input_events.subscribe();
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => if !out.event(&ev).await { break },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            _ = out.closed() => break,
        }
    }
    ok()
}

pub(super) async fn outputs(d: &Arc<Daemon>, out: Out) -> Result<Value> {
    let mut rx = d.outputs.subscribe();
    loop {
        tokio::select! {
            r = rx.changed() => {
                if r.is_err() { break }
                let snap = rx.borrow_and_update().clone();
                if !out.event(&snap).await { break }
                // Au plus 10 rafraîchissements par seconde.
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            _ = out.closed() => break,
        }
    }
    ok()
}
