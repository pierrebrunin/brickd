//! `brickctl sequence` : suites d'étapes temporisées.

use crate::client;
use crate::cmd_creation;
use crate::doc::Doc;
use crate::ui;
use anyhow::{Result, anyhow, bail};
use brick_core::config::{Creation, Sequence, SequenceStep, Targets};
use brick_core::ipc::{Named, method};
use clap::Subcommand;

#[derive(Subcommand)]
pub enum SequenceCmd {
    List,
    /// Assistant de création d'une séquence.
    New {
        name: Option<String>,
    },
    /// Lance une séquence (création active).
    Run {
        name: String,
    },
    /// Arrête les séquences en cours.
    Stop,
    Rm {
        name: String,
    },
}

pub fn sequence(creation: Option<String>, cmd: SequenceCmd) -> Result<()> {
    match cmd {
        SequenceCmd::List => {
            let c = brick_core::config::load_creation(&cmd_creation::resolve(creation)?)?;
            if c.sequences.is_empty() {
                ui::info(tr!(
                    "aucune séquence (`brickctl sequence new`)",
                    "no sequence (`brickctl sequence new`)"
                ));
            }
            for (n, s) in &c.sequences {
                let total: u64 = s.steps.iter().map(|x| x.duration_ms).sum();
                println!(
                    "{}",
                    trf!(
                        "{n:<16} {} étape(s), {:.1} s{}",
                        "{n:<16} {} step(s), {:.1} s{}",
                        s.steps.len(),
                        total as f64 / 1000.0,
                        if s.repeat {
                            tr!(", en boucle", ", looping")
                        } else {
                            ""
                        }
                    )
                );
                for st in &s.steps {
                    println!(
                        "{}",
                        trf!(
                            "    {} → {} % pendant {} ms",
                            "    {} → {}% for {} ms",
                            st.target.list().join(", "),
                            st.value,
                            st.duration_ms
                        )
                    );
                }
            }
            Ok(())
        }
        SequenceCmd::New { name } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            let taken: Vec<String> = c.sequences.keys().cloned().collect();
            let name = match name {
                Some(n) => n,
                None => ui::name(tr!("Nom de la séquence :", "Sequence name:"), "", &taken)?,
            };
            let mut seq = Sequence {
                repeat: ui::confirm(tr!("Rejouer en boucle ?", "Repeat in a loop?"), false)?,
                steps: vec![],
            };
            loop {
                let t = pick_channels(&c, tr!("Canaux de l'étape :", "Channels of the step:"))?;
                let value = ui::percent(tr!("Valeur (%, 0 = arrêt) :", "Value (%, 0 = stop):"), 50.0, true)?;
                let ms: u64 = ui::number(tr!("Durée (ms) :", "Duration (ms):"), 1000u64)?;
                seq.steps.push(SequenceStep {
                    target: targets(t),
                    value,
                    duration_ms: ms,
                });
                if !ui::confirm(tr!("Ajouter une étape ?", "Add a step?"), true)? {
                    break;
                }
            }
            let t = toml_edit::ser::to_document(&seq)?.as_table().clone();
            let section = d.doc.entry("sequences").or_insert_with(|| {
                let mut t = toml_edit::Table::new();
                t.set_implicit(true);
                toml_edit::Item::Table(t)
            });
            section
                .as_table_mut()
                .ok_or_else(|| anyhow!("{}", tr!("`sequences` illisible", "`sequences` is unreadable")))?
                .insert(&name, toml_edit::Item::Table(t));
            cmd_creation::print_issues(&d.save()?);
            ui::ok(trf!(
                "séquence « {name} » créée ; l'associer à un bouton : `brickctl binding add`",
                "sequence “{name}” created; bind it to a button: `brickctl binding add`"
            ));
            Ok(())
        }
        SequenceCmd::Run { name } => {
            let _: serde_json::Value = client::call(method::SEQUENCE_RUN, Named { name: name.clone() })?;
            ui::ok(trf!("séquence « {name} » lancée", "sequence “{name}” started"));
            Ok(())
        }
        SequenceCmd::Stop => {
            let _: serde_json::Value = client::call(method::SEQUENCE_STOP, ())?;
            ui::ok(tr!("séquences arrêtées", "sequences stopped"));
            Ok(())
        }
        SequenceCmd::Rm { name } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            let uses = c
                .profiles
                .values()
                .flat_map(|p| &p.bindings)
                .filter(|b| b.sequence.as_deref() == Some(name.as_str()))
                .count();
            if uses > 0 {
                bail!(
                    "{}",
                    trf!(
                        "{uses} association(s) utilisent cette séquence : les supprimer d'abord",
                        "{uses} binding(s) use this sequence: delete them first"
                    )
                );
            }
            let removed = d
                .doc
                .get_mut("sequences")
                .and_then(|s| s.as_table_mut())
                .and_then(|t| t.remove(&name))
                .is_some();
            if !removed {
                bail!(
                    "{}",
                    trf!("séquence « {name} » introuvable", "sequence “{name}” not found")
                );
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(trf!("séquence « {name} » supprimée", "sequence “{name}” deleted"));
            Ok(())
        }
    }
}

/// Sorties de la création (`hub:port`, libellé).
fn channels(c: &Creation) -> Vec<(String, String)> {
    let mut v = vec![];
    for (h, hub) in &c.hubs {
        for (p, ch) in &hub.channels {
            v.push((
                format!("{h}:{p}"),
                format!("{h}:{p} ({})", ch.effective_role().label()),
            ));
        }
    }
    v
}

fn pick_channels(c: &Creation, msg: &str) -> Result<Vec<String>> {
    let ch = channels(c);
    if ch.is_empty() {
        bail!(
            "{}",
            tr!(
                "aucune sortie dans la création (`brickctl hub add`)",
                "no output in the creation (`brickctl hub add`)"
            )
        );
    }
    if ch.len() == 1 {
        ui::info(format!("{msg} {}", ch[0].0));
        return Ok(vec![ch[0].0.clone()]);
    }
    let labels: Vec<String> = ch.iter().map(|(_, l)| l.clone()).collect();
    loop {
        let sel = ui::pick_many(msg, labels.clone(), &[0])?;
        if !sel.is_empty() {
            return Ok(sel.into_iter().map(|i| ch[i].0.clone()).collect());
        }
        ui::warn(tr!("choisir au moins un canal", "choose at least one channel"));
    }
}

fn targets(v: Vec<String>) -> Targets {
    if v.len() == 1 {
        Targets::One(v.into_iter().next().unwrap())
    } else {
        Targets::Many(v)
    }
}
