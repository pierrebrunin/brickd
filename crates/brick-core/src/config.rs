//! Fichiers de configuration.
//!
//! - `<config>/brickd.toml` : réglages du démon ([`Settings`]) ;
//! - `<config>/creations/<nom>.toml` : une création ([`Creation`]) ;
//! - `<state>/state.toml` : création active ([`State`]).
//!
//! Les valeurs en pourcentage (`value`, `max`, `deadzone`, `step`) sont
//! écrites de 0 à 100 dans les fichiers.

use crate::catalog::{ChannelKind, HubKind};
use crate::controls;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::PathBuf;

/// Emplacements des fichiers. Surchargeables par variables d'environnement
/// (utile pour lancer brickd sans l'installer).
pub mod paths {
    use std::path::PathBuf;

    fn env_or(var: &str, default: &str) -> PathBuf {
        std::env::var_os(var)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(default))
    }

    pub fn config_dir() -> PathBuf {
        env_or("BRICKD_CONFIG_DIR", "/etc/brickd")
    }
    pub fn state_dir() -> PathBuf {
        env_or("BRICKD_STATE_DIR", "/var/lib/brickd")
    }
    pub fn socket() -> PathBuf {
        env_or("BRICKD_SOCKET", "/run/brickd/brickd.sock")
    }
    pub fn settings_file() -> PathBuf {
        config_dir().join("brickd.toml")
    }
    pub fn creations_dir() -> PathBuf {
        config_dir().join("creations")
    }
    pub fn creation_file(name: &str) -> PathBuf {
        creations_dir().join(format!("{name}.toml"))
    }
    pub fn state_file() -> PathBuf {
        state_dir().join("state.toml")
    }
}

// ---------------------------------------------------------------- réglages

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Fréquence d'envoi des consignes aux hubs (Hz).
    pub tick_hz: u32,
    /// Adaptateur Bluetooth (`hci0`…). Par défaut : celui de BlueZ.
    pub adapter: Option<String>,
    /// Arrêt d'urgence : commande à maintenir sur n'importe quelle manette.
    pub emergency_stop: Option<EmergencyStop>,
    /// Vibration de la manette lors d'événements (hub perdu, changement de profil).
    pub rumble: bool,
    /// Niveau de journalisation (`error`, `warn`, `info`, `debug`, `trace`).
    pub log_level: String,
    /// Accepter aussi claviers et pavés numériques comme manettes
    /// (touches nommées `raw:key:…`). Désactivé par défaut.
    pub keyboards: bool,
    /// Langue des messages du démon (`fr`, `en`). Par défaut : la locale
    /// du système.
    pub language: Option<String>,
    /// Éteint un hub resté inactif ce nombre de minutes (aucune commande de
    /// manette, aucun moteur en marche) ; 0 : jamais. Un hub connecté ne
    /// s'éteint pas de lui-même.
    pub idle_off_min: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmergencyStop {
    pub input: String,
    #[serde(default = "default_hold_ms")]
    pub hold_ms: u64,
}

fn default_hold_ms() -> u64 {
    1000
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            tick_hz: 30,
            adapter: None,
            emergency_stop: Some(EmergencyStop {
                input: "Guide".into(),
                hold_ms: default_hold_ms(),
            }),
            rumble: true,
            log_level: "info".into(),
            keyboards: false,
            language: None,
            idle_off_min: 10,
        }
    }
}

/// État conservé entre deux démarrages.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Création pilotée au démarrage.
    pub active_creation: Option<String>,
    /// Dernier profil utilisé, par création.
    pub active_profiles: BTreeMap<String, String>,
}

// ---------------------------------------------------------------- création

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Creation {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub hubs: BTreeMap<String, HubConfig>,
    #[serde(default)]
    pub controllers: BTreeMap<String, ControllerConfig>,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    #[serde(default, skip_serializing_if = "ProfileSwitch::is_empty")]
    pub profile_switch: ProfileSwitch,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sequences: BTreeMap<String, Sequence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubConfig {
    #[serde(rename = "type")]
    pub kind: HubKind,
    /// Adresse Bluetooth (hubs connectés).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Canal radio / identifiant d'appairage (hubs par advertising).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    /// Couleur de la LED du hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub led: Option<String>,
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ChannelConfig {
    #[serde(default)]
    pub kind: ChannelKind,
    /// À quoi sert la sortie (traction, lumières, direction, grue).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// Inverse le sens du moteur.
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
    /// Appareil branché (information, ex. `train-motor-88011`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Puissance maximale du canal (%).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    /// Servo : débattement de part et d'autre du centre (degrés).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_angle: Option<u16>,
    /// Servo : position du centre (degrés, après calibration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<i32>,
    /// Pas à pas : angle d'un pas (degrés).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_angle: Option<u32>,
}

/// Fonction d'une sortie, telle que l'utilisateur la décrit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// Faire avancer et reculer le modèle.
    Traction,
    /// Lumières.
    Lights,
    /// Direction (servo ou moteur).
    Steering,
    /// Grue, bras, treuil : monter et descendre.
    Crane,
}

impl Role {
    pub const ALL: [Role; 4] = [Role::Traction, Role::Lights, Role::Steering, Role::Crane];

    pub fn label(self) -> &'static str {
        match self {
            Role::Traction => tr!("traction", "traction"),
            Role::Lights => tr!("lumières", "lights"),
            Role::Steering => tr!("direction", "steering"),
            Role::Crane => tr!("grue", "crane"),
        }
    }

    /// Type de canal à utiliser pour ce rôle (`encoder` : le moteur branché
    /// sait se positionner en angle).
    pub fn channel_kind(self, encoder: bool) -> ChannelKind {
        match self {
            Role::Lights => ChannelKind::Light,
            Role::Steering if encoder => ChannelKind::Servo,
            _ => ChannelKind::Motor,
        }
    }

    /// Rôle supposé d'un canal configuré sans rôle.
    pub fn from_kind(kind: ChannelKind) -> Role {
        match kind {
            ChannelKind::Light => Role::Lights,
            ChannelKind::Servo => Role::Steering,
            ChannelKind::Stepper => Role::Crane,
            ChannelKind::Motor => Role::Traction,
        }
    }
}

impl ChannelConfig {
    /// Rôle déclaré, ou déduit du type de canal.
    pub fn effective_role(&self) -> Role {
        self.role.unwrap_or_else(|| Role::from_kind(self.kind))
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Source d'entrées.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ControllerType {
    /// Manette vue par le noyau (/dev/input/event*).
    #[default]
    Gamepad,
    /// Télécommande LEGO Powered Up 88010 (lue en BLE par brickd).
    LegoRemote,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerConfig {
    #[serde(rename = "type", default, skip_serializing_if = "is_default_controller")]
    pub kind: ControllerType,
    /// Adresse Bluetooth (champ `uniq` d'evdev).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    /// Nom du périphérique (utilisé si `mac` est absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

fn is_default_controller(t: &ControllerType) -> bool {
    *t == ControllerType::Gamepad
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileSwitch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<String>,
}

impl ProfileSwitch {
    pub fn is_empty(&self) -> bool {
        self.next.is_none() && self.prev.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
    /// Profil dont on reprend les associations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherit: Option<String>,
    /// Bride toutes les sorties du profil (%).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    #[serde(default)]
    pub bindings: Vec<Binding>,
}

/// Une ou plusieurs cibles.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Targets {
    One(String),
    Many(Vec<String>),
}

impl Targets {
    pub fn list(&self) -> Vec<&str> {
        match self {
            Targets::One(s) => vec![s.as_str()],
            Targets::Many(v) => v.iter().map(String::as_str).collect(),
        }
    }
}

impl Default for Targets {
    fn default() -> Self {
        Targets::Many(vec![])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Sortie active tant que le bouton est appuyé.
    Button,
    /// Un appui allume, l'appui suivant éteint.
    Toggle,
    /// Valeur proportionnelle à l'axe.
    Axis,
    /// Vitesse par crans (`steps` crans par sens).
    TrainStep,
    /// Ajoute `step` % à chaque appui (luminosité, position…).
    Step,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// Arrête les cibles (remet aussi les crans à zéro).
    Stop,
    /// Arrête tout.
    StopAll,
    ProfileNext,
    ProfilePrev,
    /// Active le profil `profile`.
    Profile,
    /// Lance la séquence `sequence`.
    Sequence,
    /// Arrête la séquence `sequence` (ou toutes).
    SequenceStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Range {
    #[default]
    Full,
    Positive,
    Negative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Curve {
    #[default]
    Linear,
    Exponential,
    Logarithmic,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// `manette:Commande`, `manette:Modificateur+Commande` ou `any:Commande`.
    pub input: String,
    #[serde(default, skip_serializing_if = "is_empty_targets")]
    pub target: Targets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Valeur envoyée (bouton, bascule), en % (-100..100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Range>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
    /// Zone morte de l'axe (%).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadzone: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<Curve>,
    /// Valeur maximale (%).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    /// Pas : nombre de crans (train-step, signé) ou % (step).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f32>,
    /// Nombre de crans par sens (train-step).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<String>,
}

fn is_empty_targets(t: &Targets) -> bool {
    t.list().is_empty()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sequence {
    /// Rejouer en boucle jusqu'à l'arrêt.
    #[serde(default, rename = "loop", skip_serializing_if = "is_false")]
    pub repeat: bool,
    #[serde(default)]
    pub steps: Vec<SequenceStep>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SequenceStep {
    #[serde(default, skip_serializing_if = "is_empty_targets")]
    pub target: Targets,
    /// Valeur (%) appliquée aux cibles pendant l'étape.
    #[serde(default)]
    pub value: f32,
    /// Durée de l'étape (ms).
    pub duration_ms: u64,
}

// ---------------------------------------------------------------- références

/// Canal d'un hub : `hub:port`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChannelRef {
    pub hub: String,
    pub port: String,
}

impl ChannelRef {
    pub fn parse(s: &str) -> Option<ChannelRef> {
        let (hub, port) = s.split_once(':')?;
        let (hub, port) = (hub.trim(), port.trim());
        if hub.is_empty() || port.is_empty() {
            return None;
        }
        Some(ChannelRef {
            hub: hub.to_string(),
            port: port.to_uppercase(),
        })
    }
}

impl fmt::Display for ChannelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.hub, self.port)
    }
}

/// Manette joker : toute manette connectée.
pub const ANY_CONTROLLER: &str = "any";

/// Entrée : `manette:[Mod+…]Commande`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InputRef {
    pub controller: String,
    pub modifiers: Vec<String>,
    pub control: String,
}

impl InputRef {
    pub fn parse(s: &str) -> Option<InputRef> {
        let (controller, rest) = match s.split_once(':') {
            // « raw:key:0x120 » sans préfixe de manette
            Some(("raw", _)) => (ANY_CONTROLLER, s),
            Some((c, r)) => (c.trim(), r.trim()),
            None => (ANY_CONTROLLER, s.trim()),
        };
        let mut parts: Vec<String> = rest.split('+').map(|p| p.trim().to_string()).collect();
        let control = parts.pop()?;
        if control.is_empty() || controller.is_empty() || parts.iter().any(String::is_empty) {
            return None;
        }
        Some(InputRef {
            controller: controller.to_string(),
            modifiers: parts,
            control,
        })
    }

    pub fn matches_controller(&self, alias: &str) -> bool {
        self.controller == ANY_CONTROLLER || self.controller == alias
    }
}

impl fmt::Display for InputRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.controller)?;
        for m in &self.modifiers {
            write!(f, "{m}+")?;
        }
        write!(f, "{}", self.control)
    }
}

// ---------------------------------------------------------------- chargement

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{path} : {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path} : {message}")]
    Parse { path: PathBuf, message: String },
}

pub fn load_settings() -> Result<Settings, ConfigError> {
    let path = paths::settings_file();
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|e| ConfigError::Parse {
            path,
            message: e.to_string(),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(source) => Err(ConfigError::Io { path, source }),
    }
}

pub fn load_state() -> State {
    std::fs::read_to_string(paths::state_file())
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_state(state: &State) -> std::io::Result<()> {
    let text = toml::to_string_pretty(state).map_err(std::io::Error::other)?;
    write_atomic(&paths::state_file(), &text)
}

/// Écrit un fichier via un fichier temporaire + renommage.
pub fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

pub fn parse_creation(text: &str) -> Result<Creation, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

pub fn load_creation(name: &str) -> Result<Creation, ConfigError> {
    let path = paths::creation_file(name);
    let text = std::fs::read_to_string(&path).map_err(|source| ConfigError::Io {
        path: path.clone(),
        source,
    })?;
    parse_creation(&text).map_err(|message| ConfigError::Parse { path, message })
}

/// Noms des créations présentes, triés.
pub fn list_creations() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(paths::creations_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (p.extension()? == "toml").then(|| p.file_stem()?.to_str().map(str::to_owned))?
        })
        .collect();
    v.sort();
    v
}

/// Nom de création ou d'élément valide : lettres, chiffres, `-`, `_`.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name != ANY_CONTROLLER
        && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

// ---------------------------------------------------------------- validation

/// Problème détecté dans une création.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub error: bool,
    pub message: String,
}

impl Creation {
    /// Canaux (`hub:port`) ayant ce rôle, dans l'ordre des hubs et des ports.
    pub fn channels_with_role(&self, role: Role) -> Vec<String> {
        let mut v = vec![];
        for (h, hub) in &self.hubs {
            for (p, ch) in &hub.channels {
                if ch.effective_role() == role {
                    v.push(format!("{h}:{p}"));
                }
            }
        }
        v
    }

    /// Rôles présents dans la création, dans l'ordre de [`Role::ALL`].
    pub fn roles(&self) -> Vec<Role> {
        Role::ALL
            .into_iter()
            .filter(|r| !self.channels_with_role(*r).is_empty())
            .collect()
    }

    /// Configuration d'un canal `hub:port`.
    pub fn channel_config(&self, target: &str) -> Option<&ChannelConfig> {
        let (h, p) = target.split_once(':')?;
        self.hubs.get(h)?.channels.get(p)
    }

    /// Profil utilisé au démarrage.
    pub fn default_profile(&self) -> Option<&str> {
        self.profiles
            .iter()
            .find(|(_, p)| p.default)
            .or_else(|| self.profiles.iter().next())
            .map(|(n, _)| n.as_str())
    }

    /// Associations d'un profil, héritage compris. Une association du
    /// profil remplace celle du parent qui a la même entrée.
    pub fn resolved_bindings(&self, profile: &str) -> Result<Vec<Binding>, String> {
        let mut chain = vec![];
        let mut seen = HashSet::new();
        let mut cur = Some(profile.to_string());
        while let Some(name) = cur {
            if !seen.insert(name.clone()) {
                return Err(trf!(
                    "héritage circulaire au profil « {name} »",
                    "circular inheritance at profile “{name}”"
                ));
            }
            let p = self
                .profiles
                .get(&name)
                .ok_or_else(|| trf!("profil « {name} » introuvable", "profile “{name}” not found"))?;
            chain.push(p);
            cur = p.inherit.clone();
        }
        let mut out: Vec<Binding> = vec![];
        for p in chain.iter().rev() {
            for b in &p.bindings {
                out.retain(|o| o.input != b.input || o.target != b.target);
                out.push(b.clone());
            }
        }
        Ok(out)
    }

    /// Bride du profil (héritée si absente), en %.
    pub fn profile_max(&self, profile: &str) -> f32 {
        let mut cur = self.profiles.get(profile);
        let mut guard = 0;
        while let Some(p) = cur {
            if let Some(m) = p.max {
                return m;
            }
            guard += 1;
            if guard > 32 {
                break;
            }
            cur = p.inherit.as_ref().and_then(|i| self.profiles.get(i));
        }
        100.0
    }

    /// Configuration d'un canal (`None` si le hub ou le port est inconnu).
    pub fn channel(&self, c: &ChannelRef) -> Option<(&HubConfig, ChannelConfig)> {
        let hub = self.hubs.get(&c.hub)?;
        hub.kind.port(&c.port)?;
        Some((hub, hub.channels.get(&c.port).cloned().unwrap_or_default()))
    }

    /// Vérifie la cohérence de la création.
    pub fn validate(&self) -> Vec<Issue> {
        let mut issues = vec![];
        let mut err = |m: String| {
            issues.push(Issue {
                error: true,
                message: m,
            })
        };
        if !valid_name(&self.name) {
            err(trf!(
                "nom de création invalide : « {} »",
                "invalid creation name: “{}”",
                self.name
            ));
        }
        let mut addresses = HashSet::new();
        for (name, hub) in &self.hubs {
            if !valid_name(name) {
                err(trf!(
                    "nom de hub invalide : « {name} »",
                    "invalid hub name: “{name}”"
                ));
            }
            let info = hub.kind.info();
            if hub.kind.is_controller() {
                err(trf!(
                    "« {name} » : la {} se déclare dans [controllers] (type = \"lego-remote\")",
                    "“{name}”: a {} is declared in [controllers] (type = \"lego-remote\")",
                    info.name()
                ));
            }
            match (&hub.address, info.transport) {
                (None, crate::catalog::Transport::Gatt) => err(trf!(
                    "hub « {name} » : adresse Bluetooth manquante",
                    "hub “{name}”: Bluetooth address missing"
                )),
                (Some(a), _) => {
                    if !valid_mac(a) {
                        err(trf!(
                            "hub « {name} » : adresse « {a} » invalide",
                            "hub “{name}”: invalid address “{a}”"
                        ));
                    } else if !addresses.insert(a.to_uppercase()) {
                        err(trf!(
                            "hub « {name} » : adresse {a} déjà utilisée",
                            "hub “{name}”: address {a} already used"
                        ));
                    }
                }
                _ => {}
            }
            for (port, ch) in &hub.channels {
                let Some(p) = hub.kind.port(port) else {
                    err(trf!(
                        "hub « {name} » : le port {port} n'existe pas sur un {} (ports : {})",
                        "hub “{name}”: port {port} does not exist on a {} (ports: {})",
                        info.name(),
                        info.ports.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")
                    ));
                    continue;
                };
                if matches!(ch.kind, ChannelKind::Servo | ChannelKind::Stepper) && !p.encoder {
                    err(trf!(
                        "hub « {name} », port {port} : un {} ne sait pas piloter un {}",
                        "hub “{name}”, port {port}: a {} cannot drive a {}",
                        info.name(),
                        ch.kind.label()
                    ));
                }
            }
            if let Some(led) = &hub.led
                && crate::catalog::led_color_index(led).is_none()
            {
                err(trf!(
                    "hub « {name} » : couleur de LED « {led} » inconnue",
                    "hub “{name}”: unknown LED colour “{led}”"
                ));
            }
        }
        for (name, c) in &self.controllers {
            if !valid_name(name) {
                err(trf!(
                    "nom de manette invalide : « {name} »",
                    "invalid controller name: “{name}”"
                ));
            }
            if c.kind == ControllerType::LegoRemote && c.mac.is_none() {
                err(trf!(
                    "télécommande « {name} » : adresse `mac` manquante",
                    "remote “{name}”: `mac` address missing"
                ));
            }
            if c.mac.is_none() && c.name.is_none() {
                err(trf!(
                    "manette « {name} » : indiquer `mac` ou `name`",
                    "controller “{name}”: specify `mac` or `name`"
                ));
            }
            if let Some(m) = &c.mac
                && !valid_mac(m)
            {
                err(trf!(
                    "manette « {name} » : adresse « {m} » invalide",
                    "controller “{name}”: invalid address “{m}”"
                ));
            }
        }
        if self.profiles.is_empty() {
            issues.push(Issue {
                error: false,
                message: tr!(
                    "aucun profil : la manette ne pilotera rien",
                    "no profile: the controller will not drive anything"
                )
                .into(),
            });
        }
        if self.profiles.values().filter(|p| p.default).count() > 1 {
            issues.push(Issue {
                error: true,
                message: tr!(
                    "plusieurs profils marqués `default = true`",
                    "several profiles marked `default = true`"
                )
                .into(),
            });
        }
        for (pname, p) in &self.profiles {
            if let Some(i) = &p.inherit
                && !self.profiles.contains_key(i)
            {
                issues.push(Issue {
                    error: true,
                    message: trf!(
                        "profil « {pname} » : hérite de « {i} » qui n'existe pas",
                        "profile “{pname}”: inherits from “{i}” which does not exist"
                    ),
                });
            }
            if let Err(e) = self.resolved_bindings(pname) {
                issues.push(Issue {
                    error: true,
                    message: e,
                });
                continue;
            }
            for (i, b) in p.bindings.iter().enumerate() {
                let at = trf!(
                    "profil « {pname} », association {} ({})",
                    "profile “{pname}”, binding {} ({})",
                    i + 1,
                    b.input
                );
                for m in self.check_binding(b) {
                    issues.push(Issue {
                        error: m.error,
                        message: format!("{at} : {}", m.message),
                    });
                }
            }
        }
        for (field, v) in [
            ("next", &self.profile_switch.next),
            ("prev", &self.profile_switch.prev),
        ] {
            if let Some(v) = v
                && let Some(m) = self.check_input(v)
            {
                issues.push(Issue {
                    error: true,
                    message: trf!("profile_switch.{field} : {m}", "profile_switch.{field}: {m}"),
                });
            }
        }
        for (sname, s) in &self.sequences {
            for (i, step) in s.steps.iter().enumerate() {
                for t in step.target.list() {
                    if let Some(m) = self.check_target(t) {
                        issues.push(Issue {
                            error: true,
                            message: trf!(
                                "séquence « {sname} », étape {} : {m}",
                                "sequence “{sname}”, step {}: {m}",
                                i + 1
                            ),
                        });
                    }
                }
            }
        }
        issues
    }

    fn check_input(&self, s: &str) -> Option<String> {
        let Some(i) = InputRef::parse(s) else {
            return Some(trf!(
                "entrée « {s} » illisible (attendu : manette:Commande)",
                "unreadable input “{s}” (expected: controller:Control)"
            ));
        };
        if i.controller != ANY_CONTROLLER && !self.controllers.contains_key(&i.controller) {
            return Some(trf!(
                "manette « {} » non déclarée",
                "controller “{}” not declared",
                i.controller
            ));
        }
        for c in i.modifiers.iter().chain(std::iter::once(&i.control)) {
            if !controls::is_known(c) {
                return Some(trf!("commande « {c} » inconnue", "unknown control “{c}”"));
            }
        }
        None
    }

    fn check_target(&self, t: &str) -> Option<String> {
        let Some(c) = ChannelRef::parse(t) else {
            return Some(trf!(
                "cible « {t} » illisible (attendu : hub:port)",
                "unreadable target “{t}” (expected: hub:port)"
            ));
        };
        let Some(hub) = self.hubs.get(&c.hub) else {
            return Some(trf!("hub « {} » non déclaré", "hub “{}” not declared", c.hub));
        };
        if hub.kind.port(&c.port).is_none() {
            return Some(trf!(
                "le port {} n'existe pas sur le hub « {} »",
                "port {} does not exist on hub “{}”",
                c.port,
                c.hub
            ));
        }
        None
    }

    fn check_binding(&self, b: &Binding) -> Vec<Issue> {
        let mut out = vec![];
        let mut e = |m: String| {
            out.push(Issue {
                error: true,
                message: m,
            })
        };
        if let Some(m) = self.check_input(&b.input) {
            e(m);
        }
        for t in b.target.list() {
            if let Some(m) = self.check_target(t) {
                e(m);
            }
        }
        match (b.mode, b.action) {
            (Some(_), Some(_)) => e(tr!(
                "`mode` et `action` sont exclusifs",
                "`mode` and `action` are mutually exclusive"
            )
            .into()),
            (_, Some(Action::Profile)) => match &b.profile {
                Some(p) if self.profiles.contains_key(p) => {}
                Some(p) => e(trf!("profil « {p} » inconnu", "unknown profile “{p}”")),
                None => e(tr!(
                    "`action = \"profile\"` demande `profile = \"…\"`",
                    "`action = \"profile\"` requires `profile = \"…\"`"
                )
                .into()),
            },
            (_, Some(Action::Sequence)) => match &b.sequence {
                Some(s) if self.sequences.contains_key(s) => {}
                Some(s) => e(trf!("séquence « {s} » inconnue", "unknown sequence “{s}”")),
                None => e(tr!(
                    "`action = \"sequence\"` demande `sequence = \"…\"`",
                    "`action = \"sequence\"` requires `sequence = \"…\"`"
                )
                .into()),
            },
            (_, Some(Action::Stop)) if b.target.list().is_empty() => e(tr!(
                "`action = \"stop\"` demande au moins une cible",
                "`action = \"stop\"` requires at least one target"
            )
            .into()),
            (_, Some(_)) => {}
            (_, None) if b.target.list().is_empty() => {
                e(tr!("aucune cible (`target`)", "no target (`target`)").into())
            }
            (Some(Mode::TrainStep), None) if b.step.is_none() => e(tr!(
                "`mode = \"train-step\"` demande `step = 1` ou `step = -1`",
                "`mode = \"train-step\"` requires `step = 1` or `step = -1`"
            )
            .into()),
            (Some(Mode::Step), None) if b.step.is_none() => e(tr!(
                "`mode = \"step\"` demande `step` (en %)",
                "`mode = \"step\"` requires `step` (in %)"
            )
            .into()),
            _ => {}
        }
        out
    }
}

/// Adresse Bluetooth `AA:BB:CC:DD:EE:FF`.
pub fn valid_mac(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const TRAIN: &str = r#"
name = "train"
description = "Train City"

[hubs.loco]
type = "lego-city"
address = "90:84:2B:12:34:56"
led = "blue"

[hubs.loco.channels]
A = { kind = "motor", device = "train-motor-88011" }
B = { kind = "light", device = "lights-88005" }

[controllers.pad1]
mac = "44:16:22:FE:D8:D4"
name = "Xbox Wireless Controller"

[profiles.conduite]
default = true

[[profiles.conduite.bindings]]
input = "pad1:RB"
target = "loco:A"
mode = "train-step"
step = 1
steps = 5

[[profiles.conduite.bindings]]
input = "pad1:LB"
target = "loco:A"
mode = "train-step"
step = -1
steps = 5

[[profiles.conduite.bindings]]
input = "pad1:X"
target = "loco:A"
action = "stop"

[[profiles.conduite.bindings]]
input = "pad1:RT"
target = "loco:A"
mode = "axis"
range = "positive"
curve = "exponential"
max = 80

[[profiles.conduite.bindings]]
input = "pad1:A"
target = "loco:B"
mode = "toggle"
value = 100

[[profiles.conduite.bindings]]
input = "pad1:B"
action = "stop-all"

[profiles.manoeuvre]
inherit = "conduite"
max = 35

[profile_switch]
next = "pad1:Guide+DPad_Right"
prev = "pad1:Guide+DPad_Left"
"#;

    #[test]
    fn exemple_de_la_spec() {
        let c = parse_creation(TRAIN).unwrap();
        assert!(c.validate().is_empty(), "{:?}", c.validate());
        assert_eq!(c.default_profile(), Some("conduite"));
        assert_eq!(c.resolved_bindings("manoeuvre").unwrap().len(), 6);
        assert_eq!(c.profile_max("manoeuvre"), 35.0);
        assert_eq!(c.profile_max("conduite"), 100.0);
    }

    #[test]
    fn erreurs_detectees() {
        crate::i18n::set_thread(Some(crate::i18n::Lang::Fr));
        let mut c = parse_creation(TRAIN).unwrap();
        c.hubs
            .get_mut("loco")
            .unwrap()
            .channels
            .insert("C".into(), ChannelConfig::default());
        c.profiles.get_mut("conduite").unwrap().bindings.push(Binding {
            input: "pad2:A".into(),
            target: Targets::One("loco:Z".into()),
            ..Default::default()
        });
        let msgs: Vec<String> = c.validate().into_iter().map(|i| i.message).collect();
        assert!(msgs.iter().any(|m| m.contains("port C n'existe pas")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("pad2")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("port Z")), "{msgs:?}");
    }

    #[test]
    fn heritage_circulaire() {
        crate::i18n::set_thread(Some(crate::i18n::Lang::Fr));
        let mut c = parse_creation(TRAIN).unwrap();
        c.profiles.get_mut("conduite").unwrap().inherit = Some("manoeuvre".into());
        assert!(c.resolved_bindings("conduite").is_err());
        assert!(
            c.validate()
                .iter()
                .any(|i| i.error && i.message.contains("circulaire"))
        );
    }

    #[test]
    fn references() {
        let i = InputRef::parse("pad1:Guide+DPad_Right").unwrap();
        assert_eq!(i.controller, "pad1");
        assert_eq!(i.modifiers, vec!["Guide"]);
        assert_eq!(i.control, "DPad_Right");
        assert_eq!(i.to_string(), "pad1:Guide+DPad_Right");
        let i = InputRef::parse("RT").unwrap();
        assert_eq!(i.controller, ANY_CONTROLLER);
        let i = InputRef::parse("raw:key:0x120").unwrap();
        assert_eq!(
            (i.controller.as_str(), i.control.as_str()),
            ("any", "raw:key:0x120")
        );
        assert!(InputRef::parse("pad1:").is_none());
        assert_eq!(ChannelRef::parse("loco:a").unwrap().port, "A");
        assert!(ChannelRef::parse("loco").is_none());
    }

    #[test]
    fn aller_retour_toml() {
        let c = parse_creation(TRAIN).unwrap();
        let text = toml::to_string_pretty(&c).unwrap();
        let c2 = parse_creation(&text).unwrap();
        assert_eq!(
            c2.resolved_bindings("conduite").unwrap(),
            c.resolved_bindings("conduite").unwrap()
        );
    }

    #[test]
    fn mac() {
        assert!(valid_mac("44:16:22:FE:D8:D4"));
        assert!(!valid_mac("44:16:22:FE:D8"));
        assert!(!valid_mac("44:16:22:FE:D8:ZZ"));
    }
}
