//! Requêtes sur les hubs : recherche, essais, renommage, firmware.

use super::{Out, json, ok, params};
use crate::bt;
use crate::daemon::Daemon;
use crate::hubs::Command;
use crate::sync::LockExt;
use anyhow::{Result, bail};
use bluer::Address;
use brick_core::catalog::HubKind;
use brick_core::ipc::{self, ScannedHub};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

pub(super) async fn kind_of(d: &Daemon, addr: Address) -> Result<HubKind> {
    let dev = d.bt.device(addr)?;
    match bt::classify_hub(&dev).await {
        Some(bt::Classified { kind: Some(k), .. }) => Ok(k),
        Some(bt::Classified { bootloader: true, .. }) => bail!(
            "{}",
            tr!(
                "ce hub est en mode mise à jour du firmware",
                "this hub is in firmware update mode"
            )
        ),
        _ => bail!(
            "{}",
            trf!(
                "type de hub inconnu pour {addr} : relancer un scan avec le hub allumé",
                "unknown hub type for {addr}: scan again with the hub switched on"
            )
        ),
    }
}

pub(super) async fn probe(
    d: &Arc<Daemon>,
    address: &str,
    kind: Option<HubKind>,
) -> Result<Arc<crate::hubs::HubHandle>> {
    let addr = bt::parse_addr(address)?;
    let kind = match kind {
        Some(k) => k,
        None => {
            let known = d
                .core
                .lock()
                .unwrap()
                .links
                .hubs
                .values()
                .find(|h| h.spec.address == addr)
                .map(|h| h.spec.kind);
            match known {
                Some(k) => k,
                None => kind_of(d, addr).await?,
            }
        }
    };
    let h = d.probe(addr, kind)?;
    if !h.wait_connected(Duration::from_secs(20)).await {
        let err = h.status().last_error.unwrap_or_else(|| {
            tr!(
                "hub introuvable (allumé ? à portée ?)",
                "hub not found (switched on? in range?)"
            )
            .into()
        });
        bail!(
            "{}",
            trf!(
                "connexion au hub impossible : {err}",
                "cannot connect to the hub: {err}"
            )
        );
    }
    Ok(h)
}

pub(super) async fn hub_identify(d: &Arc<Daemon>, t: ipc::HubTarget) -> Result<Value> {
    let h = probe(d, &t.address, t.kind).await?;
    h.command(Command::Identify).await?;
    // Laisse le temps au hub de décrire ses ports.
    for _ in 0..20 {
        if !h.status().devices.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    json(h.status())
}

pub(super) async fn hub_scan(d: &Arc<Daemon>, p: ipc::ScanParams, out: Out) -> Result<Value> {
    let secs = if p.seconds == 0 { 15 } else { p.seconds.min(120) };
    let _guard = d.bt.discover();
    let mut seen = d.bt.seen();
    let known: HashMap<Address, String> = {
        let core = d.core.locked();
        core.links
            .hubs
            .iter()
            .map(|(n, h)| (h.spec.address, n.clone()))
            .collect()
    };
    let mut last: HashMap<Address, (Instant, Option<i16>)> = HashMap::new();

    let report = |addr: Address| {
        let d = d.clone();
        let known = known.get(&addr).cloned();
        async move {
            let dev = d.bt.device(addr).ok()?;
            let rssi = dev.rssi().await.ok().flatten();
            // Sans signal mesuré ni connexion, c'est une entrée du cache de
            // BlueZ (appareil absent ou renommé) : on l'ignore.
            if rssi.is_none() && !dev.is_connected().await.unwrap_or(false) {
                return None;
            }
            let c = bt::classify_hub(&dev).await?;
            let name = dev.name().await.ok().flatten();
            Some(ScannedHub {
                address: bt::fmt_addr(addr),
                name,
                kind: c.kind,
                support: c.kind.map(|k| k.info().support),
                rssi,
                bootloader: c.bootloader,
                known_as: known,
                hardware: lego_hardware(&dev).await,
            })
        }
    };

    // Hubs déjà connectés (ils n'émettent plus d'annonces).
    for addr in d.bt.adapter.device_addresses().await.unwrap_or_default() {
        if let Ok(dev) = d.bt.device(addr)
            && (dev.is_connected().await.unwrap_or(false) || dev.rssi().await.ok().flatten().is_some())
            && let Some(h) = report(addr).await
        {
            last.insert(addr, (Instant::now(), h.rssi));
            if !out.event(&h).await {
                return ok();
            }
        }
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => break,
            _ = out.closed() => break,
            a = seen.recv() => {
                let Ok(addr) = a else { continue };
                if let Some((t, _)) = last.get(&addr)
                    && t.elapsed() < Duration::from_secs(1) {
                        continue;
                    }
                if let Some(h) = report(addr).await {
                    let changed = last.get(&addr).map(|(_, r)| *r != h.rssi).unwrap_or(true);
                    last.insert(addr, (Instant::now(), h.rssi));
                    if changed && !out.event(&h).await {
                        break;
                    }
                }
            }
        }
    }
    ok()
}

pub(super) async fn lego_hardware(dev: &bluer::Device) -> Option<HubKind> {
    let m = dev.modalias().await.ok().flatten()?;
    if m.vendor != brick_core::lwp3::MANUFACTURER_ID as u32 {
        return None;
    }
    HubKind::from_lwp3_system_type(m.product as u8)
}

pub(super) async fn rename(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let r: ipc::HubRename = params(p)?;
    let h = probe(d, &r.address, None).await?;
    let (tx, rx) = oneshot::channel();
    h.command(Command::Rename(r.name, tx)).await?;
    rx.await??;
    ok()
}

pub(super) async fn off(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let t: ipc::HubTarget = params(p)?;
    let h = probe(d, &t.address, t.kind).await?;
    let (tx, rx) = oneshot::channel();
    h.command(Command::SwitchOff(tx)).await?;
    rx.await??;
    d.release_probe(bt::parse_addr(&t.address)?);
    ok()
}

pub(super) fn release(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let t: ipc::HubTarget = params(p)?;
    d.release_probe(bt::parse_addr(&t.address)?);
    ok()
}

pub(super) async fn test(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let t: ipc::HubTest = params(p)?;
    let h = probe(d, &t.address, None).await?;
    if h.spec.kind.port(&t.port).is_none() {
        bail!(
            "{}",
            trf!(
                "le port {} n'existe pas sur un {}",
                "port {} does not exist on a {}",
                t.port,
                h.spec.kind
            )
        );
    }
    h.command(Command::Test {
        port: t.port,
        value: (t.value / 100.0).clamp(-1.0, 1.0),
        duration: Duration::from_millis(t.duration_ms.min(10_000)),
    })
    .await?;
    ok()
}

pub(super) async fn firmware_info(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let t: ipc::BootloaderTarget = params(p).unwrap_or_default();
    json(crate::firmware::info(&d.bt, t.address.as_deref()).await?)
}

pub(super) async fn firmware_flash(d: &Arc<Daemon>, p: Value, out: Out) -> Result<Value> {
    let f: ipc::FirmwareFlash = params(p)?;
    tracing::warn!(
        "{}",
        trf!(
            "écriture d'un firmware ({} octets) sur {}",
            "writing a firmware ({} bytes) to {}",
            f.data.len(),
            f.address
        )
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let forward = {
        let out = out.clone();
        tokio::spawn(async move {
            while let Some(p) = rx.recv().await {
                if !out.event(&p).await {
                    break;
                }
            }
        })
    };
    let r = crate::firmware::flash(&d.bt, &f.address, &f.data, f.hub_type, |p| tx.send(p).is_ok()).await;
    drop(tx);
    let _ = forward.await;
    r?;
    tracing::info!(
        "{}",
        tr!(
            "firmware écrit, le hub redémarre",
            "firmware written, the hub is restarting"
        )
    );
    ok()
}
