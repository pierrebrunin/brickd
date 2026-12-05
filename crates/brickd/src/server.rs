//! Socket de contrôle (JSON par ligne) utilisée par `brickctl`.

use crate::bt;
use crate::daemon::Daemon;
use crate::hubs::Command;
use crate::sync::LockExt;
use anyhow::{Context, Result, anyhow, bail};
use bluer::Address;
use brick_core::catalog::HubKind;
use brick_core::config;
use brick_core::ipc::{self, GamepadInfo, Reply, Request, ScannedHub, method};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};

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
struct Out {
    id: u64,
    tx: mpsc::Sender<Reply>,
}

impl Out {
    async fn event<T: Serialize>(&self, v: &T) -> bool {
        let r = Reply {
            id: self.id,
            event: serde_json::to_value(v).ok(),
            ..Default::default()
        };
        self.tx.send(r).await.is_ok()
    }
    async fn closed(&self) {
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

fn params<T: DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|e| {
        anyhow!(
            "{}",
            trf!("paramètres invalides : {e}", "invalid parameters: {e}")
        )
    })
}

fn ok() -> Result<Value> {
    Ok(Value::Null)
}

fn json<T: Serialize>(v: T) -> Result<Value> {
    Ok(serde_json::to_value(v)?)
}

/// Remet le pilotage en route quand un client exclusif se termine.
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

async fn dispatch(d: Arc<Daemon>, req: Request, out: Out) -> Result<Value> {
    let p = req.params;
    match req.method.as_str() {
        method::STATUS => json(d.status()),
        method::RELOAD => {
            d.reload();
            json(d.status())
        }
        method::CREATION_USE => {
            let u: ipc::UseCreation = params(p)?;
            d.use_creation(u.name)?;
            json(d.status())
        }
        method::CREATION_SAVE => creation_save(&d, params(p)?),
        method::CREATION_DELETE => {
            let n: ipc::Named = params(p)?;
            if !config::valid_name(&n.name) {
                bail!("{}", tr!("nom invalide", "invalid name"));
            }
            let active = d.core.locked().creation.clone();
            if active.as_deref() == Some(n.name.as_str()) {
                d.use_creation(None)?;
            }
            std::fs::remove_file(config::paths::creation_file(&n.name)).with_context(|| {
                trf!(
                    "suppression de la création « {} »",
                    "deleting creation “{}”",
                    n.name
                )
            })?;
            ok()
        }
        method::PROFILE_USE => {
            let n: ipc::Named = params(p)?;
            d.set_profile(&n.name)?;
            ok()
        }
        method::SEQUENCE_RUN => {
            let n: ipc::Named = params(p)?;
            d.run_sequence(&n.name)?;
            ok()
        }
        method::SEQUENCE_STOP => {
            let mut core = d.core.locked();
            if let Some(e) = core.ctl.engine.as_mut() {
                e.stop_sequences(None);
            }
            ok()
        }
        method::STOP_ALL => {
            d.stop_all();
            ok()
        }
        method::HUB_SCAN => hub_scan(&d, params(p)?, out).await,
        method::HUB_IDENTIFY => hub_identify(&d, params(p)?).await,
        method::HUB_RENAME => {
            let r: ipc::HubRename = params(p)?;
            let h = probe(&d, &r.address, None).await?;
            let (tx, rx) = oneshot::channel();
            h.command(Command::Rename(r.name, tx)).await?;
            rx.await??;
            ok()
        }
        method::HUB_OFF => {
            let t: ipc::HubTarget = params(p)?;
            let h = probe(&d, &t.address, t.kind).await?;
            let (tx, rx) = oneshot::channel();
            h.command(Command::SwitchOff(tx)).await?;
            rx.await??;
            d.release_probe(bt::parse_addr(&t.address)?);
            ok()
        }
        method::HUB_RELEASE => {
            let t: ipc::HubTarget = params(p)?;
            d.release_probe(bt::parse_addr(&t.address)?);
            ok()
        }
        method::HUB_TEST => {
            let t: ipc::HubTest = params(p)?;
            let h = probe(&d, &t.address, None).await?;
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
        method::HUB_FIRMWARE_INFO => {
            let t: ipc::BootloaderTarget = params(p).unwrap_or_default();
            json(crate::firmware::info(&d.bt, t.address.as_deref()).await?)
        }
        method::HUB_FIRMWARE_FLASH => {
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
            let r =
                crate::firmware::flash(&d.bt, &f.address, &f.data, f.hub_type, |p| tx.send(p).is_ok()).await;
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
        method::CONTROLLER_LIST => json(controller_list(&d).await),
        method::CONTROLLER_SCAN => controller_scan(&d, out).await,
        method::CONTROLLER_PAIR => controller_pair(&d, params(p)?).await,
        method::CONTROLLER_CONNECT => controller_connect(&d, params(p)?).await,
        method::CONTROLLER_FORGET => {
            let m: ipc::Mac = params(p)?;
            d.bt.adapter.remove_device(bt::parse_addr(&m.mac)?).await?;
            ok()
        }
        method::CONTROLLER_RUMBLE => {
            let r: ipc::RumbleParams = params(p)?;
            let path = resolve_device(&d, &r.controller).ok_or_else(|| {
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
        method::INPUT_WATCH => {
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
        method::OUTPUT_WATCH => {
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
        method::DEBUG_ADVERTS => debug_adverts(&d, out).await,
        m => bail!("{}", trf!("méthode inconnue : {m}", "unknown method: {m}")),
    }
}

fn creation_save(d: &Arc<Daemon>, s: ipc::SaveCreation) -> Result<Value> {
    if !config::valid_name(&s.name) {
        bail!(
            "{}",
            trf!(
                "nom de création invalide : « {} » (lettres, chiffres, - et _)",
                "invalid creation name: “{}” (letters, digits, - and _)",
                s.name
            )
        );
    }
    let c = config::parse_creation(&s.toml)
        .map_err(|e| anyhow!("{}", trf!("TOML invalide : {e}", "invalid TOML: {e}")))?;
    if c.name != s.name {
        bail!(
            "{}",
            trf!(
                "le champ `name` ({}) ne correspond pas au fichier ({})",
                "the `name` field ({}) does not match the file ({})",
                c.name,
                s.name
            )
        );
    }
    let issues = c.validate();
    if let Some(e) = issues.iter().find(|i| i.error) {
        bail!("{}", e.message);
    }
    config::write_atomic(&config::paths::creation_file(&s.name), &s.toml)
        .context(tr!("écriture de la création", "writing the creation"))?;
    let active = d.core.locked().creation.clone();
    if s.reload && active.as_deref() == Some(s.name.as_str()) {
        d.reload();
    }
    json(issues)
}

/// Résout une manette : alias, adresse Bluetooth ou chemin.
fn resolve_device(d: &Daemon, who: &str) -> Option<String> {
    let core = d.core.locked();
    core.ctl
        .devices
        .iter()
        .find(|(p, (dev, a))| {
            *p == who || a == who || dev.mac.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(who))
        })
        .map(|(p, _)| p.clone())
}

async fn kind_of(d: &Daemon, addr: Address) -> Result<HubKind> {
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

async fn probe(d: &Arc<Daemon>, address: &str, kind: Option<HubKind>) -> Result<Arc<crate::hubs::HubHandle>> {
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

async fn hub_identify(d: &Arc<Daemon>, t: ipc::HubTarget) -> Result<Value> {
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

async fn hub_scan(d: &Arc<Daemon>, p: ipc::ScanParams, out: Out) -> Result<Value> {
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

async fn gamepad_from_bluez(d: &Daemon, addr: Address) -> Option<GamepadInfo> {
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

async fn controller_scan(d: &Arc<Daemon>, out: Out) -> Result<Value> {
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

/// Télécommande LEGO 88010 allumée (elle n'est pas appairée : brickd s'y
/// connecte directement).
async fn lego_remote(d: &Daemon, addr: Address) -> Option<GamepadInfo> {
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

/// Attend qu'une manette apparaisse dans /dev/input.
async fn wait_evdev(d: &Arc<Daemon>, mac: &str, timeout: Duration) -> Option<String> {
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

async fn controller_connect(d: &Arc<Daemon>, m: ipc::Mac) -> Result<Value> {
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

/// Attend que BlueZ connaisse (de nouveau) l'appareil, découverte en cours.
async fn wait_device(d: &Arc<Daemon>, addr: Address, timeout: Duration) -> Result<bluer::Device> {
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

async fn controller_pair(d: &Arc<Daemon>, m: ipc::Mac) -> Result<Value> {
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

async fn debug_adverts(d: &Arc<Daemon>, out: Out) -> Result<Value> {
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

/// Modèle LEGO d'après le « modalias » BlueZ (v0397pXXXX), y compris sous
/// un autre firmware que celui de LEGO.
async fn lego_hardware(dev: &bluer::Device) -> Option<HubKind> {
    let m = dev.modalias().await.ok().flatten()?;
    if m.vendor != brick_core::lwp3::MANUFACTURER_ID as u32 {
        return None;
    }
    HubKind::from_lwp3_system_type(m.product as u8)
}
