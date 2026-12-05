//! État central du démon : création active, moteur de mapping, hubs, manettes.

use crate::bt::{self, Bt};
use crate::hubs::{ChannelParams, Command, HubHandle, HubSpec};
use crate::input::{GamepadDev, InputMsg, Inputs};
use anyhow::{Result, anyhow};
use bluer::Address;
use brick_core::catalog::{HubKind, led_color_index};
use brick_core::config::{self, ControllerType, Creation, Issue, Settings};
use brick_core::engine::{Effect, Engine};
use brick_core::ipc::{self, ControllerStatus, OutputsSnapshot, Status};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};

pub struct Daemon {
    pub bt: Bt,
    pub inputs: Inputs,
    pub settings: Mutex<Settings>,
    pub core: Mutex<Core>,
    pub input_events: broadcast::Sender<ipc::InputEvent>,
    pub outputs: watch::Sender<OutputsSnapshot>,
    /// Pour les télécommandes BLE, qui produisent des événements d'entrée.
    pub input_tx: mpsc::Sender<InputMsg>,
}

#[derive(Default)]
pub struct Core {
    pub creation: Option<String>,
    pub creation_error: Option<String>,
    pub issues: Vec<Issue>,
    pub engine: Option<Engine>,
    pub hubs: BTreeMap<String, Arc<HubHandle>>,
    /// Télécommandes LEGO (alias → connexion).
    pub remotes: BTreeMap<String, Arc<HubHandle>>,
    /// Connexions ouvertes par les assistants (hubs hors création).
    pub probes: HashMap<Address, (Arc<HubHandle>, Instant)>,
    /// Nombre de clients en mode exclusif (pilotage suspendu).
    pub pause: usize,
    /// Périphérique evdev → (description, alias).
    pub devices: BTreeMap<String, (GamepadDev, String)>,
    extra: usize,
    hub_was_connected: HashMap<String, bool>,
}

impl Core {
    fn alias_for(&mut self, dev: &GamepadDev) -> String {
        if let Some(c) = self.engine.as_ref().map(|e| e.creation())
            && let Some(a) = config_alias(c, dev)
        {
            return a;
        }
        // Même manette physique déjà vue sous un autre nœud evdev.
        if let Some(mac) = &dev.mac
            && let Some((_, a)) = self.devices.values().find(|(d, _)| d.mac.as_ref() == Some(mac))
        {
            return a.clone();
        }
        self.extra += 1;
        format!("_{}", self.extra)
    }

    pub fn paused(&self) -> bool {
        self.pause > 0
    }
}

/// Alias d'une manette selon la création (`mac` prioritaire, sinon `name`).
pub fn config_alias(c: &Creation, dev: &GamepadDev) -> Option<String> {
    for (alias, cc) in &c.controllers {
        if let (Some(m), Some(dm)) = (&cc.mac, &dev.mac)
            && m.eq_ignore_ascii_case(dm)
        {
            return Some(alias.clone());
        }
    }
    c.controllers
        .iter()
        .filter(|(_, cc)| cc.kind == ControllerType::Gamepad && cc.mac.is_none())
        .find(|(_, cc)| cc.name.as_deref() == Some(dev.name.as_str()))
        .map(|(a, _)| a.clone())
}

pub fn hub_spec(name: &str, h: &config::HubConfig) -> Result<HubSpec> {
    let address = bt::parse_addr(h.address.as_deref().ok_or_else(|| {
        anyhow!(
            "{}",
            trf!(
                "hub « {name} » : adresse manquante",
                "hub “{name}”: address missing"
            )
        )
    })?)?;
    let channels = h
        .channels
        .iter()
        .map(|(p, c)| {
            (
                p.to_uppercase(),
                (
                    c.kind,
                    ChannelParams {
                        max_angle: c.max_angle.unwrap_or(90),
                        center: c.center.unwrap_or(0),
                    },
                ),
            )
        })
        .collect();
    Ok(HubSpec {
        name: name.to_string(),
        kind: h.kind,
        address,
        led: h.led.as_deref().and_then(led_color_index),
        channels,
        inputs: None,
    })
}

fn same_spec(a: &HubSpec, b: &HubSpec) -> bool {
    a.name == b.name
        && a.kind == b.kind
        && a.address == b.address
        && a.led == b.led
        && a.channels.len() == b.channels.len()
        && a.channels
            .iter()
            .zip(&b.channels)
            .all(|((pa, (ka, ca)), (pb, (kb, cb)))| {
                pa == pb && ka == kb && ca.max_angle == cb.max_angle && ca.center == cb.center
            })
}

impl Daemon {
    pub fn new(bt: Bt, inputs: Inputs, settings: Settings, input_tx: mpsc::Sender<InputMsg>) -> Daemon {
        let (input_events, _) = broadcast::channel(512);
        let (outputs, _) = watch::channel(OutputsSnapshot {
            profile: None,
            paused: false,
            values: vec![],
            inputs: vec![],
        });
        Daemon {
            bt,
            inputs,
            settings: Mutex::new(settings),
            core: Mutex::new(Core::default()),
            input_events,
            outputs,
            input_tx,
        }
    }

    /// Charge (ou recharge) une création. `None` : plus de création active.
    pub fn load(&self, name: Option<String>) {
        if let Ok(s) = config::load_settings() {
            *self.settings.lock().unwrap() = s;
        }
        let settings = self.settings.lock().unwrap().clone();
        let state = config::load_state();
        let mut core = self.core.lock().unwrap();
        core.creation = name.clone();
        core.creation_error = None;
        core.issues.clear();

        let Some(name) = name else {
            core.engine = None;
            core.hubs.clear();
            core.remotes.clear();
            tracing::info!("{}", tr!("aucune création active", "no active creation"));
            return;
        };
        let creation = match config::load_creation(&name) {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("{e}");
                core.creation_error = Some(e.to_string());
                core.engine = None;
                core.hubs.clear();
                core.remotes.clear();
                return;
            }
        };
        let issues = creation.validate();
        let errors: Vec<&str> = issues
            .iter()
            .filter(|i| i.error)
            .map(|i| i.message.as_str())
            .collect();
        if !errors.is_empty() {
            for e in &errors {
                tracing::error!("{}", trf!("création « {name} » : {e}", "creation “{name}”: {e}"));
            }
            core.creation_error = Some(errors.join(" ; "));
            core.issues = issues;
            core.engine = None;
            core.hubs.clear();
            core.remotes.clear();
            return;
        }
        core.issues = issues;

        // Hubs : on garde les connexions dont la configuration n'a pas changé.
        let mut hubs = BTreeMap::new();
        for (hname, h) in &creation.hubs {
            let spec = match hub_spec(hname, h) {
                Ok(s) => s,
                Err(e) => {
                    core.issues.push(Issue {
                        error: true,
                        message: format!("{e:#}"),
                    });
                    continue;
                }
            };
            if let Some(old) = core.hubs.get(hname)
                && same_spec(&old.spec, &spec)
            {
                hubs.insert(hname.clone(), old.clone());
                continue;
            }
            // Un assistant a peut-être déjà une connexion vers ce hub.
            core.probes.remove(&spec.address);
            match HubHandle::spawn(self.bt.clone(), spec) {
                Ok(hh) => {
                    hubs.insert(hname.clone(), Arc::new(hh));
                }
                Err(e) => core.issues.push(Issue {
                    error: true,
                    message: trf!("hub « {hname} » : {e:#}", "hub “{hname}”: {e:#}"),
                }),
            }
        }
        core.hubs = hubs;

        // Télécommandes LEGO 88010.
        let mut remotes = BTreeMap::new();
        for (alias, cc) in &creation.controllers {
            if cc.kind != ControllerType::LegoRemote {
                continue;
            }
            let Some(addr) = cc.mac.as_deref().and_then(|m| bt::parse_addr(m).ok()) else {
                continue;
            };
            if let Some(old) = core.remotes.get(alias)
                && old.spec.address == addr
            {
                remotes.insert(alias.clone(), old.clone());
                continue;
            }
            core.probes.remove(&addr);
            let spec = HubSpec {
                name: alias.clone(),
                kind: HubKind::LegoRemote,
                address: addr,
                led: None,
                channels: Default::default(),
                inputs: Some(self.input_tx.clone()),
            };
            match HubHandle::spawn(self.bt.clone(), spec) {
                Ok(h) => {
                    remotes.insert(alias.clone(), Arc::new(h));
                }
                Err(e) => core.issues.push(Issue {
                    error: true,
                    message: trf!("télécommande « {alias} » : {e:#}", "remote “{alias}”: {e:#}"),
                }),
            }
        }
        core.remotes = remotes;

        let profile = state.active_profiles.get(&name).map(String::as_str);
        let engine = Engine::new(creation, settings.emergency_stop.as_ref(), profile);
        tracing::info!(
            "{}",
            trf!(
                "création « {name} » chargée, profil « {} »",
                "creation “{name}” loaded, profile “{}”",
                engine.active_profile().unwrap_or("-")
            )
        );
        core.engine = Some(engine);

        // Réattribution des alias des manettes déjà connectées.
        let devs: Vec<GamepadDev> = core.devices.values().map(|(d, _)| d.clone()).collect();
        core.devices.clear();
        core.extra = 0;
        for d in devs {
            let a = core.alias_for(&d);
            core.devices.insert(d.path.clone(), (d, a));
        }
    }

    /// Change de création active et l'enregistre.
    pub fn use_creation(&self, name: Option<String>) -> Result<()> {
        if let Some(n) = &name
            && !config::paths::creation_file(n).exists()
        {
            return Err(anyhow!(
                "{}",
                trf!("création « {n} » introuvable", "creation “{n}” not found")
            ));
        }
        let mut st = config::load_state();
        st.active_creation = name.clone();
        config::save_state(&st)?;
        self.load(name);
        Ok(())
    }

    pub fn reload(&self) {
        let name = self.core.lock().unwrap().creation.clone();
        self.load(name);
    }

    pub fn status(&self) -> Status {
        let core = self.core.lock().unwrap();
        let mut controllers = vec![];
        let mut other = vec![];
        if let Some(e) = &core.engine {
            for (alias, cc) in &e.creation().controllers {
                let dev = core.devices.values().find(|(_, a)| a == alias).map(|(d, _)| d);
                controllers.push(ControllerStatus {
                    alias: alias.clone(),
                    kind: cc.kind,
                    connected: dev.is_some(),
                    device: dev.map(|d| d.path.clone()),
                    name: dev.map(|d| d.name.clone()).or_else(|| cc.name.clone()),
                });
            }
        }
        for (d, a) in core.devices.values() {
            if a.starts_with('_') {
                other.push(format!("{} ({})", d.name, d.mac.as_deref().unwrap_or(&d.path)));
            }
        }
        Status {
            version: brick_core::VERSION.to_string(),
            creation: core.creation.clone(),
            creation_error: core.creation_error.clone(),
            profile: core
                .engine
                .as_ref()
                .and_then(|e| e.active_profile().map(str::to_owned)),
            profiles: core
                .engine
                .as_ref()
                .map(|e| e.creation().profiles.keys().cloned().collect())
                .unwrap_or_default(),
            paused: core.paused(),
            hubs: core.hubs.values().map(|h| h.status()).collect(),
            controllers,
            other_gamepads: other,
            issues: core.issues.clone(),
            sequences: core
                .engine
                .as_ref()
                .map(|e| e.running_sequences())
                .unwrap_or_default(),
        }
    }

    pub fn set_profile(self: &Arc<Self>, name: &str) -> Result<()> {
        let fx = {
            let mut core = self.core.lock().unwrap();
            let e = core
                .engine
                .as_mut()
                .ok_or_else(|| anyhow!("{}", tr!("aucune création active", "no active creation")))?;
            if !e.creation().profiles.contains_key(name) {
                return Err(anyhow!(
                    "{}",
                    trf!("profil « {name} » inconnu", "unknown profile “{name}”")
                ));
            }
            e.set_profile(name)
        };
        self.effects(fx.into_iter().collect());
        Ok(())
    }

    pub fn run_sequence(self: &Arc<Self>, name: &str) -> Result<()> {
        let fx = {
            let mut core = self.core.lock().unwrap();
            let e = core
                .engine
                .as_mut()
                .ok_or_else(|| anyhow!("{}", tr!("aucune création active", "no active creation")))?;
            e.start_sequence(name, Instant::now()).ok_or_else(|| {
                anyhow!(
                    "{}",
                    trf!(
                        "séquence « {name} » introuvable ou vide",
                        "sequence “{name}” not found or empty"
                    )
                )
            })?
        };
        self.effects(vec![fx]);
        Ok(())
    }

    pub fn stop_all(&self) {
        let mut core = self.core.lock().unwrap();
        if let Some(e) = core.engine.as_mut() {
            e.stop_all();
        }
    }

    /// Connexion de travail vers un hub (assistants). Réutilise celle de la
    /// création active si le hub en fait partie.
    pub fn probe(&self, address: Address, kind: HubKind) -> Result<Arc<HubHandle>> {
        let mut core = self.core.lock().unwrap();
        if let Some(h) = core.hubs.values().find(|h| h.spec.address == address) {
            return Ok(h.clone());
        }
        if let Some(h) = core.remotes.values().find(|h| h.spec.address == address) {
            return Ok(h.clone());
        }
        if let Some((h, used)) = core.probes.get_mut(&address) {
            *used = Instant::now();
            return Ok(h.clone());
        }
        let spec = HubSpec {
            name: format!("assistant-{}", bt::fmt_addr(address)),
            kind,
            address,
            led: None,
            channels: Default::default(),
            inputs: None,
        };
        let h = Arc::new(HubHandle::spawn(self.bt.clone(), spec)?);
        core.probes.insert(address, (h.clone(), Instant::now()));
        Ok(h)
    }

    pub fn release_probe(&self, address: Address) {
        self.core.lock().unwrap().probes.remove(&address);
    }

    fn effects(self: &Arc<Self>, fx: Vec<Effect>) {
        for f in fx {
            match f {
                Effect::ProfileChanged(p) => {
                    tracing::info!("{}", trf!("profil « {p} »", "profile “{p}”"));
                    let creation = self.core.lock().unwrap().creation.clone();
                    if let Some(c) = creation {
                        let mut st = config::load_state();
                        st.active_profiles.insert(c, p);
                        if let Err(e) = config::save_state(&st) {
                            tracing::warn!("{}", trf!("état non enregistré : {e}", "state not saved: {e}"));
                        }
                    }
                    self.rumble_all(Duration::from_millis(150));
                }
                Effect::StopAll => {
                    tracing::warn!("{}", tr!("arrêt général", "emergency stop"));
                    self.rumble_all(Duration::from_millis(400));
                }
                Effect::SequenceStarted(s) => {
                    tracing::info!("{}", trf!("séquence « {s} » lancée", "sequence “{s}” started"))
                }
                Effect::SequenceFinished(s) => {
                    tracing::info!("{}", trf!("séquence « {s} » terminée", "sequence “{s}” finished"))
                }
                Effect::StepperMove { channel, degrees } => {
                    let hub = self.core.lock().unwrap().hubs.get(&channel.hub).cloned();
                    if let Some(h) = hub {
                        tokio::spawn(async move {
                            let _ = h
                                .command(Command::Step {
                                    port: channel.port,
                                    degrees,
                                })
                                .await;
                        });
                    }
                }
            }
        }
    }

    /// Vibration des manettes de la création (si activée).
    pub fn rumble_all(self: &Arc<Self>, d: Duration) {
        if !self.settings.lock().unwrap().rumble {
            return;
        }
        let paths: Vec<String> = self
            .core
            .lock()
            .unwrap()
            .devices
            .iter()
            .filter(|(_, (_, a))| !a.starts_with('_'))
            .map(|(p, _)| p.clone())
            .collect();
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            for p in paths {
                inputs.rumble(&p, d).await;
            }
        });
    }

    fn on_input(self: &Arc<Self>, msg: InputMsg) {
        let now = Instant::now();
        match msg {
            InputMsg::Added(dev) => {
                let mut core = self.core.lock().unwrap();
                let alias = core.alias_for(&dev);
                tracing::info!(
                    "{}",
                    trf!(
                        "manette « {alias} » : {} ({})",
                        "controller “{alias}”: {} ({})",
                        dev.name,
                        dev.path
                    )
                );
                core.devices.insert(dev.path.clone(), (dev, alias));
            }
            InputMsg::Event { path, control, value } => {
                let fx = {
                    let mut core = self.core.lock().unwrap();
                    let Some((dev, alias)) = core.devices.get(&path) else {
                        return;
                    };
                    let (alias, device) = (alias.clone(), dev.mac.clone().unwrap_or(path));
                    let _ = self.input_events.send(ipc::InputEvent {
                        controller: alias.clone(),
                        device,
                        control: control.clone(),
                        value,
                    });
                    if core.paused() {
                        return;
                    }
                    match core.engine.as_mut() {
                        Some(e) => e.input(&alias, &control, value, now),
                        None => return,
                    }
                };
                self.effects(fx);
            }
            InputMsg::Removed { path } => {
                let mut core = self.core.lock().unwrap();
                if let Some((dev, alias)) = core.devices.remove(&path) {
                    let still = core.devices.values().any(|(_, a)| *a == alias);
                    if !still {
                        tracing::warn!(
                            "{}",
                            trf!(
                                "manette « {alias} » perdue ({}) : arrêt de ses canaux",
                                "controller “{alias}” lost ({}): stopping its channels",
                                dev.name
                            )
                        );
                        if let Some(e) = core.engine.as_mut() {
                            e.controller_lost(&alias);
                        }
                    }
                }
            }
        }
    }

    fn tick(self: &Arc<Self>) {
        let now = Instant::now();
        let (fx, lost_hub) = {
            let mut core = self.core.lock().unwrap();
            let paused = core.paused();
            let mut fx = vec![];
            let mut values = BTreeMap::new();
            if let Some(e) = core.engine.as_mut() {
                fx = e.tick(now);
                values = e.outputs(now);
                if paused {
                    values.values_mut().for_each(|v| *v = 0.0);
                }
            }
            let mut per_hub: BTreeMap<String, BTreeMap<String, f32>> = BTreeMap::new();
            for (c, v) in &values {
                per_hub
                    .entry(c.hub.clone())
                    .or_default()
                    .insert(c.port.clone(), *v);
            }
            for (name, h) in &core.hubs {
                h.set_targets(per_hub.remove(name).unwrap_or_default());
            }
            // Détection des hubs perdus (pour prévenir par vibration).
            let mut lost = false;
            let states: Vec<(String, bool)> = core
                .hubs
                .iter()
                .map(|(n, h)| (n.clone(), h.is_connected()))
                .collect();
            for (n, c) in states {
                let was = core.hub_was_connected.insert(n.clone(), c).unwrap_or(false);
                if was && !c {
                    lost = true;
                    // Au retour du hub, ses moteurs repartent de zéro : pas de
                    // train qui redémarre seul à sa vitesse d'avant.
                    if let Some(e) = core.engine.as_mut() {
                        let channels: Vec<_> = e
                            .channels()
                            .filter(|(ch, _)| ch.hub == n)
                            .map(|(ch, _)| ch.clone())
                            .collect();
                        e.stop(&channels);
                        tracing::warn!(
                            "{}",
                            trf!(
                                "hub « {n} » perdu : ses canaux sont remis à zéro",
                                "hub “{n}” lost: its channels are reset to zero"
                            )
                        );
                    }
                }
            }
            core.probes
                .retain(|_, (_, used)| used.elapsed() < Duration::from_secs(120));

            if self.outputs.receiver_count() > 0 {
                self.outputs.send_replace(OutputsSnapshot {
                    profile: core
                        .engine
                        .as_ref()
                        .and_then(|e| e.active_profile().map(str::to_owned)),
                    paused,
                    values: values.into_iter().map(|(c, v)| (c.to_string(), v)).collect(),
                    inputs: vec![],
                });
            }
            (fx, lost)
        };
        if lost_hub {
            self.rumble_all(Duration::from_millis(600));
        }
        self.effects(fx);
    }

    /// Boucle principale : entrées + cycle de sortie.
    pub async fn run(self: Arc<Self>, mut input_rx: mpsc::Receiver<InputMsg>) {
        let hz = self.settings.lock().unwrap().tick_hz.clamp(5, 200);
        let mut tick = tokio::time::interval(Duration::from_secs_f64(1.0 / hz as f64));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let watchdog = watchdog_interval();
        let mut last_ping = Instant::now();
        loop {
            tokio::select! {
                m = input_rx.recv() => match m {
                    Some(m) => self.on_input(m),
                    None => return,
                },
                _ = tick.tick() => {
                    self.tick();
                    if let Some(w) = watchdog
                        && last_ping.elapsed() >= w {
                            let _ = sd_notify::notify(&[sd_notify::NotifyState::Watchdog]);
                            last_ping = Instant::now();
                        }
                }
            }
        }
    }

    /// Arrêt propre : moteurs à zéro sur tous les hubs connectés.
    pub async fn shutdown(&self) {
        let hubs: Vec<Arc<HubHandle>> = {
            let mut core = self.core.lock().unwrap();
            if let Some(e) = core.engine.as_mut() {
                e.stop_all();
            }
            core.hubs
                .values()
                .cloned()
                .chain(core.probes.values().map(|(h, _)| h.clone()))
                .collect()
        };
        futures::future::join_all(hubs.iter().map(|h| h.stop_all())).await;
    }
}

fn watchdog_interval() -> Option<Duration> {
    sd_notify::watchdog_enabled().map(|d| d / 2)
}
