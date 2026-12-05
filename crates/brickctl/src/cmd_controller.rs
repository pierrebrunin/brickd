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
            state.push(tr!("appairée", "paired").into());
        }
        if g.trusted {
            state.push(tr!("de confiance", "trusted").into());
        }
    }
    state.push(if g.connected {
        tr!("connectée", "connected").green().to_string()
    } else {
        tr!("éteinte", "off").yellow().to_string()
    });
    let mut s = format!(
        "{:<28} {:<17} {}",
        g.name,
        g.mac.clone().unwrap_or_default(),
        state.join(", ")
    );
    if let Some(a) = &g.alias {
        s.push_str(&ui::dim(trf!(
            "  (déjà déclarée : {a})",
            "  (already declared: {a})"
        )));
    }
    s
}

pub fn list() -> Result<Vec<GamepadInfo>> {
    client::call(method::CONTROLLER_LIST, ())
}

/// Appaire une nouvelle manette. Renvoie sa description une fois connectée.
pub fn pair() -> Result<GamepadInfo> {
    ui::info(tr!(
        "mettre la manette en mode appairage :",
        "put the controller in pairing mode:"
    ));
    println!(
        "{}",
        tr!(
            "    Xbox : maintenir le petit bouton d'appairage (sur la tranche) jusqu'au clignotement rapide",
            "    Xbox: hold the small pairing button (on the top edge) until it blinks fast"
        )
    );
    println!(
        "{}",
        tr!(
            "    PlayStation : maintenir Share + PS ; Switch Pro : bouton sur la tranche",
            "    PlayStation: hold Share + PS; Switch Pro: button on the edge"
        )
    );
    ui::info(tr!("recherche (60 s au plus)…", "searching (60 s at most)…"));
    let mut found: BTreeMap<String, GamepadInfo> = BTreeMap::new();
    let mut c = client::connect()?;
    let start = std::time::Instant::now();
    let r: Result<serde_json::Value> = c.stream(method::CONTROLLER_SCAN, (), |g: GamepadInfo| {
        if g.paired && g.connected {
            return true;
        }
        let Some(mac) = g.mac.clone() else { return true };
        if !found.contains_key(&mac) {
            println!("{}", trf!("    trouvée : {} {}", "    found: {} {}", g.name, mac));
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
        0 => bail!(
            "{}",
            tr!(
                "aucune manette en mode appairage trouvée",
                "no controller in pairing mode found"
            )
        ),
        1 => list.into_iter().next().unwrap(),
        _ => {
            let labels: Vec<String> = list.iter().map(describe).collect();
            let i = ui::pick_index(tr!("Quelle manette ?", "Which controller?"), labels, 0)?;
            list.into_iter().nth(i).unwrap()
        }
    };
    let mac = g.mac.clone().unwrap();
    ui::info(trf!("appairage de {} ({mac})…", "pairing {} ({mac})…", g.name));
    let g: Option<GamepadInfo> = client::call(
        method::CONTROLLER_PAIR,
        Mac {
            mac: mac.clone(),
            timeout_s: None,
        },
    )?;
    let g = g.ok_or_else(|| {
        anyhow!(
            "{}",
            tr!(
                "manette introuvable après l'appairage",
                "controller not found after pairing"
            )
        )
    })?;
    ui::ok(trf!(
        "{} appairée et connectée",
        "{} paired and connected",
        g.name
    ));
    Ok(g)
}

/// Connecte une manette déjà appairée ; propose de refaire l'appairage si
/// elle ne répond pas.
fn connect(g: &GamepadInfo) -> Result<GamepadInfo> {
    if g.connected && g.path.is_some() {
        return Ok(g.clone());
    }
    let mac = g
        .mac
        .clone()
        .ok_or_else(|| anyhow!("{}", tr!("manette sans adresse", "controller without an address")))?;
    ui::info(tr!(
        "allumer la manette (bouton Xbox / PS / Home)…",
        "turn the controller on (Xbox / PS / Home button)…"
    ));
    match client::call::<_, Option<GamepadInfo>>(
        method::CONTROLLER_CONNECT,
        Mac {
            mac: mac.clone(),
            timeout_s: Some(25),
        },
    ) {
        Ok(Some(g)) => {
            ui::ok(trf!(
                "connectée ({})",
                "connected ({})",
                g.path.clone().unwrap_or_default()
            ));
            Ok(g)
        }
        Ok(None) => bail!("{}", tr!("manette introuvable", "controller not found")),
        Err(e) => {
            ui::fail(format!("{e:#}"));
            if !ui::confirm(
                tr!(
                    "Supprimer l'ancien appairage et en refaire un ?",
                    "Remove the old pairing and pair again?"
                ),
                true,
            )? {
                bail!("{}", tr!("manette non connectée", "controller not connected"));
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
    println!("{}", tr!("  Appuyer sur A pour vérifier…", "  Press A to check…"));
    for _ in 0..3 {
        match l.wait(Duration::from_secs(15), None) {
            Some(x) if x.control == "A" => {
                ui::ok(tr!("bouton A reçu", "button A received"));
                return Ok(());
            }
            Some(x) => println!(
                "{}",
                trf!(
                    "    reçu : {} (attendu : A)",
                    "    received: {} (expected: A)",
                    controls::label(&x.control)
                )
            ),
            None => break,
        }
    }
    ui::warn(tr!(
        "A non reçu : la correspondance des boutons sera réglée par le mode apprentissage (`brickctl map`)",
        "A not received: button mapping will be set in learning mode (`brickctl map`)"
    ));
    Ok(())
}

pub fn add(creation: Option<String>) -> Result<Option<String>> {
    let cname = cmd_creation::resolve(creation)?;
    let mut doc = Doc::load(&cname)?;
    let existing = doc.creation()?;
    ui::title(trf!(
        "Ajout d'une manette à « {cname} »",
        "Adding a controller to “{cname}”"
    ));

    let all: Vec<GamepadInfo> = list()?.into_iter().filter(|g| !is_remote(g)).collect();
    let mut labels: Vec<String> = all.iter().map(describe).collect();
    labels.push(
        tr!(
            "Appairer une nouvelle manette Bluetooth",
            "Pair a new Bluetooth controller"
        )
        .into(),
    );
    labels.push(
        tr!(
            "Télécommande LEGO Powered Up 88010",
            "LEGO Powered Up remote 88010"
        )
        .into(),
    );
    let start = all.iter().position(|g| g.alias.is_none()).unwrap_or(0);
    let i = ui::pick_index(tr!("Manette :", "Controller:"), labels, start)?;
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
        ui::info(trf!(
            "cette manette est déjà déclarée sous le nom « {a} »",
            "this controller is already declared as “{a}”"
        ));
        return Ok(Some(a.clone()));
    }
    let taken: Vec<String> = existing.controllers.keys().cloned().collect();
    let default = (1..)
        .map(|n| format!("pad{n}"))
        .find(|n| !taken.contains(n))
        .unwrap();
    let alias = ui::name(
        tr!("Nom pour cette manette :", "Name for this controller:"),
        &default,
        &taken,
    )?;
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
    ui::ok(trf!(
        "manette « {alias} » ajoutée à « {cname} »",
        "controller “{alias}” added to “{cname}”"
    ));
    Ok(Some(alias))
}

fn is_remote(g: &GamepadInfo) -> bool {
    g.vendor == Some(brick_core::lwp3::MANUFACTURER_ID)
}

/// Télécommande 88010 : pas d'appairage, brickd s'y connecte directement.
fn add_remote(mut doc: Doc, existing: &brick_core::config::Creation) -> Result<Option<String>> {
    ui::info(tr!(
        "allumer la télécommande (bouton vert) : sa LED clignote…",
        "turn the remote on (green button): its LED blinks…"
    ));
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
                println!("{}", trf!("    trouvée : {m}", "    found: {m}"));
            }
            found.insert(m, g);
        }
        start.elapsed() < Duration::from_secs(if found.is_empty() { 30 } else { 4 })
    });
    let list: Vec<GamepadInfo> = found.into_values().collect();
    let g = match list.len() {
        0 => bail!(
            "{}",
            tr!(
                "aucune télécommande trouvée (allumée ? déjà connectée à un autre appareil ?)",
                "no remote found (turned on? already connected to another device?)"
            )
        ),
        1 => list.into_iter().next().unwrap(),
        _ => {
            let labels: Vec<String> = list.iter().map(|g| g.mac.clone().unwrap_or_default()).collect();
            let i = ui::pick_index(tr!("Quelle télécommande ?", "Which remote?"), labels, 0)?;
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
    let alias = ui::name(
        tr!("Nom pour cette télécommande :", "Name for this remote:"),
        &default,
        &taken,
    )?;
    doc.set_controller(
        &alias,
        &ControllerConfig {
            kind: ControllerType::LegoRemote,
            mac: g.mac.clone(),
            name: None,
        },
    )?;
    cmd_creation::print_issues(&doc.save()?);
    ui::ok(trf!(
        "télécommande « {alias} » ajoutée ; brickd s'y connecte (LED verte)",
        "remote “{alias}” added; brickd connects to it (green LED)"
    ));
    // Vérification : brickd doit maintenant recevoir ses touches.
    let l = Learner::start(true)?;
    println!(
        "{}",
        tr!(
            "  Appuyer sur « + » à gauche pour vérifier…",
            "  Press “+” on the left to check…"
        )
    );
    match l.wait(Duration::from_secs(30), Some(&alias)) {
        Some(x) => ui::ok(trf!("reçu : {}", "received: {}", controls::label(&x.control))),
        None => ui::warn(tr!(
            "rien reçu : vérifier `brickctl status` (connexion de la télécommande)",
            "nothing received: check `brickctl status` (remote connection)"
        )),
    }
    Ok(Some(alias))
}

pub fn run(creation: Option<String>, cmd: ControllerCmd) -> Result<()> {
    match cmd {
        ControllerCmd::List => {
            let l = list()?;
            if l.is_empty() {
                ui::info(tr!(
                    "aucune manette appairée ni connectée (`brickctl controller add`)",
                    "no paired or connected controller (`brickctl controller add`)"
                ));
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
            ui::ok(tr!("appairage supprimé", "pairing removed"));
            Ok(())
        }
        ControllerCmd::Test { alias } => {
            if let Some(a) = &alias {
                rumble(a);
            }
            let l = Learner::start(true)?;
            println!(
                "{}",
                tr!(
                    "Actionner les commandes (pilotage suspendu). Ctrl-C pour quitter.",
                    "Use the controls (control suspended). Ctrl-C to quit."
                )
            );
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
                bail!(
                    "{}",
                    trf!("manette « {alias} » inconnue", "unknown controller “{alias}”")
                );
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
                    &trf!(
                        "{} association(s) utilisent cette manette : les supprimer aussi ?",
                        "{} binding(s) use this controller: delete them too?",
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
            ui::ok(trf!(
                "manette « {alias} » retirée",
                "controller “{alias}” removed"
            ));
            Ok(())
        }
        ControllerCmd::Types => {
            println!(
                "{}",
                tr!(
                    "Manettes reconnues par le noyau (evdev), noms normalisés à la disposition Xbox :",
                    "Controllers recognised by the kernel (evdev), names normalised to the Xbox layout:"
                )
            );
            println!(
                "{}",
                trf!(
                    "  {} Xbox Series X|S / One en Bluetooth (référence : 44:16:22:FE:D8:D4)",
                    "  {} Xbox Series X|S / One over Bluetooth (reference: 44:16:22:FE:D8:D4)",
                    "●".green()
                )
            );
            println!(
                "{}",
                tr!(
                    "  ● Xbox en USB, Xbox 360 filaire (xpad), adaptateur sans fil (xone)",
                    "  ● Xbox over USB, wired Xbox 360 (xpad), wireless adapter (xone)"
                )
            );
            println!(
                "{}",
                tr!(
                    "  ● PlayStation DualShock 4, DualSense : A = croix, B = rond, X = carré, Y = triangle",
                    "  ● PlayStation DualShock 4, DualSense: A = cross, B = circle, X = square, Y = triangle"
                )
            );
            println!(
                "{}",
                tr!(
                    "  ● Nintendo Switch Pro, Joy-Con (hid-nintendo)",
                    "  ● Nintendo Switch Pro, Joy-Con (hid-nintendo)"
                )
            );
            println!(
                "{}",
                tr!(
                    "  ● 8BitDo, Stadia, manettes HID génériques",
                    "  ● 8BitDo, Stadia, generic HID gamepads"
                )
            );
            println!(
                "{}",
                tr!(
                    "  Toute autre manette : noms bruts (raw:…), le mode apprentissage fonctionne toujours.",
                    "  Any other controller: raw names (raw:…), learning mode always works."
                )
            );
            Ok(())
        }
    }
}
