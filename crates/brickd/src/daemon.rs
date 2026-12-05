//! État central du démon : création active, moteur de mapping, hubs, manettes.

use crate::bt::Bt;
use crate::control::Control;
use crate::hubs::{Command, HubHandle};
use crate::input::{InputMsg, Inputs};
use crate::links::{Links, Spawner};
use crate::sync::LockExt;
use anyhow::{Result, anyhow};
use bluer::Address;
use brick_core::catalog::HubKind;
use brick_core::config::{self, Issue, Settings};
use brick_core::engine::{Effect, Engine};
use brick_core::ipc::{self, ControllerStatus, OutputsSnapshot, Status};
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

pub struct Core {
    pub creation: Option<String>,
    pub creation_error: Option<String>,
    pub issues: Vec<Issue>,
    /// Hubs, télécommandes et connexions des assistants.
    pub links: Links,
    /// Pilotage (moteur de mapping, manettes, pause).
    pub ctl: Control,
}

impl Daemon {
    pub fn new(bt: Bt, inputs: Inputs, settings: Settings, input_tx: mpsc::Sender<InputMsg>) -> Daemon {
        let b = bt.clone();
        let spawner: Spawner = Arc::new(move |spec| HubHandle::spawn(b.clone(), spec));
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
            core: Mutex::new(Core {
                creation: None,
                creation_error: None,
                issues: vec![],
                links: Links::new(spawner),
                ctl: Control::default(),
            }),
            input_events,
            outputs,
            input_tx,
        }
    }

    /// Charge (ou recharge) une création. `None` : plus de création active.
    pub fn load(&self, name: Option<String>) {
        if let Ok(s) = config::load_settings() {
            *self.settings.locked() = s;
        }
        let settings = self.settings.locked().clone();
        let state = config::load_state();
        let mut core = self.core.locked();
        core.creation = name.clone();
        core.creation_error = None;
        core.issues.clear();

        let Some(name) = name else {
            core.ctl.set_engine(None);
            core.links.clear();
            tracing::info!("{}", tr!("aucune création active", "no active creation"));
            return;
        };
        let creation = match config::load_creation(&name) {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("{e}");
                core.creation_error = Some(e.to_string());
                core.ctl.set_engine(None);
                core.links.clear();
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
            core.ctl.set_engine(None);
            core.links.clear();
            return;
        }
        core.issues = issues;

        // Hubs et télécommandes : les connexions inchangées sont gardées.
        let issues = core.links.sync(&creation, &self.input_tx);
        core.issues.extend(issues);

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
        // Réattribue aussi les alias des manettes déjà connectées.
        core.ctl.set_engine(Some(engine));
        core.ctl.idle_off =
            (settings.idle_off_min > 0).then(|| Duration::from_secs(u64::from(settings.idle_off_min) * 60));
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
        let name = self.core.locked().creation.clone();
        self.load(name);
    }

    pub fn status(&self) -> Status {
        let core = self.core.locked();
        let mut controllers = vec![];
        let mut other = vec![];
        if let Some(e) = &core.ctl.engine {
            for (alias, cc) in &e.creation().controllers {
                let dev = core
                    .ctl
                    .devices
                    .values()
                    .find(|(_, a)| a == alias)
                    .map(|(d, _)| d);
                controllers.push(ControllerStatus {
                    alias: alias.clone(),
                    kind: cc.kind,
                    connected: dev.is_some(),
                    device: dev.map(|d| d.path.clone()),
                    name: dev.map(|d| d.name.clone()).or_else(|| cc.name.clone()),
                });
            }
        }
        for (d, a) in core.ctl.devices.values() {
            if a.starts_with('_') {
                other.push(format!("{} ({})", d.name, d.mac.as_deref().unwrap_or(&d.path)));
            }
        }
        Status {
            version: brick_core::VERSION.to_string(),
            creation: core.creation.clone(),
            creation_error: core.creation_error.clone(),
            profile: core
                .ctl
                .engine
                .as_ref()
                .and_then(|e| e.active_profile().map(str::to_owned)),
            profiles: core
                .ctl
                .engine
                .as_ref()
                .map(|e| e.creation().profiles.keys().cloned().collect())
                .unwrap_or_default(),
            paused: core.ctl.paused(),
            hubs: core.links.hubs.values().map(|h| h.status()).collect(),
            controllers,
            other_gamepads: other,
            issues: core.issues.clone(),
            sequences: core
                .ctl
                .engine
                .as_ref()
                .map(|e| e.running_sequences())
                .unwrap_or_default(),
        }
    }

    pub fn set_profile(self: &Arc<Self>, name: &str) -> Result<()> {
        let fx = {
            let mut core = self.core.locked();
            let e = core
                .ctl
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
            let mut core = self.core.locked();
            let e = core
                .ctl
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
        let mut core = self.core.locked();
        if let Some(e) = core.ctl.engine.as_mut() {
            e.stop_all();
        }
    }

    /// Connexion de travail vers un hub (assistants). Réutilise celle de la
    /// création active si le hub en fait partie.
    pub fn probe(&self, address: Address, kind: HubKind) -> Result<Arc<HubHandle>> {
        self.core.locked().links.probe(address, kind)
    }

    pub fn release_probe(&self, address: Address) {
        self.core.locked().links.release_probe(address);
    }

    fn effects(self: &Arc<Self>, fx: Vec<Effect>) {
        for f in fx {
            match f {
                Effect::ProfileChanged(p) => {
                    tracing::info!("{}", trf!("profil « {p} »", "profile “{p}”"));
                    let creation = self.core.locked().creation.clone();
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
                    let hub = self.core.locked().links.hubs.get(&channel.hub).cloned();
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
        if !self.settings.locked().rumble {
            return;
        }
        let paths: Vec<String> = self
            .core
            .lock()
            .unwrap()
            .ctl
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
                let (name, path) = (dev.name.clone(), dev.path.clone());
                let alias = self.core.locked().ctl.device_added(dev);
                tracing::info!(
                    "{}",
                    trf!(
                        "manette « {alias} » : {name} ({path})",
                        "controller “{alias}”: {name} ({path})"
                    )
                );
            }
            InputMsg::Event { path, control, value } => {
                let Some(i) = self.core.locked().ctl.input(&path, &control, value, now) else {
                    return;
                };
                let _ = self.input_events.send(ipc::InputEvent {
                    controller: i.controller,
                    device: i.device,
                    control,
                    value,
                });
                self.effects(i.effects);
            }
            InputMsg::Removed { path } => {
                if let Some((alias, name)) = self.core.locked().ctl.device_removed(&path) {
                    tracing::warn!(
                        "{}",
                        trf!(
                            "manette « {alias} » perdue ({name}) : arrêt de ses canaux",
                            "controller “{alias}” lost ({name}): stopping its channels"
                        )
                    );
                }
            }
        }
    }

    fn tick(self: &Arc<Self>) {
        let now = Instant::now();
        let t = {
            let mut core = self.core.locked();
            let core = &mut *core;
            let t = core.ctl.tick(now, &core.links.hubs);
            for n in &t.lost_hubs {
                tracing::warn!(
                    "{}",
                    trf!(
                        "hub « {n} » perdu : ses canaux sont remis à zéro",
                        "hub “{n}” lost: its channels are reset to zero"
                    )
                );
            }
            core.links.expire_probes();
            if self.outputs.receiver_count() > 0 {
                self.outputs.send_replace(OutputsSnapshot {
                    profile: core
                        .ctl
                        .engine
                        .as_ref()
                        .and_then(|e| e.active_profile().map(str::to_owned)),
                    paused: core.ctl.paused(),
                    values: t.values.iter().map(|(c, v)| (c.to_string(), *v)).collect(),
                    inputs: vec![],
                });
            }
            t
        };
        if !t.lost_hubs.is_empty() {
            self.rumble_all(Duration::from_millis(600));
        }
        for n in &t.idle_hubs {
            self.switch_off_idle(n);
        }
        self.effects(t.effects);
    }

    /// Éteint un hub resté inactif (il économise ses piles ; on le rallume
    /// avec son bouton et brickd s'y reconnecte).
    fn switch_off_idle(self: &Arc<Self>, name: &str) {
        let Some(h) = self.core.locked().links.hubs.get(name).cloned() else {
            return;
        };
        let minutes = self.settings.locked().idle_off_min;
        tracing::info!(
            "{}",
            trf!(
                "hub « {name} » inactif depuis {minutes} min : extinction",
                "hub “{name}” idle for {minutes} min: switching off"
            )
        );
        tokio::spawn(async move {
            let (tx, rx) = tokio::sync::oneshot::channel();
            if h.command(Command::SwitchOff(tx)).await.is_ok()
                && let Ok(Err(e)) = rx.await
            {
                tracing::debug!("{e:#}");
            }
        });
    }

    /// Boucle principale : entrées + cycle de sortie.
    pub async fn run(self: Arc<Self>, mut input_rx: mpsc::Receiver<InputMsg>) {
        let hz = self.settings.locked().tick_hz.clamp(5, 200);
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
            let mut core = self.core.locked();
            core.ctl.stop_all();
            core.links.motor_hubs()
        };
        futures::future::join_all(hubs.iter().map(|h| h.stop_all())).await;
    }
}

fn watchdog_interval() -> Option<Duration> {
    sd_notify::watchdog_enabled().map(|d| d / 2)
}
