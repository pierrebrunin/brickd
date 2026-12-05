//! Cœur de brickd : tout ce qui ne fait pas d'entrées/sorties.
//!
//! - [`catalog`] : modèles de hubs et de manettes connus, ports, niveau de support.
//! - [`config`] : fichiers de configuration (créations, profils, associations).
//! - [`controls`] : noms normalisés des boutons et axes.
//! - [`engine`] : moteur de mapping (entrées → consignes par canal).
//! - [`lwp3`] : codage/décodage du protocole LEGO Wireless Protocol 3.
//! - [`i18n`] : langue des messages (français / anglais).
//! - [`ipc`] : messages échangés entre `brickd` et `brickctl`.

#[macro_use]
pub mod i18n;
pub mod catalog;
pub mod config;
pub mod controls;
pub mod engine;
#[cfg(any(test, feature = "testing"))]
pub mod gamepads;
pub mod ipc;
pub mod lwp3;

/// Version commune du démon et de la CLI.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
