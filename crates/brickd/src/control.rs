//! Pilotage, sans Bluetooth ni entrées/sorties : manettes connues, moteur de
//! mapping, pause des assistants, et règles de sûreté (manette perdue, hub
//! perdu). Les hubs ne sont vus qu'au travers de [`HubLink`], ce qui permet
//! de tout tester avec des hubs simulés.

use crate::input::GamepadDev;
use brick_core::config::{ChannelRef, ControllerType, Creation};
use brick_core::engine::{Effect, Engine};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Ce que le pilotage attend d'un hub.
pub trait HubLink: Send + Sync {
    /// Nouvelles consignes (port → valeur -1..1).
    fn set_targets(&self, t: BTreeMap<String, f32>);
    fn is_connected(&self) -> bool;
}

#[derive(Default)]
pub struct Control {
    pub engine: Option<Engine>,
    /// Nombre de clients en mode exclusif (pilotage suspendu).
    pub pause: usize,
    /// Périphérique evdev → (description, alias).
    pub devices: BTreeMap<String, (GamepadDev, String)>,
    extra: usize,
    hub_was_connected: HashMap<String, bool>,
    /// Extinction des hubs inactifs (`None` : jamais).
    pub idle_off: Option<Duration>,
    /// Dernière activité (commande de manette ou moteur en marche) par hub.
    last_activity: HashMap<String, Instant>,
    /// Hubs à qui l'extinction a déjà été demandée (jusqu'à leur retour).
    switched_off: HashSet<String>,
}

/// Événement d'entrée reçu, avec l'alias de la manette.
pub struct Input {
    pub controller: String,
    pub device: String,
    pub effects: Vec<Effect>,
}

/// Résultat d'un cycle de sortie.
pub struct Tick {
    pub effects: Vec<Effect>,
    /// Consignes calculées (nulles si le pilotage est suspendu).
    pub values: BTreeMap<ChannelRef, f32>,
    /// Hubs perdus pendant ce cycle (leurs canaux ont été remis à zéro).
    pub lost_hubs: Vec<String>,
    /// Hubs inactifs depuis trop longtemps : à éteindre.
    pub idle_hubs: Vec<String>,
}

impl Control {
    pub fn paused(&self) -> bool {
        self.pause > 0
    }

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

    /// Nouvelle création : moteur de mapping et alias des manettes.
    pub fn set_engine(&mut self, engine: Option<Engine>) {
        self.engine = engine;
        self.hub_was_connected.clear();
        let devs: Vec<GamepadDev> = self.devices.values().map(|(d, _)| d.clone()).collect();
        self.devices.clear();
        self.extra = 0;
        for d in devs {
            self.device_added(d);
        }
    }

    /// Manette apparue ; renvoie son alias.
    pub fn device_added(&mut self, dev: GamepadDev) -> String {
        let alias = self.alias_for(&dev);
        self.devices.insert(dev.path.clone(), (dev, alias.clone()));
        alias
    }

    /// Commande actionnée. `None` si la manette est inconnue.
    pub fn input(&mut self, path: &str, control: &str, value: f32, now: Instant) -> Option<Input> {
        let (dev, alias) = self.devices.get(path)?;
        let (alias, device) = (alias.clone(), dev.mac.clone().unwrap_or_else(|| path.to_string()));
        // Quelqu'un tient la manette : aucun hub n'est inactif. Le bruit
        // d'un stick au repos ne compte pas.
        let significant = match brick_core::controls::kind(control) {
            brick_core::controls::ControlKind::Button => true,
            _ => value.abs() > 0.2,
        };
        if significant {
            for t in self.last_activity.values_mut() {
                *t = now;
            }
        }
        let effects = if self.paused() {
            vec![]
        } else {
            match self.engine.as_mut() {
                Some(e) => e.input(&alias, control, value, now),
                None => vec![],
            }
        };
        Some(Input {
            controller: alias,
            device,
            effects,
        })
    }

    /// Manette disparue. Si c'était la dernière sous cet alias, ses canaux
    /// s'arrêtent ; renvoie alors `(alias, nom)`.
    pub fn device_removed(&mut self, path: &str) -> Option<(String, String)> {
        let (dev, alias) = self.devices.remove(path)?;
        if self.devices.values().any(|(_, a)| *a == alias) {
            return None;
        }
        if let Some(e) = self.engine.as_mut() {
            e.controller_lost(&alias);
        }
        Some((alias, dev.name))
    }

    /// Cycle de sortie : calcule les consignes et les envoie aux hubs.
    pub fn tick<H: HubLink + ?Sized>(&mut self, now: Instant, hubs: &BTreeMap<String, Arc<H>>) -> Tick {
        // Hubs perdus : leurs moteurs repartiront de zéro à leur retour (pas de
        // train qui redémarre seul à sa vitesse d'avant).
        let mut lost_hubs = vec![];
        for (n, h) in hubs {
            let c = h.is_connected();
            let was = self.hub_was_connected.insert(n.clone(), c).unwrap_or(false);
            if c && !was {
                // (Re)connexion : le délai d'inactivité repart de zéro.
                self.last_activity.insert(n.clone(), now);
                self.switched_off.remove(n);
            }
            if was && !c {
                // Éteint par brickd pour inactivité : pas une perte.
                if !self.switched_off.contains(n) {
                    lost_hubs.push(n.clone());
                }
                if let Some(e) = self.engine.as_mut() {
                    let channels: Vec<_> = e
                        .channels()
                        .filter(|(ch, _)| ch.hub == *n)
                        .map(|(ch, _)| ch.clone())
                        .collect();
                    e.stop(&channels);
                }
            }
        }

        let paused = self.paused();
        let (effects, mut values) = match self.engine.as_mut() {
            Some(e) => (e.tick(now), e.outputs(now)),
            None => (vec![], BTreeMap::new()),
        };
        if paused {
            values.values_mut().for_each(|v| *v = 0.0);
        }
        let mut per_hub: BTreeMap<String, BTreeMap<String, f32>> = BTreeMap::new();
        for (c, v) in &values {
            per_hub
                .entry(c.hub.clone())
                .or_default()
                .insert(c.port.clone(), *v);
        }
        let mut idle_hubs = vec![];
        for (name, h) in hubs {
            let t = per_hub.remove(name).unwrap_or_default();
            if t.values().any(|v| *v != 0.0) {
                self.last_activity.insert(name.clone(), now);
            }
            h.set_targets(t);
            if let Some(limit) = self.idle_off
                && h.is_connected()
                && !self.switched_off.contains(name)
                && self
                    .last_activity
                    .get(name)
                    .is_some_and(|t| now.saturating_duration_since(*t) >= limit)
            {
                self.switched_off.insert(name.clone());
                idle_hubs.push(name.clone());
            }
        }
        Tick {
            effects,
            values,
            lost_hubs,
            idle_hubs,
        }
    }

    /// Arrêt de tous les moteurs (crans compris).
    pub fn stop_all(&mut self) {
        if let Some(e) = self.engine.as_mut() {
            e.stop_all();
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::LockExt;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// Hub simulé : retient les dernières consignes reçues.
    #[derive(Default)]
    struct FakeHub {
        connected: AtomicBool,
        targets: Mutex<BTreeMap<String, f32>>,
    }

    impl FakeHub {
        fn port(&self, p: &str) -> f32 {
            self.targets.locked().get(p).copied().unwrap_or(0.0)
        }
    }

    impl HubLink for FakeHub {
        fn set_targets(&self, t: BTreeMap<String, f32>) {
            *self.targets.locked() = t;
        }
        fn is_connected(&self) -> bool {
            self.connected.load(Ordering::Relaxed)
        }
    }

    const CREATION: &str = r#"
name = "t"
[hubs.loco]
type = "lego-city"
address = "90:84:2B:00:00:01"
[hubs.loco.channels]
A = { kind = "motor" }
B = { kind = "light" }
[controllers.pad1]
mac = "44:16:22:00:00:01"
[profiles.p]
default = true
[[profiles.p.bindings]]
input = "pad1:RT"
target = "loco:A"
mode = "axis"
range = "positive"
[[profiles.p.bindings]]
input = "pad1:RB"
target = "loco:A"
mode = "train-step"
step = 1
steps = 5
[[profiles.p.bindings]]
input = "pad1:A"
target = "loco:B"
mode = "toggle"
"#;

    fn setup() -> (Control, BTreeMap<String, Arc<FakeHub>>, Arc<FakeHub>) {
        let c = brick_core::config::parse_creation(CREATION).unwrap();
        let mut ctl = Control::default();
        ctl.set_engine(Some(Engine::new(c, None, None)));
        ctl.device_added(GamepadDev {
            path: "/dev/input/event20".into(),
            name: "Xbox Wireless Controller".into(),
            mac: Some("44:16:22:00:00:01".into()),
            vendor: 0x045e,
            product: 0x0b13,
            usb: false,
        });
        let hub = Arc::new(FakeHub::default());
        hub.connected.store(true, Ordering::Relaxed);
        let hubs = BTreeMap::from([("loco".to_string(), hub.clone())]);
        (ctl, hubs, hub)
    }

    const PAD: &str = "/dev/input/event20";

    fn press(ctl: &mut Control, control: &str, now: Instant) {
        ctl.input(PAD, control, 1.0, now);
        ctl.input(PAD, control, 0.0, now);
    }

    #[test]
    fn consignes_envoyees_au_hub() {
        let (mut ctl, hubs, hub) = setup();
        let now = Instant::now();
        let i = ctl.input(PAD, "RT", 0.5, now).unwrap();
        assert_eq!(i.controller, "pad1");
        ctl.tick(now, &hubs);
        assert!(hub.port("A") > 0.0);
    }

    #[test]
    fn manette_perdue_arrete_ses_canaux() {
        let (mut ctl, hubs, hub) = setup();
        let now = Instant::now();
        press(&mut ctl, "RB", now);
        press(&mut ctl, "A", now);
        ctl.tick(now, &hubs);
        assert!(hub.port("A") > 0.0);
        assert!(hub.port("B") > 0.0);
        assert_eq!(ctl.device_removed(PAD).map(|x| x.0).as_deref(), Some("pad1"));
        ctl.tick(now, &hubs);
        assert_eq!(hub.port("A"), 0.0, "le train ne doit pas continuer seul");
        // Elle revient : rien ne repart tout seul.
        ctl.device_added(GamepadDev {
            path: PAD.into(),
            name: "Xbox Wireless Controller".into(),
            mac: Some("44:16:22:00:00:01".into()),
            vendor: 0x045e,
            product: 0x0b13,
            usb: false,
        });
        ctl.tick(now, &hubs);
        assert_eq!(hub.port("A"), 0.0);
    }

    #[test]
    fn manette_en_double_ne_coupe_pas() {
        // La même manette vue sous deux nœuds evdev : en perdre un ne coupe rien.
        let (mut ctl, hubs, hub) = setup();
        ctl.device_added(GamepadDev {
            path: "/dev/input/js0".into(),
            name: "Xbox Wireless Controller".into(),
            mac: Some("44:16:22:00:00:01".into()),
            vendor: 0x045e,
            product: 0x0b13,
            usb: false,
        });
        let now = Instant::now();
        press(&mut ctl, "RB", now);
        assert!(ctl.device_removed("/dev/input/js0").is_none());
        ctl.tick(now, &hubs);
        assert!(hub.port("A") > 0.0);
    }

    #[test]
    fn hub_perdu_repart_de_zero() {
        let (mut ctl, hubs, hub) = setup();
        let now = Instant::now();
        press(&mut ctl, "RB", now);
        ctl.tick(now, &hubs);
        assert!(hub.port("A") > 0.0);
        hub.connected.store(false, Ordering::Relaxed);
        let t = ctl.tick(now, &hubs);
        assert_eq!(t.lost_hubs, ["loco"]);
        hub.connected.store(true, Ordering::Relaxed);
        let t = ctl.tick(now + Duration::from_millis(50), &hubs);
        assert!(t.lost_hubs.is_empty());
        assert_eq!(hub.port("A"), 0.0, "au retour du hub, le train reste arrêté");
    }

    #[test]
    fn assistant_suspend_le_pilotage() {
        let (mut ctl, hubs, hub) = setup();
        let now = Instant::now();
        press(&mut ctl, "RB", now);
        ctl.pause += 1;
        ctl.tick(now, &hubs);
        assert_eq!(hub.port("A"), 0.0);
        // Les commandes pendant la pause sont ignorées…
        press(&mut ctl, "RB", now);
        // …et à la reprise, seul le cran d'avant la pause compte.
        ctl.pause -= 1;
        ctl.tick(now, &hubs);
        let one_step = hub.port("A");
        assert!(one_step > 0.0 && one_step <= 0.21, "{one_step}");
    }

    #[test]
    fn arret_general() {
        let (mut ctl, hubs, hub) = setup();
        let now = Instant::now();
        press(&mut ctl, "RB", now);
        press(&mut ctl, "A", now);
        ctl.stop_all();
        ctl.tick(now, &hubs);
        assert_eq!(hub.port("A"), 0.0);
        assert_eq!(hub.port("B"), 0.0);
    }

    #[test]
    fn hub_inactif_eteint() {
        let (mut ctl, hubs, hub) = setup();
        ctl.idle_off = Some(Duration::from_secs(600));
        let t0 = Instant::now();
        assert!(ctl.tick(t0, &hubs).idle_hubs.is_empty());
        // Une commande de manette repousse l'extinction.
        ctl.input(PAD, "A", 1.0, t0 + Duration::from_secs(500));
        ctl.input(PAD, "A", 0.0, t0 + Duration::from_secs(500));
        ctl.input(PAD, "A", 1.0, t0 + Duration::from_secs(500));
        ctl.input(PAD, "A", 0.0, t0 + Duration::from_secs(500));
        assert!(
            ctl.tick(t0 + Duration::from_secs(700), &hubs)
                .idle_hubs
                .is_empty()
        );
        let t = ctl.tick(t0 + Duration::from_secs(1101), &hubs);
        assert_eq!(t.idle_hubs, ["loco"]);
        // Demandé une seule fois.
        assert!(
            ctl.tick(t0 + Duration::from_secs(1200), &hubs)
                .idle_hubs
                .is_empty()
        );
        // Le hub s'éteint : ce n'est pas signalé comme une perte.
        hub.connected.store(false, Ordering::Relaxed);
        assert!(
            ctl.tick(t0 + Duration::from_secs(1201), &hubs)
                .lost_hubs
                .is_empty()
        );
        // Rallumé : le délai repart de zéro.
        hub.connected.store(true, Ordering::Relaxed);
        assert!(
            ctl.tick(t0 + Duration::from_secs(1300), &hubs)
                .idle_hubs
                .is_empty()
        );
        assert_eq!(
            ctl.tick(t0 + Duration::from_secs(1901), &hubs).idle_hubs,
            ["loco"]
        );
    }

    #[test]
    fn bruit_du_stick_ignore() {
        let (mut ctl, hubs, _hub) = setup();
        ctl.idle_off = Some(Duration::from_secs(600));
        let t0 = Instant::now();
        ctl.tick(t0, &hubs);
        for s in 1..700 {
            ctl.input(PAD, "LS_X", 0.03, t0 + Duration::from_secs(s));
        }
        assert_eq!(ctl.tick(t0 + Duration::from_secs(700), &hubs).idle_hubs, ["loco"]);
    }

    #[test]
    fn train_en_marche_pas_inactif() {
        // Le train roule sans qu'on touche la manette : on ne l'éteint pas.
        let (mut ctl, hubs, _hub) = setup();
        ctl.idle_off = Some(Duration::from_secs(600));
        let t0 = Instant::now();
        press(&mut ctl, "RB", t0);
        for m in 1..=30 {
            let t = ctl.tick(t0 + Duration::from_secs(60 * m), &hubs);
            assert!(t.idle_hubs.is_empty(), "éteint après {m} min");
        }
    }

    #[test]
    fn extinction_desactivee() {
        let (mut ctl, hubs, _hub) = setup();
        let t0 = Instant::now();
        ctl.tick(t0, &hubs);
        assert!(
            ctl.tick(t0 + Duration::from_secs(36_000), &hubs)
                .idle_hubs
                .is_empty()
        );
    }

    #[test]
    fn sans_creation_aucune_consigne() {
        let (mut ctl, hubs, hub) = setup();
        let now = Instant::now();
        press(&mut ctl, "RB", now);
        ctl.set_engine(None);
        ctl.tick(now, &hubs);
        assert_eq!(hub.port("A"), 0.0);
    }
}
