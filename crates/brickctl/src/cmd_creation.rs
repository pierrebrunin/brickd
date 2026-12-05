//! `brickctl creation …`

use crate::client;
use crate::cmd_status;
use crate::doc::Doc;
use crate::ui;
use anyhow::{Context, Result, anyhow, bail};
use brick_core::config::{self, Issue, paths};
use brick_core::ipc::{Named, Status, UseCreation, method};
use clap::Subcommand;
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum CreationCmd {
    /// Liste les créations.
    List,
    /// Crée une création vide.
    New { name: Option<String> },
    /// Active une création (pilotée par le démon).
    Use { name: String },
    /// Désactive la création active.
    None,
    /// Affiche une création.
    Show { name: Option<String> },
    /// Vérifie une création.
    Check { name: Option<String> },
    /// Ouvre une création dans $EDITOR, puis la valide.
    Edit { name: Option<String> },
    /// Supprime une création.
    Rm { name: String },
    /// Écrit une création dans un fichier (ou sur la sortie standard).
    Export {
        name: Option<String>,
        file: Option<PathBuf>,
    },
    /// Importe un fichier de création.
    Import {
        file: PathBuf,
        /// Nom de la création (par défaut : champ `name` du fichier).
        #[arg(long)]
        name: Option<String>,
    },
}

/// Création visée : celle donnée, sinon l'active, sinon on demande.
pub fn resolve(opt: Option<String>) -> Result<String> {
    if let Some(n) = opt {
        if !Doc::exists(&n) {
            bail!(
                "{}",
                trf!(
                    "création « {n} » introuvable (`brickctl creation list`)",
                    "creation “{n}” not found (`brickctl creation list`)"
                )
            );
        }
        return Ok(n);
    }
    if let Ok(s) = cmd_status::fetch()
        && let Some(c) = s.creation
    {
        return Ok(c);
    }
    let all = config::list_creations();
    match all.len() {
        0 => {
            ui::info(tr!(
                "aucune création pour l'instant : on en crée une",
                "no creation yet: let's create one"
            ));
            create_interactive(None)
        }
        1 => Ok(all[0].clone()),
        _ => ui::pick(tr!("Quelle création ?", "Which creation?"), all),
    }
}

/// Crée une création et propose de l'activer.
pub fn create_interactive(name: Option<String>) -> Result<String> {
    let existing = config::list_creations();
    let name = match name {
        Some(n) => {
            if !config::valid_name(&n) {
                bail!(
                    "{}",
                    tr!(
                        "nom invalide : lettres, chiffres, - et _",
                        "invalid name: letters, digits, - and _"
                    )
                );
            }
            if existing.contains(&n) {
                bail!(
                    "{}",
                    trf!("la création « {n} » existe déjà", "creation “{n}” already exists")
                );
            }
            n
        }
        None => ui::name(
            tr!(
                "Nom de la création (ex. train, camion) :",
                "Creation name (e.g. train, truck):"
            ),
            "",
            &existing,
        )?,
    };
    let description = ui::text(tr!("Description (facultatif) :", "Description (optional):"), "")?;
    let d = Doc::new(&name, &description);
    d.save()?;
    ui::ok(trf!("création « {name} » créée", "creation “{name}” created"));
    let active = cmd_status::fetch().ok().and_then(|s| s.creation);
    if active.is_none()
        || ui::confirm(
            &trf!("Piloter « {name} » maintenant ?", "Control “{name}” now?"),
            true,
        )?
    {
        activate(&name)?;
    }
    Ok(name)
}

pub fn activate(name: &str) -> Result<()> {
    let s: Status = client::call(
        method::CREATION_USE,
        UseCreation {
            name: Some(name.to_string()),
        },
    )?;
    match s.creation_error {
        Some(e) => ui::warn(trf!(
            "« {name} » activée mais non chargée : {e}",
            "“{name}” activated but not loaded: {e}"
        )),
        None => ui::ok(trf!(
            "« {name} » est la création active",
            "“{name}” is the active creation"
        )),
    }
    Ok(())
}

pub fn print_issues(issues: &[Issue]) {
    for i in issues {
        if i.error {
            ui::fail(&i.message);
        } else {
            ui::warn(&i.message);
        }
    }
}

pub fn run(cmd: CreationCmd) -> Result<()> {
    match cmd {
        CreationCmd::List => {
            let active = cmd_status::fetch().ok().and_then(|s| s.creation);
            let all = config::list_creations();
            if all.is_empty() {
                ui::info(tr!(
                    "aucune création (`brickctl creation new`)",
                    "no creation (`brickctl creation new`)"
                ));
            }
            for n in all {
                let mark = if active.as_deref() == Some(n.as_str()) {
                    "●"
                } else {
                    " "
                };
                let desc = config::load_creation(&n)
                    .map(|c| c.description)
                    .unwrap_or_else(|e| trf!("(illisible : {e})", "(unreadable: {e})"));
                println!("{mark} {n:<16} {}", ui::dim(desc));
            }
            Ok(())
        }
        CreationCmd::New { name } => create_interactive(name).map(|_| ()),
        CreationCmd::Use { name } => activate(&name),
        CreationCmd::None => {
            let _: Status = client::call(method::CREATION_USE, UseCreation { name: None })?;
            ui::ok(tr!(
                "plus aucune création active : les moteurs ne sont plus pilotés",
                "no active creation any more: motors are no longer controlled"
            ));
            Ok(())
        }
        CreationCmd::Show { name } => {
            let n = resolve(name)?;
            print!("{}", std::fs::read_to_string(paths::creation_file(&n))?);
            Ok(())
        }
        CreationCmd::Check { name } => {
            let n = resolve(name)?;
            let c = config::load_creation(&n)?;
            let issues = c.validate();
            if issues.is_empty() {
                ui::ok(trf!("« {n} » : aucun problème", "“{n}”: no problem"));
            }
            print_issues(&issues);
            if issues.iter().any(|i| i.error) {
                bail!(
                    "{}",
                    tr!("la création contient des erreurs", "the creation contains errors")
                );
            }
            Ok(())
        }
        CreationCmd::Edit { name } => edit(&resolve(name)?),
        CreationCmd::Rm { name } => {
            if !ui::confirm(
                &trf!(
                    "Supprimer définitivement « {name} » ?",
                    "Permanently delete “{name}”?"
                ),
                false,
            )? {
                return Ok(());
            }
            let _: serde_json::Value = client::call(method::CREATION_DELETE, Named { name: name.clone() })?;
            ui::ok(trf!("« {name} » supprimée", "“{name}” deleted"));
            Ok(())
        }
        CreationCmd::Export { name, file } => {
            let n = resolve(name)?;
            let text = std::fs::read_to_string(paths::creation_file(&n))?;
            match file {
                Some(f) => {
                    std::fs::write(&f, text)?;
                    ui::ok(trf!("exportée dans {}", "exported to {}", f.display()));
                }
                None => print!("{text}"),
            }
            Ok(())
        }
        CreationCmd::Import { file, name } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| trf!("lecture de {}", "reading {}", file.display()))?;
            let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| anyhow!("{e}"))?;
            let name = match name {
                Some(n) => n,
                None => doc
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        anyhow!(
                            "{}",
                            tr!(
                                "le fichier n'a pas de champ `name` : utiliser --name",
                                "the file has no `name` field: use --name"
                            )
                        )
                    })?,
            };
            if Doc::exists(&name)
                && !ui::confirm(
                    &trf!(
                        "« {name} » existe déjà. La remplacer ?",
                        "“{name}” already exists. Replace it?"
                    ),
                    false,
                )?
            {
                return Ok(());
            }
            doc["name"] = toml_edit::value(name.as_str());
            let d = Doc {
                name: name.clone(),
                doc,
            };
            print_issues(&d.save()?);
            ui::ok(trf!("« {name} » importée", "“{name}” imported"));
            Ok(())
        }
    }
}

fn edit(name: &str) -> Result<()> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "nano".into());
    let tmp = std::env::temp_dir().join(format!("brickctl-{name}-{}.toml", std::process::id()));
    std::fs::copy(paths::creation_file(name), &tmp)?;
    loop {
        let st = std::process::Command::new(&editor)
            .arg(&tmp)
            .status()
            .with_context(|| trf!("lancement de {editor}", "starting {editor}"))?;
        if !st.success() {
            bail!("{}", trf!("{editor} a échoué", "{editor} failed"));
        }
        let text = std::fs::read_to_string(&tmp)?;
        let doc: Result<toml_edit::DocumentMut, _> = text.parse();
        let result = doc.map_err(|e| anyhow!("{e}")).and_then(|doc| {
            Doc {
                name: name.to_string(),
                doc,
            }
            .save()
        });
        match result {
            Ok(issues) => {
                print_issues(&issues);
                ui::ok(trf!("« {name} » enregistrée", "“{name}” saved"));
                let _ = std::fs::remove_file(&tmp);
                return Ok(());
            }
            Err(e) => {
                ui::fail(format!("{e:#}"));
                if !ui::confirm(tr!("Corriger le fichier ?", "Fix the file?"), true)? {
                    let _ = std::fs::remove_file(&tmp);
                    bail!("{}", tr!("modifications abandonnées", "changes discarded"));
                }
            }
        }
    }
}
