//! `brickctl config`, `service`, `doctor`, `debug`, `setup`.

use crate::client;
use crate::cmd_controller;
use crate::cmd_creation;
use crate::cmd_hub;
use crate::cmd_map;
use crate::cmd_status;
use crate::ui;
use anyhow::{Context, Result, bail};
use brick_core::config::{self, paths};
use brick_core::controls;
use brick_core::ipc::{InputEvent, LinkState, WatchInputs, method};
use clap::Subcommand;
use std::path::Path;
use std::process::Command;

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Vérifie les réglages et la création.
    Check,
    /// Emplacements des fichiers.
    Path,
    /// Demande au démon de relire la configuration.
    Reload,
    /// Ouvre les réglages du démon (brickd.toml) dans $EDITOR.
    Edit,
}

#[derive(Subcommand)]
pub enum ServiceCmd {
    /// Installe le service systemd (utilisateur, droits D-Bus, unité). À lancer avec sudo.
    Install {
        /// Chemin du binaire brickd (par défaut : à côté de brickctl).
        #[arg(long)]
        brickd: Option<String>,
    },
    /// Désinstalle le service (garde la configuration). À lancer avec sudo.
    Uninstall,
    Enable,
    Disable,
    Start,
    Stop,
    Restart,
    Status,
    /// Journal du démon.
    Logs {
        /// Suivre en direct.
        #[arg(short, long)]
        follow: bool,
    },
}

#[derive(Subcommand)]
pub enum DebugCmd {
    /// Événements bruts des manettes (noms normalisés).
    Input,
    /// Annonces Bluetooth à proximité (pour identifier un hub inconnu).
    Adverts,
}

const UNIT: &str = include_str!("../../../packaging/brickd.service");
const SYSUSERS: &str = include_str!("../../../packaging/brickd.sysusers");
const DBUS: &str = include_str!("../../../packaging/brickd-dbus.conf");

fn sh(cmd: &str, args: &[&str]) -> Result<bool> {
    Ok(Command::new(cmd)
        .args(args)
        .status()
        .with_context(|| format!("lancement de {cmd}"))?
        .success())
}

fn systemctl(args: &[&str]) -> Result<()> {
    let mut a = vec![];
    let root = unsafe_is_root();
    if !root {
        a.push("systemctl");
    }
    a.extend_from_slice(args);
    let ok = if root {
        sh("systemctl", &a)?
    } else {
        sh("sudo", &a)?
    };
    if !ok {
        bail!("systemctl {} a échoué", args.join(" "));
    }
    Ok(())
}

fn unsafe_is_root() -> bool {
    std::fs::metadata("/proc/self")
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0)
        .unwrap_or(false)
}

pub fn config(creation: Option<String>, cmd: ConfigCmd) -> Result<()> {
    match cmd {
        ConfigCmd::Path => {
            println!("réglages   : {}", paths::settings_file().display());
            println!("créations  : {}", paths::creations_dir().display());
            println!("état       : {}", paths::state_file().display());
            println!("socket     : {}", paths::socket().display());
            Ok(())
        }
        ConfigCmd::Check => {
            match config::load_settings() {
                Ok(_) => ui::ok(format!("{} : correct", paths::settings_file().display())),
                Err(e) => ui::fail(e),
            }
            let name = match creation {
                Some(c) => Some(c),
                None => cmd_status::fetch().ok().and_then(|s| s.creation),
            };
            match name {
                Some(n) => cmd_creation::run(cmd_creation::CreationCmd::Check { name: Some(n) }),
                None => {
                    for n in config::list_creations() {
                        let _ = cmd_creation::run(cmd_creation::CreationCmd::Check { name: Some(n) });
                    }
                    Ok(())
                }
            }
        }
        ConfigCmd::Reload => {
            let _: serde_json::Value = client::call(method::RELOAD, ())?;
            ui::ok("configuration relue");
            Ok(())
        }
        ConfigCmd::Edit => {
            let path = paths::settings_file();
            if !path.exists() {
                let text = format!(
                    "# Réglages de brickd (voir `brickctl config path`)\n\n{}",
                    toml::to_string_pretty(&config::Settings::default())?
                );
                ui::info(format!(
                    "{} n'existe pas : valeurs par défaut proposées",
                    path.display()
                ));
                let tmp = std::env::temp_dir().join("brickd.toml");
                std::fs::write(&tmp, text)?;
                bail!(
                    "modèle écrit dans {} : le copier dans {} (avec sudo)",
                    tmp.display(),
                    path.display()
                );
            }
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .unwrap_or_else(|_| "nano".into());
            sh(&editor, &[&path.to_string_lossy()])?;
            match config::load_settings() {
                Ok(_) => {
                    let _: serde_json::Value = client::call(method::RELOAD, ())?;
                    ui::ok(
                        "réglages relus (la fréquence et l'adaptateur s'appliquent au prochain redémarrage)",
                    );
                }
                Err(e) => ui::fail(e),
            }
            Ok(())
        }
    }
}

pub fn service(cmd: ServiceCmd) -> Result<()> {
    match cmd {
        ServiceCmd::Install { brickd } => install(brickd),
        ServiceCmd::Uninstall => {
            if !unsafe_is_root() {
                bail!("à lancer avec sudo");
            }
            let _ = sh("systemctl", &["disable", "--now", "brickd"]);
            for f in [
                "/etc/systemd/system/brickd.service",
                "/etc/dbus-1/system.d/brickd.conf",
            ] {
                let _ = std::fs::remove_file(f);
            }
            let _ = sh("systemctl", &["daemon-reload"]);
            ui::ok("service désinstallé (configuration conservée dans /etc/brickd)");
            Ok(())
        }
        ServiceCmd::Enable => systemctl(&["enable", "--now", "brickd"]),
        ServiceCmd::Disable => systemctl(&["disable", "--now", "brickd"]),
        ServiceCmd::Start => systemctl(&["start", "brickd"]),
        ServiceCmd::Stop => systemctl(&["stop", "brickd"]),
        ServiceCmd::Restart => systemctl(&["restart", "brickd"]),
        ServiceCmd::Status => {
            sh("systemctl", &["status", "--no-pager", "brickd"])?;
            Ok(())
        }
        ServiceCmd::Logs { follow } => {
            let mut a = vec!["-u", "brickd", "--no-pager", "-n", "100"];
            if follow {
                a.push("-f");
            }
            sh("journalctl", &a)?;
            Ok(())
        }
    }
}

fn service_installed() -> bool {
    Path::new("/etc/systemd/system/brickd.service").exists()
        || Path::new("/usr/lib/systemd/system/brickd.service").exists()
}

fn install(brickd: Option<String>) -> Result<()> {
    if !unsafe_is_root() {
        bail!("à lancer avec sudo : sudo brickctl service install");
    }
    let bin = match brickd {
        Some(b) => b,
        None => {
            let me = std::env::current_exe()?;
            let cand = me.with_file_name("brickd");
            if !cand.exists() {
                bail!("brickd introuvable à côté de brickctl : préciser --brickd <chemin>");
            }
            cand.to_string_lossy().to_string()
        }
    };
    let unit = UNIT.replace("ExecStart=/usr/bin/brickd", &format!("ExecStart={bin}"));
    std::fs::create_dir_all("/usr/lib/sysusers.d")?;
    std::fs::write("/usr/lib/sysusers.d/brickd.conf", SYSUSERS)?;
    if !sh("systemd-sysusers", &["/usr/lib/sysusers.d/brickd.conf"])? {
        bail!("création de l'utilisateur brickd impossible");
    }
    std::fs::create_dir_all("/etc/dbus-1/system.d")?;
    std::fs::write("/etc/dbus-1/system.d/brickd.conf", DBUS)?;
    let _ = sh("systemctl", &["reload", "dbus"]);
    std::fs::write("/etc/systemd/system/brickd.service", unit)?;
    std::fs::create_dir_all(paths::creations_dir())?;
    sh("systemctl", &["daemon-reload"])?;
    ui::ok("service installé");
    if let Ok(user) = std::env::var("SUDO_USER")
        && sh("usermod", &["-aG", "brickd", &user])?
    {
        ui::ok(format!(
            "{user} ajouté au groupe brickd (se reconnecter pour en profiter)"
        ));
    }
    if ui::confirm("Démarrer brickd maintenant et à chaque démarrage ?", true)? {
        sh("systemctl", &["enable", "--now", "brickd"])?;
        ui::ok("brickd démarré");
    }
    Ok(())
}

fn check(ok: bool, good: &str, bad: &str) -> bool {
    if ok {
        ui::ok(good);
    } else {
        ui::fail(bad);
    }
    ok
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

pub fn doctor() -> Result<()> {
    ui::title("Système");
    let bt_active = Command::new("systemctl")
        .args(["is-active", "--quiet", "bluetooth"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    check(
        bt_active,
        "bluetooth.service actif",
        "bluetooth.service arrêté : sudo systemctl enable --now bluetooth",
    );
    let powered = Command::new("bluetoothctl")
        .arg("show")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("Powered: yes"))
        .unwrap_or(false);
    check(
        powered,
        "adaptateur Bluetooth allumé",
        "adaptateur Bluetooth éteint ou absent (bluetoothctl power on)",
    );
    let modules = read("/proc/modules").unwrap_or_default();
    if modules.contains("hid_xpadneo") {
        ui::ok("pilote xpadneo chargé (manettes Xbox)");
    } else {
        println!(
            "  {}",
            ui::dim(
                "pilote xpadneo absent : facultatif, le pilote du noyau suffit pour les manettes Xbox récentes"
            )
        );
    }
    if read("/sys/module/bluetooth/parameters/disable_ertm").as_deref() == Some("Y") {
        println!(
            "  {}",
            ui::dim("ERTM désactivé (utile seulement pour les anciennes manettes Xbox One)")
        );
    }
    check(
        service_installed(),
        "service brickd installé",
        "service brickd non installé : sudo brickctl service install",
    );

    ui::title("Démon");
    let st = match cmd_status::fetch() {
        Ok(s) => {
            ui::ok(format!(
                "brickd {} répond sur {}",
                s.version,
                paths::socket().display()
            ));
            s
        }
        Err(e) => {
            ui::fail(format!("{e:#}"));
            return Ok(());
        }
    };
    match (&st.creation, &st.creation_error) {
        (None, _) => ui::warn("aucune création active (`brickctl setup`)"),
        (Some(c), None) => ui::ok(format!("création « {c} » chargée")),
        (Some(c), Some(e)) => ui::fail(format!("création « {c} » : {e}")),
    }
    for i in &st.issues {
        if i.error {
            ui::fail(&i.message)
        } else {
            ui::warn(&i.message)
        }
    }

    ui::title("Hubs");
    if st.hubs.is_empty() {
        println!("  {}", ui::dim("aucun hub dans la création active"));
    }
    for h in &st.hubs {
        match h.state {
            LinkState::Connected => ui::ok(format!(
                "{} : connecté{}",
                h.name,
                h.battery.map(|b| format!(", batterie {b} %")).unwrap_or_default()
            )),
            LinkState::Searching => ui::warn(format!(
                "{} : pas d'annonce reçue. Allumer le hub ; s'il a un autre firmware (Pybricks…), il ne parle plus le protocole LEGO",
                h.name
            )),
            _ => ui::fail(format!(
                "{} : {}{}",
                h.name,
                h.state.label(),
                h.last_error
                    .as_ref()
                    .map(|e| format!(" ({e})"))
                    .unwrap_or_default()
            )),
        }
        if h.battery.is_some_and(|b| b < 20) {
            ui::warn(format!("{} : piles faibles", h.name));
        }
    }

    ui::title("Manettes");
    let pads = cmd_controller::list().unwrap_or_default();
    if pads.is_empty() {
        ui::warn("aucune manette appairée ni connectée (`brickctl controller add`)");
    }
    for g in &pads {
        let what = format!("{} {}", g.name, g.mac.clone().unwrap_or_default());
        match (g.connected, g.path.is_some()) {
            (true, true) => ui::ok(format!(
                "{what} : connectée ({})",
                g.path.clone().unwrap_or_default()
            )),
            (true, false) => ui::fail(format!(
                "{what} : connectée en Bluetooth mais absente de /dev/input (pilote HID du noyau ?)"
            )),
            (false, _) => println!(
                "  {}",
                ui::dim(format!(
                    "{what} : éteinte (appuyer sur le bouton central pour la connecter)"
                ))
            ),
        }
    }
    for c in &st.controllers {
        if !c.connected {
            ui::warn(format!("manette « {} » de la création non connectée", c.alias));
        }
    }
    Ok(())
}

pub fn debug(cmd: DebugCmd) -> Result<()> {
    match cmd {
        DebugCmd::Input => {
            println!("Événements des manettes (pilotage non suspendu). Ctrl-C pour quitter.");
            let mut c = client::connect()?;
            let _: serde_json::Value = c.stream(
                method::INPUT_WATCH,
                WatchInputs { exclusive: false },
                |e: InputEvent| {
                    println!(
                        "{:<6} {:<18} {:<14} {:+.3}  {}",
                        e.controller,
                        e.device,
                        e.control,
                        e.value,
                        ui::dim(controls::label(&e.control))
                    );
                    true
                },
            )?;
            Ok(())
        }
        DebugCmd::Adverts => {
            println!("Annonces Bluetooth reçues. Ctrl-C pour quitter.");
            let mut c = client::connect()?;
            let _: serde_json::Value = c.stream(method::DEBUG_ADVERTS, (), |line: String| {
                println!("{line}");
                true
            })?;
            Ok(())
        }
    }
}

pub fn setup() -> Result<()> {
    ui::title("Installation de brickd");
    if let Err(e) = cmd_status::fetch() {
        ui::fail(format!("{e:#}"));
        println!("Installer et démarrer le service : sudo brickctl service install");
        return Ok(());
    }
    ui::ok("le démon répond");

    ui::title("1. Création");
    let all = config::list_creations();
    let cname = if all.is_empty() {
        cmd_creation::create_interactive(None)?
    } else {
        let mut opts = all.clone();
        opts.push("(nouvelle création)".into());
        let i = ui::pick_index("Création à configurer :", opts, 0)?;
        if i == all.len() {
            cmd_creation::create_interactive(None)?
        } else {
            all[i].clone()
        }
    };
    cmd_creation::activate(&cname)?;

    ui::title("2. Hubs");
    loop {
        let c = config::load_creation(&cname)?;
        if !c.hubs.is_empty() {
            println!(
                "  hubs : {}",
                c.hubs.keys().cloned().collect::<Vec<_>>().join(", ")
            );
            if !ui::confirm("Ajouter un autre hub ?", false)? {
                break;
            }
        }
        if cmd_hub::add(Some(cname.clone()), 10)?.is_empty() && !ui::confirm("Réessayer ?", true)? {
            break;
        }
    }

    ui::title("3. Manette");
    loop {
        let c = config::load_creation(&cname)?;
        if !c.controllers.is_empty() {
            println!(
                "  manettes : {}",
                c.controllers.keys().cloned().collect::<Vec<_>>().join(", ")
            );
            if !ui::confirm("Ajouter une autre manette ?", false)? {
                break;
            }
        }
        if cmd_controller::add(Some(cname.clone()))?.is_none() {
            break;
        }
    }

    ui::title("4. Mapping des touches");
    cmd_map::map(Some(cname.clone()), cmd_map::MapArgs::default())?;

    ui::title("5. Démarrage automatique");
    let enabled = Command::new("systemctl")
        .args(["is-enabled", "--quiet", "brickd"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let dev = ["BRICKD_CONFIG_DIR", "BRICKD_STATE_DIR", "BRICKD_SOCKET"]
        .iter()
        .any(|v| std::env::var_os(v).is_some());
    if enabled {
        ui::ok("brickd démarre automatiquement au boot");
    } else if dev {
        // Configuration de développement : le service système ne la lirait pas.
        ui::warn(
            "configuration hors des chemins système (variables BRICKD_*) : démarrage automatique non proposé",
        );
    } else if !service_installed() {
        ui::warn("le service brickd n'est pas installé. Pour le démarrage automatique :");
        println!("    sudo brickctl service install && sudo brickctl service enable");
    } else if ui::confirm("Démarrer brickd automatiquement au boot ?", true)? {
        systemctl(&["enable", "brickd"])?;
    }
    ui::ok(format!(
        "terminé : « {cname} » est prête. `brickctl status` pour vérifier, `brickctl monitor` pour voir en direct."
    ));
    Ok(())
}
