//! Requêtes sur les manettes : liste, recherche, appairage, vibration.

use super::{Out, json, ok, params};
use crate::bt;
use crate::daemon::Daemon;
use crate::sync::LockExt;
use anyhow::{Context, Result, anyhow, bail};
use bluer::Address;
use brick_core::catalog::HubKind;
use brick_core::ipc::{self, GamepadInfo};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) fn resolve_device(d: &Daemon, who: &str) -> Option<String> {
    let core = d.core.locked();
    core.ctl
        .devices
        .iter()
        .find(|(p, (dev, a))| {
            *p == who || a == who || dev.mac.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(who))
        })
        .map(|(p, _)| p.clone())
}

pub(super) async fn gamepad_from_bluez(d: &Daemon, addr: Address) -> Option<GamepadInfo> {
    let dev = d.bt.device(addr).ok()?;
    if !bt::is_gamepad(&dev).await {
        return None;
    }
    let ma = dev.modalias().await.ok().flatten();
    Some(GamepadInfo {
        name: dev
            .name()
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| tr!("manette", "controller").into()),
        mac: Some(bt::fmt_addr(addr)),
        paired: dev.is_paired().await.unwrap_or(false),
        trusted: dev.is_trusted().await.unwrap_or(false),
        connected: dev.is_connected().await.unwrap_or(false),
        path: None,
        vendor: ma.as_ref().map(|m| m.vendor as u16),
        product: ma.as_ref().map(|m| m.product as u16),
        usb: false,
        alias: None,
    })
}

pub async fn controller_list(d: &Arc<Daemon>) -> Vec<GamepadInfo> {
    let mut list: Vec<GamepadInfo> = vec![];
    let aliases: HashMap<String, String> = {
        let core = d.core.locked();
        core.ctl
            .devices
            .iter()
            .map(|(p, (_, a))| (p.clone(), a.clone()))
            .collect()
    };
    let creation = d
        .core
        .lock()
        .unwrap()
        .ctl
        .engine
        .as_ref()
        .map(|e| e.creation().clone());
    // Manettes appairées dans BlueZ (même éteintes).
    for addr in d.bt.adapter.device_addresses().await.unwrap_or_default() {
        if let Some(mut g) = gamepad_from_bluez(d, addr).await
            && g.paired
        {
            if let Some(c) = &creation {
                g.alias = c
                    .controllers
                    .iter()
                    .find(|(_, cc)| cc.mac.as_deref().is_some_and(|m| Some(m.to_uppercase()) == g.mac))
                    .map(|(a, _)| a.clone());
            }
            list.push(g);
        }
    }
    // Télécommandes LEGO déclarées dans la création.
    if let Some(c) = &creation {
        for (alias, cc) in &c.controllers {
            if cc.kind != brick_core::config::ControllerType::LegoRemote {
                continue;
            }
            let Some(mac) = cc.mac.as_ref().map(|m| m.to_uppercase()) else {
                continue;
            };
            let path = format!("lwp3:{mac}");
            list.push(GamepadInfo {
                name: tr!(
                    "Télécommande LEGO Powered Up (88010)",
                    "LEGO Powered Up remote (88010)"
                )
                .into(),
                mac: Some(mac),
                paired: false,
                trusted: false,
                connected: aliases.contains_key(&path),
                path: aliases.contains_key(&path).then_some(path),
                vendor: Some(brick_core::lwp3::MANUFACTURER_ID),
                product: Some(0x42),
                usb: false,
                alias: Some(alias.clone()),
            });
        }
    }
    // Manettes présentes dans /dev/input.
    for dev in d.inputs.list() {
        let alias = aliases.get(&dev.path).filter(|a| !a.starts_with('_')).cloned();
        if let Some(g) = list.iter_mut().find(|g| g.mac.is_some() && g.mac == dev.mac) {
            if g.path.is_none() {
                g.path = Some(dev.path.clone());
            }
            g.connected = true;
            g.alias = g.alias.clone().or(alias);
            continue;
        }
        list.push(GamepadInfo {
            name: dev.name.clone(),
            mac: dev.mac.clone(),
            paired: false,
            trusted: false,
            connected: true,
            path: Some(dev.path.clone()),
            vendor: Some(dev.vendor),
            product: Some(dev.product),
            usb: dev.usb,
            alias,
        });
    }
    list
}

pub(super) async fn controller_scan(d: &Arc<Daemon>, out: Out) -> Result<Value> {
    let _guard = d.bt.discover();
    let mut seen = d.bt.seen();
    let mut sent: HashMap<Address, Instant> = HashMap::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => break,
            _ = out.closed() => break,
            a = seen.recv() => {
                let Ok(addr) = a else { continue };
                if sent.get(&addr).is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    continue;
                }
                let g = match gamepad_from_bluez(d, addr).await {
                    Some(g) => Some(g),
                    None => lego_remote(d, addr).await,
                };
                if let Some(g) = g {
                    sent.insert(addr, Instant::now());
                    if !out.event(&g).await { break }
                }
            }
        }
    }
    ok()
}

pub(super) async fn lego_remote(d: &Daemon, addr: Address) -> Option<GamepadInfo> {
    let dev = d.bt.device(addr).ok()?;
    let c = bt::classify_hub(&dev).await?;
    if c.kind != Some(HubKind::LegoRemote) {
        return None;
    }
    Some(GamepadInfo {
        name: tr!(
            "Télécommande LEGO Powered Up (88010)",
            "LEGO Powered Up remote (88010)"
        )
        .into(),
        mac: Some(bt::fmt_addr(addr)),
        paired: false,
        trusted: false,
        connected: dev.is_connected().await.unwrap_or(false),
        path: None,
        vendor: Some(brick_core::lwp3::MANUFACTURER_ID),
        product: Some(0x42),
        usb: false,
        alias: None,
    })
}

pub(super) async fn wait_evdev(d: &Arc<Daemon>, mac: &str, timeout: Duration) -> Option<String> {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if let Some(dev) = d
            .inputs
            .list()
            .into_iter()
            .find(|g| g.mac.as_deref() == Some(mac))
        {
            return Some(dev.path);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    None
}

pub(super) async fn controller_connect(d: &Arc<Daemon>, m: ipc::Mac) -> Result<Value> {
    let addr = bt::parse_addr(&m.mac)?;
    let mac = bt::fmt_addr(addr);
    let timeout = Duration::from_secs(m.timeout_s.unwrap_or(30).clamp(5, 120));
    let dev = d.bt.device(addr)?;
    if !dev.is_paired().await.unwrap_or(false) {
        bail!(
            "{}",
            trf!(
                "la manette {mac} n'est pas appairée à ce PC",
                "controller {mac} is not paired with this PC"
            )
        );
    }
    if wait_evdev(d, &mac, Duration::from_millis(10)).await.is_none() {
        // La manette se reconnecte seule à l'allumage (elle est de confiance).
        // On tente aussi une connexion active, utile pour certaines manettes.
        let _guard = d.bt.discover();
        let end = Instant::now() + timeout;
        loop {
            if wait_evdev(d, &mac, Duration::from_millis(1500)).await.is_some() {
                break;
            }
            if Instant::now() >= end {
                bail!(
                    "{}",
                    trf!(
                        "la manette {mac} ne se connecte pas. Elle a peut-être été appairée à un autre appareil depuis : il faut refaire l'appairage",
                        "controller {mac} does not connect. It may have been paired with another device since: pair it again"
                    )
                );
            }
            if !dev.is_connected().await.unwrap_or(false) {
                let _ = tokio::time::timeout(Duration::from_secs(5), dev.connect()).await;
            }
        }
    }
    let list = controller_list(d).await;
    json(list.into_iter().find(|g| g.mac.as_deref() == Some(mac.as_str())))
}

pub(super) async fn wait_device(d: &Arc<Daemon>, addr: Address, timeout: Duration) -> Result<bluer::Device> {
    let end = tokio::time::Instant::now() + timeout;
    loop {
        if d.bt.adapter.device_addresses().await?.contains(&addr) {
            let dev = d.bt.device(addr)?;
            if dev.rssi().await.ok().flatten().is_some() {
                return Ok(dev);
            }
        }
        if tokio::time::Instant::now() >= end {
            bail!(
                "{}",
                tr!(
                    "manette introuvable : la remettre en mode appairage",
                    "controller not found: put it back in pairing mode"
                )
            );
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

pub(super) async fn controller_pair(d: &Arc<Daemon>, m: ipc::Mac) -> Result<Value> {
    let addr = bt::parse_addr(&m.mac)?;
    let mac = bt::fmt_addr(addr);
    let mut dev = d.bt.device(addr)?;
    let mut guard = Some(d.bt.discover());
    if dev.is_paired().await.unwrap_or(false) && !dev.is_connected().await.unwrap_or(false) {
        // Appairage déjà connu du PC : il ne vaut que si la manette a gardé
        // ses clés. Une manette en mode appairage les a souvent perdues
        // (appairée ailleurs entre-temps) : on l'oublie et on recommence.
        let ok = matches!(
            tokio::time::timeout(Duration::from_secs(8), dev.connect()).await,
            Ok(Ok(()))
        );
        if !ok {
            tracing::info!(
                "{}",
                trf!(
                    "{mac} : ancien appairage refusé par la manette, on l'oublie",
                    "{mac}: old pairing refused by the controller, forgetting it"
                )
            );
            d.bt.adapter.remove_device(addr).await.context(tr!(
                "impossible d'oublier la manette",
                "cannot forget the controller"
            ))?;
        }
    }
    if !dev.is_paired().await.unwrap_or(false) {
        dev = wait_device(d, addr, Duration::from_secs(30)).await?;
        // Recherche arrêtée pendant l'appairage : sur les puces Wi-Fi/Bluetooth
        // combinées, elle perturbe la liaison et la manette abandonne.
        guard.take();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let _ = dev.set_trusted(true).await;
        tracing::info!("{}", trf!("appairage de {mac}", "pairing {mac}"));
        tokio::time::timeout(Duration::from_secs(30), dev.pair())
            .await
            .context(tr!("délai d'appairage dépassé", "pairing timed out"))?
            .context(tr!("appairage refusé", "pairing refused"))?;
    }
    guard.take();
    dev.set_trusted(true).await.context(tr!(
        "impossible de marquer la manette de confiance",
        "cannot mark the controller as trusted"
    ))?;
    if !dev.is_connected().await.unwrap_or(false) {
        tokio::time::timeout(Duration::from_secs(15), dev.connect())
            .await
            .context(tr!("délai de connexion dépassé", "connection timed out"))?
            .context(tr!("connexion refusée", "connection refused"))?;
    }
    if wait_evdev(d, &mac, Duration::from_secs(15)).await.is_none() {
        bail!(
            "{}",
            tr!(
                "la manette est connectée mais n'apparaît pas dans /dev/input (pilote du noyau ?)",
                "the controller is connected but does not appear in /dev/input (kernel driver?)"
            )
        );
    }
    let list = controller_list(d).await;
    json(list.into_iter().find(|g| g.mac.as_deref() == Some(mac.as_str())))
}

pub(super) async fn forget(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let m: ipc::Mac = params(p)?;
    d.bt.adapter.remove_device(bt::parse_addr(&m.mac)?).await?;
    ok()
}

pub(super) async fn rumble(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let r: ipc::RumbleParams = params(p)?;
    let path = resolve_device(d, &r.controller).ok_or_else(|| {
        anyhow!(
            "{}",
            trf!(
                "manette « {} » non connectée",
                "controller “{}” not connected",
                r.controller
            )
        )
    })?;
    if !d
        .inputs
        .rumble(&path, Duration::from_millis(r.duration_ms.min(3000)))
        .await
    {
        bail!("{}", tr!("vibration impossible", "rumble failed"));
    }
    ok()
}
