//! Protocole entre `brickd` et `brickctl`.
//!
//! Socket Unix, un objet JSON par ligne.
//! - requête : `{"id": 1, "method": "status", "params": {…}}`
//! - réponse : `{"id": 1, "result": …}` ou `{"id": 1, "error": "…"}`
//! - flux (scan, entrées…) : zéro ou plusieurs `{"id": 1, "event": …}`
//!   puis une réponse finale. Le client ferme la connexion pour arrêter un
//!   flux sans fin.

use crate::catalog::{HubKind, SupportLevel};
use crate::config::{ControllerType, Issue};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Reply {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Value>,
}

/// Noms des méthodes.
pub mod method {
    /// → [`super::Status`]
    pub const STATUS: &str = "status";
    /// Relit la configuration et la création active.
    pub const RELOAD: &str = "reload";
    /// [`super::UseCreation`] : change de création active (`null` = aucune).
    pub const CREATION_USE: &str = "creation.use";
    /// [`super::SaveCreation`] : valide puis enregistre une création.
    pub const CREATION_SAVE: &str = "creation.save";
    /// [`super::Named`] : supprime une création.
    pub const CREATION_DELETE: &str = "creation.delete";
    /// [`super::Named`] : change de profil.
    pub const PROFILE_USE: &str = "profile.use";
    /// Flux de [`super::ScannedHub`]. Paramètres : [`super::ScanParams`].
    pub const HUB_SCAN: &str = "hub.scan";
    /// [`super::HubTarget`] → [`super::HubStatus`] : se connecte, fait clignoter la LED,
    /// liste les appareils branchés.
    pub const HUB_IDENTIFY: &str = "hub.identify";
    /// [`super::HubRename`] : change le nom annoncé par le hub.
    pub const HUB_RENAME: &str = "hub.rename";
    /// [`super::HubTest`] : applique une consigne pendant une durée.
    pub const HUB_TEST: &str = "hub.test";
    /// [`super::HubTarget`] : éteint le hub.
    pub const HUB_OFF: &str = "hub.off";
    /// [`super::HubTarget`] : libère la connexion ouverte par l'assistant.
    pub const HUB_RELEASE: &str = "hub.release";
    /// [`super::BootloaderTarget`] → [`super::BootloaderInfo`] : hub en mode mise à jour.
    pub const HUB_FIRMWARE_INFO: &str = "hub.firmware.info";
    /// [`super::FirmwareFlash`] : flux de [`super::FirmwareProgress`].
    pub const HUB_FIRMWARE_FLASH: &str = "hub.firmware.flash";
    /// → `Vec<`[`super::GamepadInfo`]`>` : manettes connectées et appairées.
    pub const CONTROLLER_LIST: &str = "controller.list";
    /// Flux de [`super::GamepadInfo`] : manettes Bluetooth en mode appairage.
    pub const CONTROLLER_SCAN: &str = "controller.scan";
    /// [`super::Mac`] : appaire, marque de confiance et connecte.
    pub const CONTROLLER_PAIR: &str = "controller.pair";
    /// [`super::Mac`] + timeout → [`super::GamepadInfo`] : connecte une manette déjà appairée.
    pub const CONTROLLER_CONNECT: &str = "controller.connect";
    /// [`super::Mac`] : supprime l'appairage.
    pub const CONTROLLER_FORGET: &str = "controller.forget";
    /// [`super::RumbleParams`] : fait vibrer une manette.
    pub const CONTROLLER_RUMBLE: &str = "controller.rumble";
    /// Flux de [`super::InputEvent`]. Paramètres : [`super::WatchInputs`].
    pub const INPUT_WATCH: &str = "input.watch";
    /// Flux de [`super::OutputsSnapshot`].
    pub const OUTPUT_WATCH: &str = "output.watch";
    /// Arrêt de tous les moteurs.
    pub const STOP_ALL: &str = "stop_all";
    /// [`super::Named`] : lance une séquence de la création active.
    pub const SEQUENCE_RUN: &str = "sequence.run";
    /// Arrête toutes les séquences.
    pub const SEQUENCE_STOP: &str = "sequence.stop";
    /// Flux de chaînes : annonces BLE brutes (aide au support de nouveaux hubs).
    pub const DEBUG_ADVERTS: &str = "debug.adverts";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UseCreation {
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveCreation {
    pub name: String,
    /// Contenu TOML complet.
    pub toml: String,
    /// Recharger si c'est la création active.
    #[serde(default = "yes")]
    pub reload: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScanParams {
    /// Durée du scan en secondes.
    pub seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubTarget {
    pub address: String,
    /// Type déclaré (sinon détecté au scan).
    #[serde(default)]
    pub kind: Option<HubKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubRename {
    pub address: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubTest {
    pub address: String,
    pub port: String,
    /// Consigne -100..100 (%).
    pub value: f32,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BootloaderTarget {
    /// Adresse du hub en mode mise à jour (sinon le premier trouvé).
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootloaderInfo {
    pub address: String,
    /// Version du chargeur d'amorçage.
    pub version: String,
    pub flash_start: u32,
    pub flash_end: u32,
    /// Identifiant du modèle (même valeur que le « system type » LWP3).
    pub hub_type: u8,
    pub hub_label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirmwareFlash {
    pub address: String,
    /// Image complète du firmware (envoyée par le client : le démon n'a pas
    /// accès aux dossiers personnels).
    pub data: Vec<u8>,
    /// Modèle attendu ; l'écriture est refusée si le hub ne correspond pas.
    pub hub_type: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirmwareProgress {
    pub step: String,
    /// 0.0..1.0
    pub progress: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mac {
    pub mac: String,
    #[serde(default)]
    pub timeout_s: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RumbleParams {
    /// Alias, adresse Bluetooth ou chemin /dev/input.
    pub controller: String,
    #[serde(default = "default_rumble_ms")]
    pub duration_ms: u64,
}

fn default_rumble_ms() -> u64 {
    300
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WatchInputs {
    /// Suspendre le pilotage des moteurs tant que le flux est ouvert
    /// (mode apprentissage : appuyer sur une touche ne doit rien faire bouger).
    #[serde(default)]
    pub exclusive: bool,
}

/// État de la liaison avec un hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkState {
    /// En attente de l'annonce du hub (hub éteint ou hors de portée).
    Searching,
    Connecting,
    Connected,
    /// Hub par advertising : pas de connexion, émission en cours.
    Broadcasting,
    Error,
}

impl LinkState {
    pub fn label(self) -> &'static str {
        match self {
            LinkState::Searching => tr!("recherche", "searching"),
            LinkState::Connecting => tr!("connexion…", "connecting…"),
            LinkState::Connected => tr!("connecté", "connected"),
            LinkState::Broadcasting => tr!("émission", "advertising"),
            LinkState::Error => tr!("erreur", "error"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortDevice {
    pub port: String,
    pub io_type: u16,
    pub label: String,
}

impl PortDevice {
    /// Libellé dans la langue de l'appelant (`label` est dans celle du démon).
    pub fn display_label(&self) -> String {
        crate::catalog::lwp3_io_name(self.io_type)
            .map(str::to_owned)
            .unwrap_or_else(|| self.label.clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubStatus {
    pub name: String,
    pub kind: HubKind,
    pub address: Option<String>,
    pub state: LinkState,
    pub battery: Option<u8>,
    pub rssi: Option<i16>,
    pub devices: Vec<PortDevice>,
    pub last_error: Option<String>,
    /// Version du firmware (hubs LWP3).
    #[serde(default)]
    pub firmware: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControllerStatus {
    pub alias: String,
    pub kind: ControllerType,
    pub connected: bool,
    pub device: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub creation: Option<String>,
    pub creation_error: Option<String>,
    pub profile: Option<String>,
    pub profiles: Vec<String>,
    pub paused: bool,
    pub hubs: Vec<HubStatus>,
    pub controllers: Vec<ControllerStatus>,
    /// Manettes connectées mais non déclarées dans la création.
    pub other_gamepads: Vec<String>,
    pub issues: Vec<Issue>,
    pub sequences: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScannedHub {
    pub address: String,
    pub name: Option<String>,
    pub kind: Option<HubKind>,
    pub support: Option<SupportLevel>,
    pub rssi: Option<i16>,
    /// Le hub est en mode bootloader (mise à jour du firmware).
    #[serde(default)]
    pub bootloader: bool,
    /// Nom du hub s'il est déjà déclaré dans la création active.
    pub known_as: Option<String>,
    /// Modèle physique (hub LEGO sous un autre firmware, ex. Pybricks).
    #[serde(default)]
    pub hardware: Option<HubKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GamepadInfo {
    pub name: String,
    pub mac: Option<String>,
    /// Appairée dans BlueZ.
    pub paired: bool,
    pub trusted: bool,
    /// Connectée en Bluetooth (ou présente en USB).
    pub connected: bool,
    /// Périphérique evdev, s'il existe.
    pub path: Option<String>,
    pub vendor: Option<u16>,
    pub product: Option<u16>,
    pub usb: bool,
    /// Alias dans la création active.
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputEvent {
    /// Alias dans la création active, sinon `_<n>`.
    pub controller: String,
    /// Adresse Bluetooth ou chemin du périphérique.
    pub device: String,
    pub control: String,
    pub value: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputsSnapshot {
    pub profile: Option<String>,
    pub paused: bool,
    /// `hub:port` → consigne.
    pub values: Vec<(String, f32)>,
    pub inputs: Vec<(String, f32)>,
}
