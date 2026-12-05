//! `brickctl hub …`

use crate::client;
use crate::cmd_creation;
use crate::cmd_status;
use crate::doc::Doc;
use crate::ui;
use crate::ui::Paint;
use anyhow::{Result, anyhow, bail};
use brick_core::catalog::{self, ChannelKind, HUBS, HubKind, SupportLevel, Transport};
use brick_core::config::{ChannelConfig, ChannelRef, HubConfig};
use brick_core::ipc::{HubRename, HubStatus, HubTarget, HubTest, ScanParams, ScannedHub, method};
use clap::Subcommand;
use std::collections::BTreeMap;

#[derive(Subcommand)]
pub enum HubCmd {
    /// Cherche les hubs allumés à proximité.
    Scan {
        #[arg(short, long, default_value_t = 10)]
        seconds: u64,
    },
    /// Assistant : ajoute un ou plusieurs hubs à la création.
    Add {
        /// Durée du scan (secondes).
        #[arg(short, long, default_value_t = 10)]
        seconds: u64,
    },
    /// Hubs de la création.
    List,
    /// Fait clignoter la LED d'un hub et liste ce qui est branché.
    Identify { hub: String },
    /// Change le nom annoncé par le hub (visible au scan).
    Rename { hub: String, new_name: String },
    /// Fait tourner un port (ou tous) pour vérifier le câblage.
    Test {
        hub: String,
        port: Option<String>,
        /// Puissance (%), négative pour l'autre sens.
        #[arg(short, long, default_value_t = 40.0, allow_hyphen_values = true)]
        value: f32,
        /// Durée (ms).
        #[arg(short, long, default_value_t = 1000)]
        ms: u64,
    },
    /// Éteint un hub.
    Off { hub: String },
    /// Retire un hub de la création.
    Rm { hub: String },
    /// Règle un servo (direction) : débattement et centre, avec essais.
    Servo { hub: String, port: String },
    /// Modèles de hubs connus et niveau de support.
    Types,
    /// Firmware des hubs LEGO.
    #[command(subcommand)]
    Firmware(FirmwareCmd),
}

#[derive(Subcommand)]
pub enum FirmwareCmd {
    /// Version du firmware d'un hub (nom ou adresse ; « boot » : hub en mode mise à jour).
    Info { hub: String },
    /// Écrit un firmware (fichier fourni) sur un hub en mode mise à jour.
    Flash {
        file: std::path::PathBuf,
        #[arg(long)]
        hub: Option<String>,
    },
}

fn support_label(s: SupportLevel) -> String {
    support_label_padded(s, 0)
}

/// Libellé coloré, complété à `width` caractères avant coloration.
fn support_label_padded(s: SupportLevel, width: usize) -> String {
    let t = format!("{:<width$}", s.label());
    match s {
        SupportLevel::Reference | SupportLevel::Supported => t.green().to_string(),
        SupportLevel::Experimental => t.yellow().to_string(),
        SupportLevel::Planned => t.dark_grey().to_string(),
    }
}

fn describe(h: &ScannedHub) -> String {
    let kind = match (h.kind, h.bootloader) {
        (_, true) => "hub LEGO en mode mise à jour".to_string(),
        (Some(HubKind::Pybricks), _) => match h.hardware {
            Some(hw) => format!("{} sous Pybricks", hw.info().label),
            None => "hub sous Pybricks".to_string(),
        },
        (Some(k), _) => k.to_string(),
        (None, _) => "hub LEGO (modèle inconnu)".to_string(),
    };
    let mut s = format!(
        "{:<30} {:<16} {}  {}",
        kind,
        h.name.clone().unwrap_or_default(),
        h.address,
        ui::signal(h.rssi)
    );
    if let Some(sup) = h.support
        && sup != SupportLevel::Reference
    {
        s.push_str(&format!("  [{}]", support_label(sup)));
    }
    if let Some(k) = &h.known_as {
        s.push_str(&ui::dim(format!("  (déjà déclaré : {k})")));
    }
    s
}

/// Scan avec affichage au fil de l'eau. Renvoie les hubs trouvés.
pub fn scan(seconds: u64) -> Result<Vec<ScannedHub>> {
    ui::info(format!(
        "recherche pendant {seconds} s : allumer les hubs (bouton vert)…"
    ));
    let mut found: BTreeMap<String, ScannedHub> = BTreeMap::new();
    let mut c = client::connect()?;
    let _: serde_json::Value = c.stream(method::HUB_SCAN, ScanParams { seconds }, |h: ScannedHub| {
        if !found.contains_key(&h.address) {
            println!("  {}", describe(&h));
        }
        found.insert(h.address.clone(), h);
        true
    })?;
    if found.is_empty() {
        ui::warn(
            "aucun hub trouvé. Vérifier qu'il est allumé (LED clignotante) et à moins de quelques mètres.",
        );
    }
    Ok(found.into_values().collect())
}

fn default_hub_name(kind: HubKind, taken: &[String]) -> String {
    let base = match kind {
        HubKind::LegoCity => "city",
        HubKind::LegoTechnic => "technic",
        HubKind::LegoMove => "move",
        HubKind::LegoDuploTrain => "duplo",
        _ => "hub",
    };
    if !taken.iter().any(|t| t == base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base}{i}"))
        .find(|n| !taken.contains(n))
        .unwrap()
}

fn device_slug(io_type: u16) -> Option<String> {
    Some(
        match io_type {
            0x0002 => "train-motor-88011",
            0x0008 => "lights-88005",
            0x0001 => "simple-motor",
            0x002E => "technic-l-88013",
            0x002F => "technic-xl-88014",
            0x0026 => "boost-motor-88008",
            _ => return None,
        }
        .to_string(),
    )
}

const LED_CHOICES: &[(&str, &str)] = &[
    ("bleu", "blue"),
    ("vert", "green"),
    ("rouge", "red"),
    ("jaune", "yellow"),
    ("orange", "orange"),
    ("violet", "purple"),
    ("rose", "pink"),
    ("cyan", "cyan"),
    ("blanc", "white"),
];

pub fn add(creation: Option<String>, seconds: u64) -> Result<Vec<String>> {
    let cname = cmd_creation::resolve(creation)?;
    let mut doc = Doc::load(&cname)?;
    let existing = doc.creation()?;
    ui::title(format!("Ajout de hubs à « {cname} »"));

    let found = loop {
        let found: Vec<ScannedHub> = scan(seconds)?
            .into_iter()
            .filter(|h| h.kind.is_some_and(|k| !k.is_controller()) && !h.bootloader)
            .collect();
        if !found.is_empty() {
            break found;
        }
        if !ui::confirm("Relancer la recherche ?", true)? {
            return Ok(vec![]);
        }
    };
    let known: Vec<String> = existing.hubs.values().filter_map(|h| h.address.clone()).collect();
    let candidates: Vec<ScannedHub> = found
        .into_iter()
        .filter(|h| !known.iter().any(|k| k.eq_ignore_ascii_case(&h.address)))
        .collect();
    if candidates.is_empty() {
        ui::info("tous les hubs trouvés sont déjà dans la création");
        return Ok(vec![]);
    }
    let labels: Vec<String> = candidates.iter().map(describe).collect();
    let default: Vec<usize> = if candidates.len() == 1 { vec![0] } else { vec![] };
    let chosen = ui::pick_many("Hub(s) à ajouter :", labels, &default)?;
    if chosen.is_empty() {
        return Ok(vec![]);
    }

    let mut taken: Vec<String> = existing.hubs.keys().cloned().collect();
    let mut added = vec![];
    for i in chosen {
        let h = &candidates[i];
        let kind = h.kind.unwrap();
        let info = kind.info();
        if kind == HubKind::Pybricks
            && let Some(hw) = h.hardware
        {
            ui::warn(format!(
                "ce {} est sous Pybricks. Pour le pilote de référence, remettre le firmware LEGO \
                 (application LEGO Powered Up). Sinon, il faut y téléverser packaging/pybricks/brickd_hub.py",
                hw.info().label
            ));
            if !ui::confirm("Continuer avec le pilote Pybricks (expérimental) ?", false)? {
                continue;
            }
        }
        println!();
        ui::info(format!("{} {} : connexion…", info.label, h.address));
        if info.support == SupportLevel::Experimental {
            ui::warn(format!(
                "le pilote {} est expérimental (jamais vérifié sur ce matériel) : signaler tout problème",
                info.label
            ));
        }
        let st: HubStatus = match client::call(
            method::HUB_IDENTIFY,
            HubTarget {
                address: h.address.clone(),
                kind: Some(kind),
            },
        ) {
            Ok(s) => s,
            Err(e) => {
                ui::fail(format!("{e:#}"));
                continue;
            }
        };
        if info.led_port.is_some() && !ui::confirm("La LED du hub clignote en rouge. C'est bien lui ?", true)?
        {
            release(&h.address);
            continue;
        }
        let name = ui::name("Nom pour ce hub :", &default_hub_name(kind, &taken), &taken)?;
        let led = if info.led_port.is_some() {
            let labels: Vec<&str> = LED_CHOICES.iter().map(|(fr, _)| *fr).collect();
            let idx = ui::pick_index("Couleur de la LED :", labels, 0)?;
            Some(LED_CHOICES[idx].1.to_string())
        } else {
            None
        };

        let mut channels = BTreeMap::new();
        let detected: BTreeMap<String, u16> =
            st.devices.iter().map(|d| (d.port.clone(), d.io_type)).collect();
        for port in info.ports {
            let io = detected.get(port.name).copied();
            let mut opts: Vec<(ChannelKind, &str)> =
                vec![(ChannelKind::Motor, "moteur"), (ChannelKind::Light, "lumière")];
            let encoder = port.encoder && io.is_none_or(catalog::lwp3_io_has_encoder);
            if encoder {
                opts.push((ChannelKind::Servo, "servo (angle, pour la direction)"));
                opts.push((ChannelKind::Stepper, "pas à pas"));
            }
            let suggestion = io.and_then(catalog::lwp3_io_channel_kind);
            let mut labels: Vec<String> = opts.iter().map(|(_, l)| l.to_string()).collect();
            labels.push("rien".into());
            let start = match suggestion {
                Some(k) => opts.iter().position(|(o, _)| *o == k).unwrap_or(0),
                None => labels.len() - 1,
            };
            let what = match io {
                Some(t) => format!(
                    "Port {} ({} détecté) :",
                    port.name,
                    catalog::lwp3_io_name(t)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{t:#06x}"))
                ),
                None => format!("Port {} (rien de détecté) :", port.name),
            };
            let idx = ui::pick_index(&what, labels, start)?;
            if idx < opts.len() {
                channels.insert(
                    port.name.to_string(),
                    ChannelConfig {
                        kind: opts[idx].0,
                        device: io.and_then(device_slug),
                        ..Default::default()
                    },
                );
            }
        }

        // Test des ports et sens de rotation.
        if !channels.is_empty()
            && ui::confirm("Tester les ports maintenant (les moteurs vont tourner) ?", true)?
        {
            for (port, ch) in channels.iter_mut() {
                let value = match ch.kind {
                    ChannelKind::Light => 100.0,
                    ChannelKind::Motor => 40.0,
                    _ => continue,
                };
                let _: serde_json::Value = client::call(
                    method::HUB_TEST,
                    HubTest {
                        address: h.address.clone(),
                        port: port.clone(),
                        value,
                        duration_ms: 1200,
                    },
                )?;
                if ch.kind == ChannelKind::Motor {
                    std::thread::sleep(std::time::Duration::from_millis(1200));
                    if !ui::confirm(
                        &format!("Port {port} : le moteur a-t-il tourné dans le sens « avant » ?"),
                        true,
                    )? {
                        ch.invert = true;
                        ui::info(format!("port {port} : sens inversé"));
                    }
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(1200));
                }
            }
        }

        if kind.is_lwp3()
            && name.len() <= brick_core::lwp3::MAX_NAME_LEN
            && name.is_ascii()
            && ui::confirm(
                &format!("Écrire le nom « {name} » dans le hub (visible au scan) ?"),
                true,
            )?
        {
            match client::call::<_, serde_json::Value>(
                method::HUB_RENAME,
                HubRename {
                    address: h.address.clone(),
                    name: name.clone(),
                },
            ) {
                Ok(_) => ui::ok("nom écrit dans le hub"),
                Err(e) => ui::warn(format!("renommage impossible : {e:#}")),
            }
        }

        let hub = HubConfig {
            kind,
            address: Some(h.address.clone()),
            channel: None,
            led,
            channels,
        };
        doc.set_hub(&name, &hub)?;
        release(&h.address);
        taken.push(name.clone());
        added.push(name.clone());
        ui::ok(format!("hub « {name} » ajouté"));
    }
    if !added.is_empty() {
        cmd_creation::print_issues(&doc.save()?);
        ui::ok(format!("création « {cname} » enregistrée"));
    }
    Ok(added)
}

fn release(address: &str) {
    let _ = client::call::<_, serde_json::Value>(
        method::HUB_RELEASE,
        HubTarget {
            address: address.to_string(),
            kind: None,
        },
    );
}

/// Adresse et type d'un hub désigné par son nom (création) ou son adresse.
fn target(creation: Option<String>, hub: &str) -> Result<HubTarget> {
    if brick_core::config::valid_mac(hub) {
        return Ok(HubTarget {
            address: hub.to_uppercase(),
            kind: None,
        });
    }
    let c = brick_core::config::load_creation(&cmd_creation::resolve(creation)?)?;
    let h = c
        .hubs
        .get(hub)
        .ok_or_else(|| anyhow!("hub « {hub} » inconnu dans « {} »", c.name))?;
    Ok(HubTarget {
        address: h
            .address
            .clone()
            .ok_or_else(|| anyhow!("hub « {hub} » sans adresse"))?,
        kind: Some(h.kind),
    })
}

pub fn run(creation: Option<String>, cmd: HubCmd) -> Result<()> {
    match cmd {
        HubCmd::Scan { seconds } => scan(seconds).map(|_| ()),
        HubCmd::Add { seconds } => add(creation, seconds).map(|_| ()),
        HubCmd::List => {
            let cname = cmd_creation::resolve(creation)?;
            let c = brick_core::config::load_creation(&cname)?;
            let live: BTreeMap<String, HubStatus> = cmd_status::fetch()
                .ok()
                .filter(|s| s.creation.as_deref() == Some(cname.as_str()))
                .map(|s| s.hubs.into_iter().map(|h| (h.name.clone(), h)).collect())
                .unwrap_or_default();
            if c.hubs.is_empty() {
                ui::info("aucun hub (`brickctl hub add`)");
            }
            for (n, h) in &c.hubs {
                let state = live
                    .get(n)
                    .map(|s| s.state.label().to_string())
                    .unwrap_or_else(|| "-".into());
                println!(
                    "{n:<12} {:<28} {:<17} {state}",
                    h.kind.to_string(),
                    h.address.clone().unwrap_or_default()
                );
                for (p, ch) in &h.channels {
                    let mut s = format!("    {p} : {}", ch.kind.label());
                    if ch.invert {
                        s.push_str(" (inversé)");
                    }
                    if let Some(d) = &ch.device {
                        s.push_str(&ui::dim(format!("  {d}")));
                    }
                    println!("{s}");
                }
            }
            Ok(())
        }
        HubCmd::Identify { hub } => {
            let t = target(creation, &hub)?;
            let st: HubStatus = client::call(method::HUB_IDENTIFY, t.clone())?;
            ui::ok(format!("{} connecté, la LED clignote", st.kind));
            if let Some(b) = st.battery {
                println!("  batterie : {b} %");
            }
            if st.devices.is_empty() {
                println!("  aucun appareil détecté sur les ports");
            }
            for d in &st.devices {
                println!("  port {} : {}", d.port, d.label);
            }
            release(&t.address);
            Ok(())
        }
        HubCmd::Rename { hub, new_name } => {
            if new_name.len() > brick_core::lwp3::MAX_NAME_LEN || !new_name.is_ascii() {
                bail!("{} caractères ASCII au plus", brick_core::lwp3::MAX_NAME_LEN);
            }
            let t = target(creation, &hub)?;
            let _: serde_json::Value = client::call(
                method::HUB_RENAME,
                HubRename {
                    address: t.address.clone(),
                    name: new_name.clone(),
                },
            )?;
            ui::ok(format!("le hub s'annonce désormais sous le nom « {new_name} »"));
            Ok(())
        }
        HubCmd::Test { hub, port, value, ms } => {
            let t = target(creation.clone(), &hub)?;
            let ports: Vec<String> = match port {
                Some(p) => vec![p.to_uppercase()],
                None => {
                    let kind = t.kind.ok_or_else(|| anyhow!("préciser le port"))?;
                    kind.info().ports.iter().map(|p| p.name.to_string()).collect()
                }
            };
            for p in ports {
                ui::info(format!("port {p} : {value} % pendant {ms} ms"));
                let _: serde_json::Value = client::call(
                    method::HUB_TEST,
                    HubTest {
                        address: t.address.clone(),
                        port: p,
                        value,
                        duration_ms: ms,
                    },
                )?;
                std::thread::sleep(std::time::Duration::from_millis(ms + 200));
            }
            Ok(())
        }
        HubCmd::Off { hub } => {
            let t = target(creation, &hub)?;
            let _: serde_json::Value = client::call(method::HUB_OFF, t)?;
            ui::ok("hub éteint");
            Ok(())
        }
        HubCmd::Rm { hub } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut doc = Doc::load(&cname)?;
            let c = doc.creation()?;
            if !c.hubs.contains_key(&hub) {
                bail!("hub « {hub} » inconnu");
            }
            let mut uses = vec![];
            for (pname, p) in &c.profiles {
                for (i, b) in p.bindings.iter().enumerate() {
                    if b.target
                        .list()
                        .iter()
                        .filter_map(|t| ChannelRef::parse(t))
                        .any(|t| t.hub == hub)
                    {
                        uses.push((pname.clone(), i));
                    }
                }
            }
            if !uses.is_empty()
                && !ui::confirm(
                    &format!(
                        "{} association(s) pilotent ce hub : elles seront supprimées aussi. Continuer ?",
                        uses.len()
                    ),
                    true,
                )?
            {
                return Ok(());
            }
            for (p, i) in uses.into_iter().rev() {
                doc.remove_binding(&p, i)?;
            }
            doc.remove_hub(&hub);
            cmd_creation::print_issues(&doc.save()?);
            ui::ok(format!("hub « {hub} » retiré"));
            Ok(())
        }
        HubCmd::Servo { hub, port } => servo(creation, &hub, &port),
        HubCmd::Types => {
            println!(
                "{:<24} {:<14} {:<14} {:<10} ports",
                "type (config)", "modèle", "support", "liaison"
            );
            for h in HUBS {
                println!(
                    "{:<24} {:<14} {} {:<10} {}",
                    h.kind.config_name(),
                    h.model,
                    support_label_padded(h.support, 14),
                    match h.transport {
                        Transport::Gatt => "BLE",
                        Transport::Advertising => "annonces",
                    },
                    h.ports.iter().map(|p| p.name).collect::<Vec<_>>().join(" ")
                );
            }
            println!(
                "\n{}",
                ui::dim(
                    "référence : testé sur le matériel à chaque version ; expérimental : écrit d'après la documentation du protocole"
                )
            );
            Ok(())
        }
        HubCmd::Firmware(f) => firmware(creation, f),
    }
}

fn wait_connected(hub: &str) -> bool {
    for _ in 0..60 {
        if let Ok(s) = cmd_status::fetch()
            && s.hubs
                .iter()
                .any(|h| h.name == hub && h.state == brick_core::ipc::LinkState::Connected)
        {
            // Laisse le temps à la calibration de la position absolue.
            std::thread::sleep(std::time::Duration::from_millis(800));
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    false
}

/// Assistant de réglage d'un servo.
fn servo(creation: Option<String>, hub: &str, port: &str) -> Result<()> {
    let cname = cmd_creation::resolve(creation)?;
    let active = cmd_status::fetch()?.creation;
    if active.as_deref() != Some(cname.as_str()) {
        bail!("« {cname} » doit être la création active pour les essais (`brickctl creation use {cname}`)");
    }
    let port = port.to_uppercase();
    let mut doc = Doc::load(&cname)?;
    let c = doc.creation()?;
    let h = c.hubs.get(hub).ok_or_else(|| anyhow!("hub « {hub} » inconnu"))?;
    let p = h
        .kind
        .port(&port)
        .ok_or_else(|| anyhow!("le port {port} n'existe pas sur ce hub"))?;
    if !p.encoder {
        bail!(
            "le port {port} d'un {} ne pilote pas de servo",
            h.kind.info().label
        );
    }
    let address = h.address.clone().unwrap_or_default();
    let ch = h.channels.get(&port).cloned().unwrap_or_default();
    ui::title(format!("Réglage du servo {hub}:{port}"));
    println!(
        "{}",
        ui::dim("Moteurs angulaires : le centre suit le repère du moteur (calibré à chaque connexion).")
    );
    let mut max: u16 = ui::number(
        "Débattement de chaque côté (degrés) :",
        ch.max_angle.unwrap_or(90),
    )?;
    let mut invert = ch.invert;
    let mut center = ch.center.unwrap_or(0);
    loop {
        doc.set_channel_field(hub, &port, "kind", Some("servo".into()))?;
        doc.set_channel_field(hub, &port, "max_angle", Some((max as i64).into()))?;
        doc.set_channel_field(
            hub,
            &port,
            "center",
            (center != 0).then(|| (center as i64).into()),
        )?;
        doc.set_channel_field(hub, &port, "invert", invert.then(|| true.into()))?;
        cmd_creation::print_issues(&doc.save()?);
        ui::info("reconnexion du hub avec ces réglages…");
        if !wait_connected(hub) {
            bail!("le hub « {hub} » ne se reconnecte pas");
        }
        // L'essai passe outre le mapping : on applique l'inversion ici.
        let sign = if invert { -1.0 } else { 1.0 };
        for (v, what) in [(-100.0, "gauche"), (100.0, "droite"), (0.0, "centre")] {
            ui::info(format!("position {what}"));
            let v = v * sign;
            let _: serde_json::Value = client::call(
                method::HUB_TEST,
                HubTest {
                    address: address.clone(),
                    port: port.clone(),
                    value: v,
                    duration_ms: 1500,
                },
            )?;
            std::thread::sleep(std::time::Duration::from_millis(1600));
        }
        let ok = ui::pick_index(
            "Résultat :",
            vec![
                "c'est bon",
                "le centre est décalé",
                "gauche et droite sont inversées",
                "le débattement est trop grand ou trop petit",
            ],
            0,
        )?;
        match ok {
            0 => break,
            1 => {
                let d: i32 = ui::number("Décalage du centre en degrés (négatif = vers la gauche) :", 0i32)?;
                center += d;
            }
            2 => invert = !invert,
            _ => max = ui::number("Débattement de chaque côté (degrés) :", max)?,
        }
    }
    ui::ok(format!("servo {hub}:{port} réglé (±{max}°, centre {center}°)"));
    Ok(())
}

fn firmware(creation: Option<String>, cmd: FirmwareCmd) -> Result<()> {
    use brick_core::ipc::{BootloaderInfo, BootloaderTarget, FirmwareFlash, FirmwareProgress};
    match cmd {
        FirmwareCmd::Info { hub } if hub == "boot" => {
            ui::info("hub éteint : maintenir son bouton jusqu'au clignotement violet…");
            let i: BootloaderInfo = client::call(method::HUB_FIRMWARE_INFO, BootloaderTarget::default())?;
            print_boot_info(&i);
            Ok(())
        }
        FirmwareCmd::Info { hub } => {
            let t = target(creation, &hub)?;
            let st: HubStatus = client::call(method::HUB_IDENTIFY, t.clone())?;
            match st.firmware {
                Some(v) => ui::ok(format!("{} : firmware {v}", st.kind)),
                None => ui::warn("ce hub n'indique pas sa version"),
            }
            release(&t.address);
            Ok(())
        }
        FirmwareCmd::Flash { file, hub } => {
            let data = std::fs::read(&file).map_err(|e| anyhow!("{} : {e}", file.display()))?;
            if data.starts_with(b"PK") {
                bail!(
                    "{} est une archive (firmware Pybricks) : elle doit être complétée avant écriture. \
                     Utiliser `pybricksdev flash {}`, ou fournir une image binaire complète (.bin)",
                    file.display(),
                    file.display()
                );
            }
            ui::title("Mise à jour du firmware (expérimental)");
            println!("Fichier : {} ({} octets)", file.display(), data.len());
            ui::info("hub éteint : maintenir son bouton jusqu'au clignotement violet (mode mise à jour)…");
            let i: BootloaderInfo = client::call(
                method::HUB_FIRMWARE_INFO,
                BootloaderTarget { address: hub.clone() },
            )?;
            print_boot_info(&i);
            let capacity = i.flash_end.saturating_sub(i.flash_start) as usize;
            if data.len() > capacity {
                bail!(
                    "l'image ({} octets) dépasse la mémoire du hub ({capacity} octets)",
                    data.len()
                );
            }
            ui::warn("brickd ne peut pas vérifier que l'image est prévue pour ce modèle de hub.");
            ui::warn(
                "Un firmware autre que LEGO rend le hub incompatible avec le protocole LEGO (et avec brickd, sauf pilote pybricks).",
            );
            let model = i
                .hub_label
                .clone()
                .unwrap_or_else(|| format!("type {:#04x}", i.hub_type));
            if !ui::confirm(&format!("Écrire ce fichier sur le {model} ?"), false)? {
                return Ok(());
            }
            let mut c = client::connect()?;
            let mut last_step = String::new();
            let _: serde_json::Value = c.stream(
                method::HUB_FIRMWARE_FLASH,
                FirmwareFlash {
                    address: i.address.clone(),
                    data,
                    hub_type: i.hub_type,
                },
                |p: FirmwareProgress| {
                    use std::io::Write;
                    if p.step != last_step {
                        if !last_step.is_empty() {
                            println!();
                        }
                        last_step = p.step.clone();
                    }
                    let n = (p.progress * 30.0) as usize;
                    print!(
                        "\r  {:<14} [{}{}] {:>3.0} %",
                        p.step,
                        "█".repeat(n),
                        " ".repeat(30 - n),
                        p.progress * 100.0
                    );
                    let _ = std::io::stdout().flush();
                    true
                },
            )?;
            println!();
            ui::ok("firmware écrit ; le hub redémarre");
            Ok(())
        }
    }
}

fn print_boot_info(i: &brick_core::ipc::BootloaderInfo) {
    println!(
        "  {} en mode mise à jour, adresse {}",
        i.hub_label
            .clone()
            .unwrap_or_else(|| format!("hub de type {:#04x}", i.hub_type)),
        i.address
    );
    println!(
        "  chargeur {} ; mémoire {:#010x}..{:#010x} ({} Kio)",
        i.version,
        i.flash_start,
        i.flash_end,
        i.flash_end.saturating_sub(i.flash_start) / 1024
    );
}
