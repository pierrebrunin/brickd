//! `brickctl status` et `brickctl monitor`.

use crate::client;
use crate::ui;
use crate::ui::Paint;
use anyhow::Result;
use brick_core::controls;
use brick_core::ipc::{InputEvent, OutputsSnapshot, Status, WatchInputs, method};
use std::collections::BTreeMap;
use std::io::Write;
use std::time::{Duration, Instant};

pub fn fetch() -> Result<Status> {
    client::call(method::STATUS, ())
}

pub fn status() -> Result<()> {
    let s = fetch()?;
    println!("brickd {} — {}", s.version, "en marche".green());
    match (&s.creation, &s.creation_error) {
        (None, _) => {
            ui::warn("aucune création active (`brickctl creation use <nom>` ou `brickctl setup`)");
        }
        (Some(c), Some(e)) => {
            ui::fail(format!("création « {c} » non chargée : {e}"));
        }
        (Some(c), None) => {
            println!(
                "Création : {}   Profil : {}{}",
                c.clone().bold(),
                s.profile.clone().unwrap_or_else(|| "-".into()).bold(),
                if s.profiles.len() > 1 {
                    ui::dim(format!("  (profils : {})", s.profiles.join(", ")))
                } else {
                    String::new()
                }
            );
        }
    }
    if s.paused {
        ui::warn("pilotage suspendu (un assistant est en cours)");
    }
    if !s.hubs.is_empty() {
        ui::title("Hubs");
        for h in &s.hubs {
            let state = match h.state {
                brick_core::ipc::LinkState::Connected => h.state.label().green().to_string(),
                brick_core::ipc::LinkState::Error => h.state.label().red().to_string(),
                _ => h.state.label().yellow().to_string(),
            };
            let mut batt = h.battery.map(|b| format!("batterie {b} %")).unwrap_or_default();
            if let Some(fw) = &h.firmware {
                batt.push_str(&ui::dim(format!("  firmware {fw}")));
            }
            println!(
                "  {:<12} {:<28} {:<17} {:<12} {} {}",
                h.name,
                h.kind.to_string(),
                h.address.clone().unwrap_or_default(),
                state,
                ui::signal(h.rssi),
                batt
            );
            for d in &h.devices {
                println!(
                    "  {:<12} {}",
                    "",
                    ui::dim(format!("port {} : {}", d.port, d.label))
                );
            }
            if let Some(e) = &h.last_error
                && h.state != brick_core::ipc::LinkState::Connected
            {
                println!("  {:<12} {}", "", ui::dim(format!("dernière erreur : {e}")));
            }
        }
    }
    if !s.controllers.is_empty() {
        ui::title("Manettes");
        for c in &s.controllers {
            let state = if c.connected {
                "connectée".green().to_string()
            } else {
                "absente".yellow().to_string()
            };
            println!(
                "  {:<12} {:<28} {}  {}",
                c.alias,
                c.name.clone().unwrap_or_default(),
                state,
                ui::dim(c.device.clone().unwrap_or_default())
            );
        }
    }
    if !s.other_gamepads.is_empty() {
        println!(
            "  {}",
            ui::dim(format!(
                "autres manettes connectées : {}",
                s.other_gamepads.join(", ")
            ))
        );
    }
    if !s.sequences.is_empty() {
        println!("Séquences en cours : {}", s.sequences.join(", "));
    }
    let warnings: Vec<_> = s.issues.iter().filter(|i| !i.error).collect();
    if !warnings.is_empty() {
        ui::title("Avertissements");
        for w in warnings {
            ui::warn(&w.message);
        }
    }
    Ok(())
}

pub fn monitor() -> Result<()> {
    let outputs = client::background::<_, OutputsSnapshot>(method::OUTPUT_WATCH, ())?;
    let inputs = client::background::<_, InputEvent>(method::INPUT_WATCH, WatchInputs { exclusive: false })?;
    let mut status = fetch()?;
    let mut last_status = Instant::now();
    let mut values: Vec<(String, f32)> = vec![];
    let mut profile = None;
    let mut paused = false;
    let mut input_state: BTreeMap<(String, String), f32> = BTreeMap::new();
    let mut stdout = std::io::stdout();
    println!("{}", ui::dim("Ctrl-C pour quitter"));
    loop {
        while let Ok(o) = outputs.rx.try_recv() {
            values = o.values;
            profile = o.profile;
            paused = o.paused;
        }
        while let Ok(e) = inputs.rx.try_recv() {
            let k = (e.controller, e.control);
            if e.value == 0.0 {
                input_state.remove(&k);
            } else {
                input_state.insert(k, e.value);
            }
        }
        if last_status.elapsed() > Duration::from_secs(1) {
            if let Ok(s) = fetch() {
                status = s;
            }
            last_status = Instant::now();
        }
        let mut out = String::new();
        out.push_str("\x1b[H\x1b[2J");
        out.push_str(&format!(
            "brickd — création {}  profil {}{}\n\n",
            status.creation.clone().unwrap_or_else(|| "-".into()).bold(),
            profile.clone().unwrap_or_else(|| "-".into()).bold(),
            if paused {
                "  (suspendu)".yellow().to_string()
            } else {
                String::new()
            }
        ));
        out.push_str(&"Hubs\n".bold().to_string());
        for h in &status.hubs {
            out.push_str(&format!(
                "  {:<12} {:<12} {} {}\n",
                h.name,
                h.state.label(),
                ui::signal(h.rssi),
                h.battery.map(|b| format!("{b} %")).unwrap_or_default()
            ));
        }
        out.push_str(&"\nSorties\n".bold().to_string());
        for (c, v) in &values {
            out.push_str(&format!("  {:<14} {} {:>5.0} %\n", c, ui::bar(*v, 30), v * 100.0));
        }
        out.push_str(&"\nEntrées\n".bold().to_string());
        if input_state.is_empty() {
            out.push_str(&format!("  {}\n", ui::dim("(aucune commande active)")));
        }
        for ((ctrl, control), v) in &input_state {
            out.push_str(&format!(
                "  {:<8} {:<28} {:>6.2}\n",
                ctrl,
                controls::label(control),
                v
            ));
        }
        out.push_str(&format!("\n{}\n", ui::dim("Ctrl-C pour quitter")));
        stdout.write_all(out.as_bytes())?;
        stdout.flush()?;
        std::thread::sleep(Duration::from_millis(100));
    }
}
