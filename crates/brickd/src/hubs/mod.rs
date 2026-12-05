//! Gestion des hubs : une tâche par hub, qui se connecte, se reconnecte et
//! applique les consignes.
//!
//! Chaque famille de hub fournit un [`Protocol`] : la traduction des
//! consignes en trames et le décodage des notifications. La boucle de
//! connexion, la reprise après déconnexion et le failsafe sont communs.

pub mod lwp3;
pub mod pybricks;
pub mod thirdparty;

use crate::bt::{self, Bt};
use crate::input::{GamepadDev, InputMsg};
use anyhow::{Context, Result, anyhow, bail};
use bluer::gatt::WriteOp;
use bluer::gatt::remote::{Characteristic, CharacteristicWriteRequest};
use bluer::{Address, DeviceEvent, DeviceProperty};
use brick_core::catalog::{ChannelKind, HubKind, PortInfo};
use brick_core::ipc::{HubStatus, LinkState, PortDevice};
use futures::StreamExt;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Consigne pour un port.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Output {
    pub kind: ChannelKind,
    /// -1..1 (moteur, servo) ou 0..1 (lumière).
    pub value: f32,
}

/// Paramètres d'un canal utiles au protocole.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChannelParams {
    pub max_angle: u16,
    pub center: i32,
}

/// Traduction consignes ↔ trames pour une famille de hubs (transport GATT).
pub trait Protocol: Send + Sync {
    /// Service et caractéristique d'écriture.
    fn service(&self) -> Uuid;
    fn write_char(&self) -> Uuid;
    /// Caractéristique de notification (souvent la même).
    fn notify_char(&self) -> Option<Uuid> {
        Some(self.write_char())
    }
    /// Écriture avec ou sans accusé de réception.
    ///
    /// Avec accusé par défaut : les hubs LEGO répondent même aux écritures
    /// sans accusé, et BlueZ coupe alors la liaison (réponse ATT inattendue).
    fn write_op(&self) -> WriteOp {
        WriteOp::Request
    }
    /// Trames à envoyer juste après la connexion.
    fn init(&mut self, led: Option<u8>) -> Vec<Vec<u8>>;
    /// Trames pour appliquer une consigne.
    fn output(&mut self, port: &PortInfo, out: Output, p: ChannelParams) -> Vec<Vec<u8>>;
    /// Trames pour tout arrêter.
    fn stop_all(&mut self, ports: &[PortInfo]) -> Vec<Vec<u8>>;
    /// Trames pour changer la couleur de la LED (index LWP3), si possible.
    fn led(&mut self, _color: u8) -> Vec<Vec<u8>> {
        vec![]
    }
    /// Trames pour renommer le hub, si possible.
    fn rename(&mut self, _name: &str) -> Option<Vec<Vec<u8>>> {
        None
    }
    /// Trames pour éteindre le hub, si possible.
    fn switch_off(&mut self) -> Option<Vec<Vec<u8>>> {
        None
    }
    /// Trames pour un pas de moteur pas à pas.
    fn step(&mut self, _port: &PortInfo, _degrees: i32) -> Vec<Vec<u8>> {
        vec![]
    }
    /// Certains hubs coupent les moteurs sans message régulier.
    fn keepalive(&self) -> Option<Duration> {
        None
    }
    /// Traite une notification ; met à jour l'état visible. Renvoie les
    /// trames à envoyer en réponse (calibration…).
    fn notification(&mut self, _data: &[u8], _status: &mut HubStatus) -> Vec<Vec<u8>> {
        vec![]
    }
    /// Événements d'entrée produits (télécommandes) : (commande, valeur).
    fn take_inputs(&mut self) -> Vec<(String, f32)> {
        vec![]
    }
}

/// Fabrique le protocole d'un modèle.
pub fn protocol_for(spec: &HubSpec) -> Option<Box<dyn Protocol>> {
    if spec.kind.is_lwp3() {
        return Some(Box::new(lwp3::Lwp3::new(spec)));
    }
    Some(match spec.kind {
        HubKind::Sbrick | HubKind::SbrickPlus => Box::new(thirdparty::Sbrick::new()),
        HubKind::Buwizz2 | HubKind::Buwizz3 => Box::new(thirdparty::Buwizz::new(spec.kind)),
        HubKind::CircuitCubes => Box::new(thirdparty::CircuitCubes),
        HubKind::LegoWedo2 => Box::new(thirdparty::Wedo2),
        HubKind::Pybricks => Box::new(pybricks::Pybricks::new()),
        _ => return None,
    })
}

/// Reconnaissance des hubs non LWP3 à partir de leurs annonces.
pub fn classify_other(uuids: &HashSet<Uuid>, mdata: &HashMap<u16, Vec<u8>>, name: &str) -> Option<HubKind> {
    thirdparty::classify(uuids, mdata, name)
}

/// Commandes ponctuelles envoyées à la tâche d'un hub.
pub enum Command {
    Identify,
    Rename(String, oneshot::Sender<Result<()>>),
    SwitchOff(oneshot::Sender<Result<()>>),
    Test {
        port: String,
        value: f32,
        duration: Duration,
    },
    Step {
        port: String,
        degrees: i32,
    },
    /// Tout arrêter et confirmer (arrêt du démon).
    StopAll(oneshot::Sender<()>),
}

/// Configuration d'un hub piloté.
#[derive(Debug, Clone)]
pub struct HubSpec {
    pub name: String,
    pub kind: HubKind,
    pub address: Address,
    pub led: Option<u8>,
    pub channels: BTreeMap<String, (ChannelKind, ChannelParams)>,
    /// Appareils d'entrée (télécommande) : où envoyer les événements.
    pub inputs: Option<mpsc::Sender<InputMsg>>,
}

/// Poignée sur la tâche d'un hub. La tâche s'arrête quand la poignée est détruite.
pub struct HubHandle {
    pub spec: HubSpec,
    pub status: Arc<Mutex<HubStatus>>,
    targets: watch::Sender<BTreeMap<String, f32>>,
    commands: mpsc::Sender<Command>,
    connected: watch::Receiver<bool>,
    task: JoinHandle<()>,
}

impl Drop for HubHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl HubHandle {
    pub fn spawn(bt: Bt, spec: HubSpec) -> Result<HubHandle> {
        let proto = protocol_for(&spec).ok_or_else(|| {
            anyhow!(
                "{}",
                trf!(
                    "le pilote « {} » n'est pas encore disponible",
                    "the “{}” driver is not available yet",
                    spec.kind
                )
            )
        })?;
        let status = Arc::new(Mutex::new(HubStatus {
            name: spec.name.clone(),
            kind: spec.kind,
            address: Some(bt::fmt_addr(spec.address)),
            state: LinkState::Searching,
            battery: None,
            rssi: None,
            devices: vec![],
            last_error: None,
            firmware: None,
        }));
        let (targets, targets_rx) = watch::channel(BTreeMap::new());
        let (commands, commands_rx) = mpsc::channel(16);
        let (connected_tx, connected) = watch::channel(false);
        let runner = Runner {
            bt,
            spec: spec.clone(),
            proto,
            status: status.clone(),
            targets: targets_rx,
            commands: commands_rx,
            connected: connected_tx,
            announced: false,
        };
        let task = tokio::spawn(runner.run());
        Ok(HubHandle {
            spec,
            status,
            targets,
            commands,
            connected,
            task,
        })
    }

    /// Nouvelles consignes (port → valeur).
    pub fn set_targets(&self, t: BTreeMap<String, f32>) {
        self.targets.send_if_modified(|cur| {
            if *cur != t {
                *cur = t;
                true
            } else {
                false
            }
        });
    }

    pub fn status(&self) -> HubStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn is_connected(&self) -> bool {
        *self.connected.borrow()
    }

    /// Attend la connexion (au plus `timeout`).
    pub async fn wait_connected(&self, timeout: Duration) -> bool {
        let mut rx = self.connected.clone();
        tokio::time::timeout(timeout, rx.wait_for(|c| *c))
            .await
            .is_ok_and(|r| r.is_ok())
    }

    pub async fn command(&self, c: Command) -> Result<()> {
        self.commands.send(c).await.map_err(|_| {
            anyhow!(
                "{}",
                tr!("la tâche du hub est arrêtée", "the hub task has stopped")
            )
        })
    }

    /// Arrête tous les moteurs et attend la confirmation (au plus 1 s).
    pub async fn stop_all(&self) {
        let (tx, rx) = oneshot::channel();
        if self.commands.send(Command::StopAll(tx)).await.is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(1), rx).await;
        }
    }
}

impl crate::control::HubLink for HubHandle {
    fn set_targets(&self, t: BTreeMap<String, f32>) {
        HubHandle::set_targets(self, t)
    }
    fn is_connected(&self) -> bool {
        HubHandle::is_connected(self)
    }
}

struct Runner {
    bt: Bt,
    spec: HubSpec,
    proto: Box<dyn Protocol>,
    status: Arc<Mutex<HubStatus>>,
    targets: watch::Receiver<BTreeMap<String, f32>>,
    commands: mpsc::Receiver<Command>,
    connected: watch::Sender<bool>,
    /// La télécommande a été annoncée au gestionnaire d'entrées.
    announced: bool,
}

struct Link {
    write: Characteristic,
    op: WriteOp,
}

impl Link {
    async fn send(&self, frames: Vec<Vec<u8>>) -> Result<()> {
        for f in frames {
            let req = CharacteristicWriteRequest {
                op_type: self.op,
                ..Default::default()
            };
            self.write.write_ext(&f, &req).await?;
        }
        Ok(())
    }
}

enum Exit {
    Disconnected,
}

impl Runner {
    fn input_path(&self) -> String {
        format!("lwp3:{}", bt::fmt_addr(self.spec.address))
    }

    fn set_state(&self, s: LinkState, err: Option<String>) {
        let mut st = self.status.lock().unwrap();
        st.state = s;
        if err.is_some() {
            st.last_error = err;
        }
        if s != LinkState::Connected {
            st.devices.clear();
            st.battery = None;
        }
    }

    async fn run(mut self) {
        let mut backoff = Duration::from_secs(1);
        loop {
            self.set_state(LinkState::Searching, None);
            if let Err(e) = self.wait_advertising().await {
                tracing::warn!(hub = %self.spec.name, "{}", trf!("recherche : {e:#}", "searching: {e:#}"));
                tokio::time::sleep(backoff).await;
                continue;
            }
            self.set_state(LinkState::Connecting, None);
            match self.session().await {
                Ok(Exit::Disconnected) => {
                    tracing::warn!(hub = %self.spec.name, "{}", tr!("hub déconnecté", "hub disconnected"));
                    backoff = Duration::from_secs(1);
                }
                Err(e) => {
                    tracing::warn!(hub = %self.spec.name, "{}", trf!("connexion : {e:#}", "connection: {e:#}"));
                    self.set_state(LinkState::Error, Some(format!("{e:#}")));
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
            let _ = self.connected.send(false);
            if let Some(tx) = &self.spec.inputs
                && std::mem::take(&mut self.announced)
            {
                let _ = tx
                    .send(InputMsg::Removed {
                        path: self.input_path(),
                    })
                    .await;
            }
            // Les commandes reçues pendant la déconnexion sont sans objet.
            while let Ok(c) = self.commands.try_recv() {
                reject(c);
            }
            tokio::time::sleep(backoff).await;
        }
    }

    /// Attend que le hub annonce sa présence (il est allumé et à portée).
    async fn wait_advertising(&mut self) -> Result<()> {
        let dev = self.bt.device(self.spec.address)?;
        if dev.is_connected().await.unwrap_or(false) {
            return Ok(());
        }
        let _guard = self.bt.discover();
        let mut seen = self.bt.seen();
        loop {
            tokio::select! {
                a = seen.recv() => {
                    if let Ok(a) = a
                        && a == self.spec.address {
                            let d = self.bt.device(a)?;
                            if let Ok(Some(rssi)) = d.rssi().await {
                                self.status.lock().unwrap().rssi = Some(rssi);
                                return Ok(());
                            }
                        }
                }
                c = self.commands.recv() => match c {
                    Some(c) => reject(c),
                    None => bail!("{}", tr!("arrêt", "stopping")),
                }
            }
        }
    }

    async fn session(&mut self) -> Result<Exit> {
        let dev = self.bt.device(self.spec.address)?;
        if !dev.is_connected().await.unwrap_or(false) {
            tokio::time::timeout(Duration::from_secs(15), dev.connect())
                .await
                .context(tr!("délai de connexion dépassé", "connection timed out"))?
                .context(tr!("connexion refusée", "connection refused"))?;
        }
        let events = dev.events().await?;
        let mut events = std::pin::pin!(events);

        // Attente de la découverte des services GATT.
        let mut tries = 0;
        let (write, notify) = loop {
            if dev.is_services_resolved().await.unwrap_or(false)
                && let Some(found) = self.find_chars(&dev).await?
            {
                break found;
            }
            tries += 1;
            if tries > 50 {
                let _ = dev.disconnect().await;
                bail!(
                    "{}",
                    trf!(
                        "service {} introuvable : est-ce bien un {} ?",
                        "service {} not found: is this really a {}?",
                        self.proto.service(),
                        self.spec.kind
                    )
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };

        let notifications = match &notify {
            Some(c) => Some(c.notify().await.context(tr!(
                "abonnement aux notifications",
                "subscribing to notifications"
            ))?),
            None => None,
        };
        let mut notifications = notifications.map(Box::pin);

        let link = Link {
            write,
            op: self.proto.write_op(),
        };
        link.send(self.proto.init(self.spec.led)).await?;
        tracing::info!(hub = %self.spec.name, "{}", trf!("connecté ({})", "connected ({})", self.spec.kind));
        self.set_state(LinkState::Connected, None);
        self.status.lock().unwrap().last_error = None;
        let _ = self.connected.send(true);
        if let Some(tx) = &self.spec.inputs {
            let dev = GamepadDev {
                path: self.input_path(),
                name: self.spec.kind.info().name().to_string(),
                mac: Some(bt::fmt_addr(self.spec.address)),
                vendor: brick_core::lwp3::MANUFACTURER_ID,
                product: self.spec.kind.info().lwp3_system_type.unwrap_or(0) as u16,
                usb: false,
            };
            let _ = tx.send(InputMsg::Added(dev)).await;
            self.announced = true;
        }

        let ports: Vec<PortInfo> = self.spec.kind.info().ports.to_vec();
        let mut sent: HashMap<String, f32> = HashMap::new();
        let mut overrides: HashMap<String, (f32, tokio::time::Instant)> = HashMap::new();
        self.targets.mark_changed();
        let mut keepalive =
            tokio::time::interval(self.proto.keepalive().unwrap_or(Duration::from_secs(3600)));
        let mut override_tick = tokio::time::interval(Duration::from_millis(100));

        loop {
            tokio::select! {
                r = self.targets.changed() => {
                    if r.is_err() { return Ok(Exit::Disconnected); }
                    self.apply(&link, &ports, &mut sent, &overrides).await?;
                }
                n = async { match notifications.as_mut() { Some(s) => s.next().await, None => futures::future::pending().await } } => {
                    match n {
                        Some(data) => {
                            let frames = {
                                let mut st = self.status.lock().unwrap();
                                self.proto.notification(&data, &mut st)
                            };
                            if !frames.is_empty() {
                                link.send(frames).await?;
                            }
                            let inputs = self.proto.take_inputs();
                            if let Some(tx) = &self.spec.inputs {
                                for (control, value) in inputs {
                                    let _ = tx.send(InputMsg::Event { path: self.input_path(), control, value }).await;
                                }
                            }
                        }
                        None => {
                            tracing::debug!(hub = %self.spec.name, "{}", tr!("fin du flux de notifications", "end of the notification stream"));
                            return Ok(Exit::Disconnected);
                        }
                    }
                }
                ev = events.next() => {
                    match ev {
                        Some(DeviceEvent::PropertyChanged(DeviceProperty::Connected(false))) => {
                            tracing::debug!(hub = %self.spec.name, "{}", tr!("BlueZ signale la déconnexion", "BlueZ reports the disconnection"));
                            return Ok(Exit::Disconnected);
                        }
                        None => {
                            tracing::debug!(hub = %self.spec.name, "{}", tr!("fin du flux d'événements BlueZ", "end of the BlueZ event stream"));
                            return Ok(Exit::Disconnected);
                        }
                        Some(DeviceEvent::PropertyChanged(DeviceProperty::Rssi(r))) => {
                            self.status.lock().unwrap().rssi = Some(r);
                        }
                        _ => {}
                    }
                }
                c = self.commands.recv() => {
                    let Some(c) = c else { return Ok(Exit::Disconnected) };
                    match c {
                        Command::Identify => {
                            for color in [9u8, 0, 9, 0, 9, 0] {
                                link.send(self.proto.led(color)).await?;
                                tokio::time::sleep(Duration::from_millis(250)).await;
                            }
                            link.send(self.proto.led(self.spec.led.unwrap_or(3))).await?;
                        }
                        Command::Rename(name, tx) => {
                            let r = match self.proto.rename(&name) {
                                Some(f) => link.send(f).await,
                                None => Err(anyhow!("{}", tr!("ce hub ne peut pas être renommé", "this hub cannot be renamed"))),
                            };
                            let _ = tx.send(r);
                        }
                        Command::SwitchOff(tx) => {
                            let r = match self.proto.switch_off() {
                                Some(f) => link.send(f).await,
                                None => Err(anyhow!("{}", tr!("ce hub ne peut pas être éteint à distance", "this hub cannot be switched off remotely"))),
                            };
                            let _ = tx.send(r);
                        }
                        Command::Test { port, value, duration } => {
                            overrides.insert(port.to_uppercase(), (value, tokio::time::Instant::now() + duration));
                            self.apply(&link, &ports, &mut sent, &overrides).await?;
                        }
                        Command::Step { port, degrees } => {
                            if let Some(p) = self.spec.kind.port(&port) {
                                link.send(self.proto.step(p, degrees)).await?;
                            }
                        }
                        Command::StopAll(tx) => {
                            overrides.clear();
                            link.send(self.proto.stop_all(&ports)).await.ok();
                            sent.clear();
                            let _ = tx.send(());
                        }
                    }
                }
                _ = override_tick.tick(), if !overrides.is_empty() => {
                    let now = tokio::time::Instant::now();
                    let before = overrides.len();
                    overrides.retain(|_, (_, until)| *until > now);
                    if overrides.len() != before {
                        self.apply(&link, &ports, &mut sent, &overrides).await?;
                    }
                }
                _ = keepalive.tick(), if self.proto.keepalive().is_some() => {
                    sent.clear();
                    self.apply(&link, &ports, &mut sent, &overrides).await?;
                }
            }
        }
    }

    async fn find_chars(
        &self,
        dev: &bluer::Device,
    ) -> Result<Option<(Characteristic, Option<Characteristic>)>> {
        let want_w = self.proto.write_char();
        let want_n = self.proto.notify_char();
        for s in dev.services().await? {
            if s.uuid().await? != self.proto.service() {
                continue;
            }
            let mut w = None;
            let mut n = None;
            for c in s.characteristics().await? {
                let u = c.uuid().await?;
                if u == want_w {
                    w = Some(c.clone());
                }
                if Some(u) == want_n {
                    n = Some(c);
                }
            }
            if let Some(w) = w {
                return Ok(Some((w, n)));
            }
        }
        Ok(None)
    }

    /// Envoie les consignes qui ont changé.
    async fn apply(
        &mut self,
        link: &Link,
        ports: &[PortInfo],
        sent: &mut HashMap<String, f32>,
        overrides: &HashMap<String, (f32, tokio::time::Instant)>,
    ) -> Result<()> {
        let targets = self.targets.borrow_and_update().clone();
        let mut frames = vec![];
        for p in ports {
            let (kind, params) = self
                .spec
                .channels
                .get(p.name)
                .copied()
                .unwrap_or((ChannelKind::Motor, ChannelParams::default()));
            if kind == ChannelKind::Stepper {
                continue;
            }
            let value = overrides
                .get(p.name)
                .map(|(v, _)| *v)
                .or_else(|| targets.get(p.name).copied());
            let Some(value) = value else { continue };
            if sent.get(p.name) == Some(&value) {
                continue;
            }
            sent.insert(p.name.to_string(), value);
            frames.extend(self.proto.output(p, Output { kind, value }, params));
        }
        if !frames.is_empty() {
            link.send(frames).await?;
        }
        Ok(())
    }
}

fn reject(c: Command) {
    let e = || anyhow!("{}", tr!("hub non connecté", "hub not connected"));
    match c {
        Command::Rename(_, tx) => {
            let _ = tx.send(Err(e()));
        }
        Command::SwitchOff(tx) => {
            let _ = tx.send(Err(e()));
        }
        Command::StopAll(tx) => {
            let _ = tx.send(());
        }
        _ => {}
    }
}

/// Appareils branchés, pour l'affichage.
pub fn port_devices(kind: HubKind, attached: &BTreeMap<u8, u16>) -> Vec<PortDevice> {
    kind.info()
        .ports
        .iter()
        .filter_map(|p| {
            let t = attached.get(&p.id)?;
            Some(PortDevice {
                port: p.name.to_string(),
                io_type: *t,
                label: brick_core::catalog::lwp3_io_name(*t)
                    .map(str::to_owned)
                    .unwrap_or_else(|| trf!("appareil inconnu {t:#06x}", "unknown device {t:#06x}")),
            })
        })
        .collect()
}
