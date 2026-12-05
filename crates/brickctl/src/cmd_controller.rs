//! `brickctl controller …`

use crate::client;
use crate::cmd_creation;
use crate::doc::Doc;
use crate::learn::Learner;
use crate::ui;
use crate::ui::Paint;
use anyhow::{Result, anyhow, bail};
use brick_core::config::{ControllerConfig, ControllerType};
use brick_core::controls;
use brick_core::ipc::{GamepadInfo, Mac, RumbleParams, method};
use clap::Subcommand;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Subcommand)]
pub enum ControllerCmd {
    /// Manettes appairées au PC et manettes connectées.
    List,
    /// Assistant : ajoute une manette à la création (appairage si besoin).
    Add,
    /// Affiche en direct les commandes actionnées.
    Test { alias: Option<String> },
    /// Retire une manette de la création.
    Rm { alias: String },
    /// Appaire une nouvelle manette Bluetooth (sans l'ajouter à une création).
    Pair,
    /// Supprime l'appairage Bluetooth d'une manette.
    Forget { mac: String },
    /// Familles de manettes prises en charge.
    Types,
}

fn describe(g: &GamepadInfo) -> String {
    let mut state = vec![];
    if g.usb {
        state.push("USB".to_string());
    } else {
        if g.paired {
            state.push("appairée".into());
        }
        if g.trusted {
            state.push("de confiance".into());
        }
    }
    state.push(if g.connected {
        "connectée".green().to_string()
    } else {
        "éteinte".yellow().to_string()
    });
    let mut s = format!(
        "{:<28} {:<17} {}",
        g.name,
        g.mac.clone().unwrap_or_default(),
        state.join(", ")
    );
    if let Some(a) = &g.alias {
        s.push_str(&ui::dim(format!("  (déjà déclarée : {a})")));
    }
    s
}

pub fn list() -> Result<Vec<GamepadInfo>> {
    client::call(method::CONTROLLER_LIST, ())
}

/// Appaire une nouvelle manette. Renvoie sa description une fois connectée.
pub fn pair() -> Result<GamepadInfo> {
    ui::info("mettre la manette en mode appairage :");
    println!(
        "    Xbox : maintenir le petit bouton d'appairage (sur la tranche) jusqu'au clignotement rapide"
    );
    println!("    PlayStation : maintenir Share + PS ; Switch Pro : bouton sur la tranche");
    ui::info("recherche (60 s au plus)…");
    let mut found: BTreeMap<String, GamepadInfo> = BTreeMap::new();
    let mut c = client::connect()?;
    let start = std::time::Instant::now();
    let r: Result<serde_json::Value> = c.stream(method::CONTROLLER_SCAN, (), |g: GamepadInfo| {
        if g.paired && g.connected {
            return true;
        }
        let Some(mac) = g.mac.clone() else { return true };
        if !found.contains_key(&mac) {
            println!("    trouvée : {} {}", g.name, mac);
        }
        found.insert(mac, g);
        // On laisse quelques secondes pour voir d'autres manettes.
        found.is_empty() || start.elapsed() < Duration::from_secs(4)
    });
    if let Err(e) = r
        && found.is_empty()
    {
        return Err(e);
    }
    let list: Vec<GamepadInfo> = found.into_values().collect();
    let g = match list.len() {
        0 => bail!("aucune manette en mode appairage trouvée"),
        1 => list.into_iter().next().unwrap(),
        _ => {
            let labels: Vec<String> = list.iter().map(describe).collect();
            let i = ui::pick_index("Quelle manette ?", labels, 0)?;
            list.into_iter().nth(i).unwrap()
        }
    };
    let mac = g.mac.clone().unwrap();
    ui::info(format!("appairage de {} ({mac})…", g.name));
    let g: Option<GamepadInfo> = client::call(
        method::CONTROLLER_PAIR,
        Mac {
            mac: mac.clone(),
            timeout_s: None,
        },
    )?;
    let g = g.ok_or_else(|| anyhow!("manette introuvable après l'appairage"))?;
    ui::ok(format!("{} appairée et connectée", g.name));
    Ok(g)
}

/// Connecte une manette déjà appairée ; propose de refaire l'appairage si
/// elle ne répond pas.
fn connect(g: &GamepadInfo) -> Result<GamepadInfo> {
    if g.connected && g.path.is_some() {
        return Ok(g.clone());
    }
    let mac = g.mac.clone().ok_or_else(|| anyhow!("manette sans adresse"))?;
    ui::info("allumer la manette (bouton Xbox / PS / Home)…");
    match client::call::<_, Option<GamepadInfo>>(
        method::CONTROLLER_CONNECT,
        Mac {
            mac: mac.clone(),
            timeout_s: Some(25),
        },
    ) {
        Ok(Some(g)) => {
            ui::ok(format!("connectée ({})", g.path.clone().unwrap_or_default()));
            Ok(g)
        }
        Ok(None) => bail!("manette introuvable"),
        Err(e) => {
            ui::fail(format!("{e:#}"));
            if !ui::confirm("Supprimer l'ancien appairage et en refaire un ?", true)? {
                bail!("manette non connectée");
            }
            let _: serde_json::Value = client::call(method::CONTROLLER_FORGET, Mac { mac, timeout_s: None })?;
            pair()
        }
    }
}

fn rumble(who: &str) {
    let _ = client::call::<_, serde_json::Value>(
        method::CONTROLLER_RUMBLE,
        RumbleParams {
            controller: who.to_string(),
            duration_ms: 300,
        },
    );
}

/// Vérifie qu'on reçoit bien les appuis.
pub fn check_buttons(device: &str) -> Result<()> {
    rumble(device);
    let l = Learner::start(true)?;
    println!("  Appuyer sur A pour vérifier…");
    for _ in 0..3 {
        match l.wait(Duration::from_secs(15), None) {
            Some(x) if x.control == "A" => {
                ui::ok("bouton A reçu");
                return Ok(());
            }
            Some(x) => println!("    reçu : {} (attendu : A)", controls::label(&x.control)),
            None => break,
        }
    }
    ui::warn(
        "A non reçu : la correspondance des boutons sera réglée par le mode apprentissage (`brickctl map`)",
    );
    Ok(())
}

pub fn add(creation: Option<String>) -> Result<Option<String>> {
    let cname = cmd_creation::resolve(creation)?;
    let mut doc = Doc::load(&cname)?;
    let existing = doc.creation()?;
    ui::title(format!("Ajout d'une manette à « {cname} »"));

    let all: Vec<GamepadInfo> = list()?.into_iter().filter(|g| !is_remote(g)).collect();
    let mut labels: Vec<String> = all.iter().map(describe).collect();
    labels.push("Appairer une nouvelle manette Bluetooth".into());
    labels.push("Télécommande LEGO Powered Up 88010".into());
    let start = all.iter().position(|g| g.alias.is_none()).unwrap_or(0);
    let i = ui::pick_index("Manette :", labels, start)?;
    if i == all.len() + 1 {
        return add_remote(doc, &existing);
    }
    let g = if i == all.len() {
        pair()?
    } else {
        connect(&all[i])?
    };

    if let Some(a) = &g.alias
        && existing.controllers.contains_key(a)
    {
        ui::info(format!("cette manette est déjà déclarée sous le nom « {a} »"));
        return Ok(Some(a.clone()));
    }
    let taken: Vec<String> = existing.controllers.keys().cloned().collect();
    let default = (1..)
        .map(|n| format!("pad{n}"))
        .find(|n| !taken.contains(n))
        .unwrap();
    let alias = ui::name("Nom pour cette manette :", &default, &taken)?;
    if let Some(dev) = g.mac.clone().or(g.path.clone()) {
        check_buttons(&dev)?;
    }
    doc.set_controller(
        &alias,
        &ControllerConfig {
            kind: ControllerType::Gamepad,
            mac: g.mac.clone(),
            name: Some(g.name.clone()),
        },
    )?;
    cmd_creation::print_issues(&doc.save()?);
    ui::ok(format!("manette « {alias} » ajoutée à « {cname} »"));
    Ok(Some(alias))
}

fn is_remote(g: &GamepadInfo) -> bool {
    g.vendor == Some(brick_core::lwp3::MANUFACTURER_ID)
}

/// Télécommande 88010 : pas d'appairage, brickd s'y connecte directement.
fn add_remote(mut doc: Doc, existing: &brick_core::config::Creation) -> Result<Option<String>> {
    ui::info("allumer la télécommande (bouton vert) : sa LED clignote…");
    let mut found: BTreeMap<String, GamepadInfo> = BTreeMap::new();
    let known: Vec<String> = existing
        .controllers
        .values()
        .filter_map(|c| c.mac.clone())
        .collect();
    let mut c = client::connect()?;
    let start = std::time::Instant::now();
    let _: Result<serde_json::Value> = c.stream(method::CONTROLLER_SCAN, (), |g: GamepadInfo| {
        if is_remote(&g)
            && let Some(m) = g.mac.clone()
            && !known.iter().any(|k| k.eq_ignore_ascii_case(&m))
        {
            if !found.contains_key(&m) {
                println!("    trouvée : {m}");
            }
            found.insert(m, g);
        }
        start.elapsed() < Duration::from_secs(if found.is_empty() { 30 } else { 4 })
    });
    let list: Vec<GamepadInfo> = found.into_values().collect();
    let g = match list.len() {
        0 => bail!("aucune télécommande trouvée (allumée ? déjà connectée à un autre appareil ?)"),
        1 => list.into_iter().next().unwrap(),
        _ => {
            let labels: Vec<String> = list.iter().map(|g| g.mac.clone().unwrap_or_default()).collect();
            let i = ui::pick_index("Quelle télécommande ?", labels, 0)?;
            list.into_iter().nth(i).unwrap()
        }
    };
    let taken: Vec<String> = existing.controllers.keys().cloned().collect();
    let default = (1..)
        .map(|n| {
            format!(
                "telecommande{}",
                if n == 1 { String::new() } else { n.to_string() }
            )
        })
        .find(|n| !taken.contains(n))
        .unwrap();
    let alias = ui::name("Nom pour cette télécommande :", &default, &taken)?;
    doc.set_controller(
        &alias,
        &ControllerConfig {
            kind: ControllerType::LegoRemote,
            mac: g.mac.clone(),
            name: None,
        },
    )?;
    cmd_creation::print_issues(&doc.save()?);
    ui::ok(format!(
        "télécommande « {alias} » ajoutée ; brickd s'y connecte (LED verte)"
    ));
    // Vérification : brickd doit maintenant recevoir ses touches.
    let l = Learner::start(true)?;
    println!("  Appuyer sur « + » à gauche pour vérifier…");
    match l.wait(Duration::from_secs(30), Some(&alias)) {
        Some(x) => ui::ok(format!("reçu : {}", controls::label(&x.control))),
        None => ui::warn("rien reçu : vérifier `brickctl status` (connexion de la télécommande)"),
    }
    Ok(Some(alias))
}

pub fn run(creation: Option<String>, cmd: ControllerCmd) -> Result<()> {
    match cmd {
        ControllerCmd::List => {
            let l = list()?;
            if l.is_empty() {
                ui::info("aucune manette appairée ni connectée (`brickctl controller add`)");
            }
            for g in &l {
                println!("{}", describe(g));
            }
            Ok(())
        }
        ControllerCmd::Add => add(creation).map(|_| ()),
        ControllerCmd::Pair => pair().map(|_| ()),
        ControllerCmd::Forget { mac } => {
            let _: serde_json::Value = client::call(method::CONTROLLER_FORGET, Mac { mac, timeout_s: None })?;
            ui::ok("appairage supprimé");
            Ok(())
        }
        ControllerCmd::Test { alias } => {
            if let Some(a) = &alias {
                rumble(a);
            }
            let l = Learner::start(true)?;
            println!("Actionner les commandes (pilotage suspendu). Ctrl-C pour quitter.");
            loop {
                if let Some(x) = l.wait(Duration::from_secs(3600), alias.as_deref()) {
                    println!(
                        "  {:<8} {:<12} {:<30} {:+.2}",
                        x.controller,
                        x.control,
                        controls::label(&x.control),
                        x.value
                    );
                }
            }
        }
        ControllerCmd::Rm { alias } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut doc = Doc::load(&cname)?;
            let c = doc.creation()?;
            if !c.controllers.contains_key(&alias) {
                bail!("manette « {alias} » inconnue");
            }
            let prefix = format!("{alias}:");
            let mut uses = vec![];
            for (pname, p) in &c.profiles {
                for (i, b) in p.bindings.iter().enumerate() {
                    if b.input.starts_with(&prefix) {
                        uses.push((pname.clone(), i));
                    }
                }
            }
            if !uses.is_empty()
                && !ui::confirm(
                    &format!(
                        "{} association(s) utilisent cette manette : les supprimer aussi ?",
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
            let ps = c.profile_switch.clone();
            if ps.next.as_deref().is_some_and(|s| s.starts_with(&prefix))
                || ps.prev.as_deref().is_some_and(|s| s.starts_with(&prefix))
            {
                doc.doc.remove("profile_switch");
            }
            doc.remove_controller(&alias);
            cmd_creation::print_issues(&doc.save()?);
            ui::ok(format!("manette « {alias} » retirée"));
            Ok(())
        }
        ControllerCmd::Types => {
            println!("Manettes reconnues par le noyau (evdev), noms normalisés à la disposition Xbox :");
            println!(
                "  {} Xbox Series X|S / One en Bluetooth (référence : 44:16:22:FE:D8:D4)",
                "●".green()
            );
            println!("  ● Xbox en USB, Xbox 360 filaire (xpad), adaptateur sans fil (xone)");
            println!("  ● PlayStation DualShock 4, DualSense : A = croix, B = rond, X = carré, Y = triangle");
            println!("  ● Nintendo Switch Pro, Joy-Con (hid-nintendo)");
            println!("  ● 8BitDo, Stadia, manettes HID génériques");
            println!(
                "  Toute autre manette : noms bruts (raw:…), le mode apprentissage fonctionne toujours."
            );
            Ok(())
        }
    }
}
