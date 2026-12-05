//! Gestion des hubs : une tâche par hub, qui se connecte, se reconnecte et
//! applique les consignes.
//!
//! Chaque famille de hub fournit un [`Protocol`] : la traduction des
//! consignes en trames et le décodage des notifications. La boucle de
//! connexion, la reprise après déconnexion et le failsafe sont communs.

pub mod lwp3;
pub mod pybricks;
pub mod thirdparty;
pub mod transport;

use crate::bt::{self, Bt};
use crate::input::{GamepadDev, InputMsg};
use anyhow::{Result, anyhow};
use bluer::Address;
use bluer::gatt::WriteOp;
use brick_core::catalog::{ChannelKind, HubKind, PortInfo};
use brick_core::ipc::{HubStatus, LinkState, PortDevice};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use transport::{ConnEvent, ConnTx, Connection, Endpoint, Transport};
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
    shutdown: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Drop for HubHandle {
    /// La tâche arrête les moteurs et se déconnecte avant de finir ; elle
    /// est interrompue si elle n'y parvient pas en quelques secondes.
    fn drop(&mut self) {
        self.shutdown.send_replace(true);
        let task = self.task.abort_handle();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(3)).await;
                task.abort();
            });
        } else {
            task.abort();
        }
    }
}

impl HubHandle {
    pub fn spawn(bt: Bt, spec: HubSpec) -> Result<HubHandle> {
        let transport = Box::new(transport::Bluez::new(bt, spec.address));
        Self::spawn_with(transport, spec)
    }

    /// Avec une liaison donnée (tests : hub simulé).
    pub fn spawn_with(transport: Box<dyn Transport>, spec: HubSpec) -> Result<HubHandle> {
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
        let (shutdown, shutdown_rx) = watch::channel(false);
        let runner = Runner {
            transport,
            spec: spec.clone(),
            proto,
            status: status.clone(),
            targets: targets_rx,
            commands: commands_rx,
            connected: connected_tx,
            shutdown: shutdown_rx,
            announced: false,
        };
        let task = tokio::spawn(runner.run());
        Ok(HubHandle {
            spec,
            status,
            targets,
            commands,
            connected,
            shutdown,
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
    transport: Box<dyn Transport>,
    spec: HubSpec,
    proto: Box<dyn Protocol>,
    status: Arc<Mutex<HubStatus>>,
    targets: watch::Receiver<BTreeMap<String, f32>>,
    commands: mpsc::Receiver<Command>,
    connected: watch::Sender<bool>,
    /// Passe à `true` quand la poignée est détruite : arrêter les moteurs,
    /// se déconnecter et finir.
    shutdown: watch::Receiver<bool>,
    /// La télécommande a été annoncée au gestionnaire d'entrées.
    announced: bool,
}

/// Envoie une suite de trames.
async fn send_all(tx: &dyn ConnTx, frames: Vec<Vec<u8>>) -> Result<()> {
    for f in frames {
        tx.send(&f).await?;
    }
    Ok(())
}

enum Exit {
    Disconnected,
    Shutdown,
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

    fn stopping(&self) -> bool {
        *self.shutdown.borrow()
    }

    /// Attend `d`, ou moins si l'arrêt est demandé. Renvoie `false` dans ce cas.
    async fn pause(&mut self, d: Duration) -> bool {
        tokio::select! {
            _ = tokio::time::sleep(d) => true,
            _ = async { let _ = self.shutdown.wait_for(|s| *s).await; } => false,
        }
    }

    async fn run(mut self) {
        let mut backoff = Duration::from_secs(1);
        while !self.stopping() {
            self.set_state(LinkState::Searching, None);
            match self.wait_present().await {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    tracing::warn!(hub = %self.spec.name, "{}", trf!("recherche : {e:#}", "searching: {e:#}"));
                    if !self.pause(backoff).await {
                        break;
                    }
                    continue;
                }
            }
            self.set_state(LinkState::Connecting, None);
            match self.session().await {
                Ok(Exit::Shutdown) => break,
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
            self.after_session().await;
            if !self.pause(backoff).await {
                break;
            }
        }
        self.after_session().await;
    }

    /// Ménage après une connexion : état, télécommande, commandes en attente.
    async fn after_session(&mut self) {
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
    }

    /// Attend que le hub soit visible. `false` : arrêt demandé.
    async fn wait_present(&mut self) -> Result<bool> {
        loop {
            tokio::select! {
                r = self.transport.wait_present() => {
                    if let Some(rssi) = r? {
                        self.status.lock().unwrap().rssi = Some(rssi);
                    }
                    return Ok(true);
                }
                c = self.commands.recv() => match c {
                    Some(c) => reject(c),
                    None => return Ok(false),
                },
                _ = async { let _ = self.shutdown.wait_for(|s| *s).await; } => return Ok(false),
            }
        }
    }

    async fn session(&mut self) -> Result<Exit> {
        let ep = Endpoint {
            service: self.proto.service(),
            write: self.proto.write_char(),
            notify: self.proto.notify_char(),
            op: self.proto.write_op(),
        };
        let conn = tokio::select! {
            c = self.transport.connect(ep) => c.map_err(|e| anyhow!("{e:#} ({})", self.spec.kind))?,
            _ = async { let _ = self.shutdown.wait_for(|s| *s).await; } => return Ok(Exit::Shutdown),
        };
        let Connection {
            tx: link,
            rx: mut events,
        } = conn;
        let ports: Vec<PortInfo> = self.spec.kind.info().ports.to_vec();
        send_all(&*link, self.proto.init(self.spec.led)).await?;
        // Moteurs à l'arrêt d'abord : rien ne repart d'une consigne
        // d'avant la coupure, même si le hub l'a gardée.
        send_all(&*link, self.proto.stop_all(&ports)).await?;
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

        let mut sent: HashMap<String, f32> = ports.iter().map(|p| (p.name.to_string(), 0.0)).collect();
        let mut overrides: HashMap<String, (f32, tokio::time::Instant)> = HashMap::new();
        self.targets.mark_changed();
        let mut keepalive =
            tokio::time::interval(self.proto.keepalive().unwrap_or(Duration::from_secs(3600)));
        let mut override_tick = tokio::time::interval(Duration::from_millis(100));
        let mut shutdown = self.shutdown.clone();

        loop {
            tokio::select! {
                _ = async { let _ = shutdown.wait_for(|s| *s).await; } => {
                    return Ok(self.close(&*link, &ports).await);
                }
                r = self.targets.changed() => {
                    // Poignée détruite : même arrêt propre.
                    if r.is_err() { return Ok(self.close(&*link, &ports).await); }
                    self.apply(&*link, &ports, &mut sent, &overrides).await?;
                }
                ev = events.next_event() => match ev {
                    ConnEvent::Notification(data) => {
                        let frames = {
                            let mut st = self.status.lock().unwrap();
                            self.proto.notification(&data, &mut st)
                        };
                        if !frames.is_empty() {
                            send_all(&*link, frames).await?;
                        }
                        let inputs = self.proto.take_inputs();
                        if let Some(tx) = &self.spec.inputs {
                            for (control, value) in inputs {
                                let _ = tx.send(InputMsg::Event { path: self.input_path(), control, value }).await;
                            }
                        }
                    }
                    ConnEvent::Rssi(r) => self.status.lock().unwrap().rssi = Some(r),
                    ConnEvent::Closed => return Ok(Exit::Disconnected),
                },
                c = self.commands.recv() => {
                    let Some(c) = c else { return Ok(self.close(&*link, &ports).await) };
                    match c {
                        Command::Identify => {
                            for color in [9u8, 0, 9, 0, 9, 0] {
                                send_all(&*link, self.proto.led(color)).await?;
                                tokio::time::sleep(Duration::from_millis(250)).await;
                            }
                            send_all(&*link, self.proto.led(self.spec.led.unwrap_or(3))).await?;
                        }
                        Command::Rename(name, tx) => {
                            let r = match self.proto.rename(&name) {
                                Some(f) => send_all(&*link, f).await,
                                None => Err(anyhow!("{}", tr!("ce hub ne peut pas être renommé", "this hub cannot be renamed"))),
                            };
                            let _ = tx.send(r);
                        }
                        Command::SwitchOff(tx) => {
                            let r = match self.proto.switch_off() {
                                Some(f) => send_all(&*link, f).await,
                                None => Err(anyhow!("{}", tr!("ce hub ne peut pas être éteint à distance", "this hub cannot be switched off remotely"))),
                            };
                            let _ = tx.send(r);
                        }
                        Command::Test { port, value, duration } => {
                            overrides.insert(port.to_uppercase(), (value, tokio::time::Instant::now() + duration));
                            self.apply(&*link, &ports, &mut sent, &overrides).await?;
                        }
                        Command::Step { port, degrees } => {
                            if let Some(p) = self.spec.kind.port(&port) {
                                send_all(&*link, self.proto.step(p, degrees)).await?;
                            }
                        }
                        Command::StopAll(tx) => {
                            overrides.clear();
                            send_all(&*link, self.proto.stop_all(&ports)).await.ok();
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
                        self.apply(&*link, &ports, &mut sent, &overrides).await?;
                    }
                }
                _ = keepalive.tick(), if self.proto.keepalive().is_some() => {
                    sent.clear();
                    self.apply(&*link, &ports, &mut sent, &overrides).await?;
                }
            }
        }
    }

    /// Fin de la tâche (poignée détruite : création déchargée, arrêt du
    /// démon) : les moteurs s'arrêtent avant la déconnexion.
    async fn close(&mut self, link: &dyn ConnTx, ports: &[PortInfo]) -> Exit {
        let _ =
            tokio::time::timeout(Duration::from_secs(1), send_all(link, self.proto.stop_all(ports))).await;
        link.disconnect().await;
        Exit::Shutdown
    }

    /// Envoie les consignes qui ont changé.
    async fn apply(
        &mut self,
        link: &dyn ConnTx,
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
            // Port sans consigne : à l'arrêt.
            let value = overrides
                .get(p.name)
                .map(|(v, _)| *v)
                .or_else(|| targets.get(p.name).copied())
                .unwrap_or(0.0);
            if sent.get(p.name) == Some(&value) {
                continue;
            }
            sent.insert(p.name.to_string(), value);
            frames.extend(self.proto.output(p, Output { kind, value }, params));
        }
        send_all(link, frames).await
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

#[cfg(test)]
mod tests {
    //! Boucle de connexion avec un hub simulé : sûreté à la coupure, à la
    //! reconnexion et à l'arrêt.

    use super::transport::sim::Sim;
    use super::*;
    use brick_core::lwp3;

    fn spec() -> HubSpec {
        HubSpec {
            name: "loco".into(),
            kind: HubKind::LegoCity,
            address: Address::any(),
            led: None,
            channels: BTreeMap::from([
                ("A".into(), (ChannelKind::Motor, ChannelParams::default())),
                ("B".into(), (ChannelKind::Light, ChannelParams::default())),
            ]),
            inputs: None,
        }
    }

    /// Trame « puissance » du port LWP3 `port` (City Hub : A = 0, B = 1).
    fn power(port: u8, v: f32) -> Vec<u8> {
        lwp3::start_power(port, lwp3::power_from_unit(v))
    }

    async fn until(what: &str, cond: impl Fn() -> bool) {
        for _ in 0..400 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("jamais vu : {what}");
    }

    fn targets(a: f32) -> BTreeMap<String, f32> {
        BTreeMap::from([("A".to_string(), a)])
    }

    #[tokio::test(start_paused = true)]
    async fn connexion_moteurs_a_l_arret_puis_consigne() {
        let sim = Sim::default();
        let h = HubHandle::spawn_with(Box::new(sim.clone()), spec()).unwrap();
        until("connexion", || h.is_connected()).await;
        // Juste après la connexion : arrêt explicite de chaque port.
        let f = sim.frames();
        assert!(f.contains(&power(0, 0.0)) && f.contains(&power(1, 0.0)), "{f:?}");
        h.set_targets(targets(0.5));
        until("consigne", || sim.frames().contains(&power(0, 0.5))).await;
    }

    #[tokio::test(start_paused = true)]
    async fn coupure_puis_reconnexion_le_train_reste_arrete() {
        let sim = Sim::default();
        let h = HubHandle::spawn_with(Box::new(sim.clone()), spec()).unwrap();
        until("connexion", || h.is_connected()).await;
        h.set_targets(targets(0.5));
        until("consigne", || sim.frames().contains(&power(0, 0.5))).await;

        sim.drop_link();
        until("déconnexion vue", || !h.is_connected()).await;
        // Le pilotage remet le canal à zéro quand il voit le hub perdu.
        h.set_targets(targets(0.0));
        sim.clear();
        until("reconnexion", || sim.connects() == 2 && h.is_connected()).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let f = sim.frames();
        assert!(f.contains(&power(0, 0.0)), "{f:?}");
        assert!(!f.contains(&power(0, 0.5)), "le train est reparti : {f:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn poignee_detruite_arrete_les_moteurs_puis_deconnecte() {
        // Création déchargée ou remplacée pendant que le train roule.
        let sim = Sim::default();
        let h = HubHandle::spawn_with(Box::new(sim.clone()), spec()).unwrap();
        until("connexion", || h.is_connected()).await;
        h.set_targets(targets(0.6));
        until("consigne", || sim.frames().contains(&power(0, 0.6))).await;
        sim.clear();
        drop(h);
        until("déconnexion", || sim.disconnects() == 1).await;
        let f = sim.frames();
        assert_eq!(f.last(), Some(&power(1, 0.0)), "{f:?}");
        assert!(f.contains(&power(0, 0.0)), "moteur non arrêté : {f:?}");
        // Plus aucune reconnexion ensuite.
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(sim.connects(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn arret_du_demon() {
        let sim = Sim::default();
        let h = HubHandle::spawn_with(Box::new(sim.clone()), spec()).unwrap();
        until("connexion", || h.is_connected()).await;
        h.set_targets(targets(1.0));
        until("consigne", || sim.frames().contains(&power(0, 1.0))).await;
        sim.clear();
        h.stop_all().await;
        assert!(sim.frames().contains(&power(0, 0.0)));
    }

    #[tokio::test(start_paused = true)]
    async fn port_sans_consigne_mis_a_l_arret() {
        let sim = Sim::default();
        let h = HubHandle::spawn_with(Box::new(sim.clone()), spec()).unwrap();
        until("connexion", || h.is_connected()).await;
        h.set_targets(targets(0.5));
        until("consigne", || sim.frames().contains(&power(0, 0.5))).await;
        sim.clear();
        h.set_targets(BTreeMap::new());
        until("arrêt", || sim.frames().contains(&power(0, 0.0))).await;
    }

    #[tokio::test(start_paused = true)]
    async fn hub_absent_puis_allume() {
        let sim = Sim::default();
        sim.set_present(false);
        let h = HubHandle::spawn_with(Box::new(sim.clone()), spec()).unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(sim.connects(), 0);
        assert_eq!(h.status().state, LinkState::Searching);
        sim.set_present(true);
        until("connexion", || h.is_connected()).await;
    }

    #[tokio::test(start_paused = true)]
    async fn commandes_refusees_hors_connexion() {
        let sim = Sim::default();
        sim.set_present(false);
        let h = HubHandle::spawn_with(Box::new(sim.clone()), spec()).unwrap();
        let (tx, rx) = oneshot::channel();
        h.command(Command::Rename("x".into(), tx)).await.unwrap();
        let r = tokio::time::timeout(Duration::from_secs(1), rx)
            .await
            .unwrap()
            .unwrap();
        assert!(r.is_err());
        // L'arrêt du démon n'attend pas un hub absent.
        tokio::time::timeout(Duration::from_secs(2), h.stop_all())
            .await
            .unwrap();
    }
}
