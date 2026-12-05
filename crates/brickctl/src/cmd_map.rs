//! `brickctl map`, `binding`, `profile`, `template`.

use crate::client;
use crate::cmd_creation;
use crate::describe;
use crate::doc::Doc;
use crate::pad::{self, TemplateOutcome};
use crate::session::{self, Session};
use crate::templates;
use crate::ui;
use anyhow::{Result, anyhow, bail};
use brick_core::config::Creation;
use brick_core::ipc::{Named, method};
use clap::{Args, Subcommand};

#[derive(Args, Default)]
pub struct MapArgs {
    /// Profil à compléter (créé s'il n'existe pas).
    #[arg(short, long)]
    pub profile: Option<String>,
    /// Appliquer directement un modèle (train, voiture, chenille).
    #[arg(short, long)]
    pub template: Option<String>,
}

#[derive(Subcommand)]
pub enum BindingCmd {
    /// Associations d'un profil.
    List {
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// Ajoute une association (mode apprentissage).
    Add {
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// Supprime l'association n° N (voir `binding list`).
    Rm {
        n: usize,
        #[arg(short, long)]
        profile: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ProfileCmd {
    List,
    /// Active un profil (création active).
    Use {
        name: String,
    },
    /// Crée un profil.
    New {
        name: String,
        /// Reprendre les associations d'un autre profil.
        #[arg(long)]
        inherit: Option<String>,
        /// Bride toutes les sorties (%).
        #[arg(long)]
        max: Option<f32>,
    },
    /// Profil utilisé au démarrage.
    Default {
        name: String,
    },
    Rm {
        name: String,
    },
    /// Choisit à la manette les commandes « profil suivant / précédent ».
    Switch,
}

#[derive(Subcommand)]
pub enum TemplateCmd {
    List,
    Apply {
        name: String,
        #[arg(short, long)]
        profile: Option<String>,
    },
}

/// Manette de la session : la seule déclarée, sinon au choix.
fn session_alias(s: &mut Session) -> Result<String> {
    let c = s.creation()?;
    let aliases: Vec<String> = c.controllers.keys().cloned().collect();
    match aliases.len() {
        0 => {
            let l = s.learner()?.ask(
                tr!(
                    "Appuyer sur une touche de la manette à utiliser…",
                    "Press a button on the controller to use…"
                ),
                None,
            )?;
            s.ensure_controller(&l)
        }
        1 => Ok(aliases[0].clone()),
        _ => ui::pick(tr!("Manette :", "Controller:"), aliases),
    }
}

pub fn map(creation: Option<String>, args: MapArgs) -> Result<()> {
    let mut s = session::open_session(creation, args.profile)?;
    let empty = s
        .creation()?
        .profiles
        .get(&s.profile)
        .is_none_or(|p| p.bindings.is_empty());
    let template = match args.template {
        Some(t) => Some(t),
        None if empty => {
            // Profil vide : un modèle donne une disposition complète d'un coup.
            let list = templates::list();
            let mut labels: Vec<String> = list.iter().map(|(_, d)| d.to_string()).collect();
            labels.push(
                tr!(
                    "aucun modèle : je choisis commande par commande",
                    "no template: I'll choose control by control"
                )
                .into(),
            );
            let i = ui::pick_index(tr!("Partir d'un modèle ?", "Start from a template?"), labels, 0)?;
            list.get(i).map(|(n, _)| n.to_string())
        }
        None => None,
    };
    if let Some(t) = template {
        let alias = session_alias(&mut s)?;
        if pad::template_flow(&mut s, &alias, Some(&t))? != TemplateOutcome::Customize {
            return finish(&s);
        }
    }
    pad::screen(&mut s)?;
    finish(&s)
}

fn finish(s: &Session) -> Result<()> {
    let c = s.creation()?;
    let n = c.profiles.get(&s.profile).map(|p| p.bindings.len()).unwrap_or(0);
    ui::ok(trf!(
        "profil « {} » : {n} association(s)",
        "profile “{}”: {n} binding(s)",
        s.profile
    ));
    Ok(())
}

pub fn binding(creation: Option<String>, cmd: BindingCmd) -> Result<()> {
    match cmd {
        BindingCmd::List { profile } => {
            let c = brick_core::config::load_creation(&cmd_creation::resolve(creation)?)?;
            let p = profile_of(&c, profile)?;
            print_bindings(&c, &p);
            Ok(())
        }
        BindingCmd::Add { profile } => {
            let mut s = session::open_session(creation, profile)?;
            pad::add_one(&mut s)
        }
        BindingCmd::Rm { n, profile } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            let p = profile_of(&c, profile)?;
            if n == 0 {
                bail!("{}", tr!("numéro à partir de 1", "number starting at 1"));
            }
            let desc = c.profiles[&p]
                .bindings
                .get(n - 1)
                .map(|b| describe::binding(b, &c))
                .ok_or_else(|| anyhow!("{}", trf!("pas d'association n° {n}", "no binding #{n}")))?;
            d.remove_binding(&p, n - 1)?;
            cmd_creation::print_issues(&d.save()?);
            ui::ok(trf!("supprimée : {desc}", "deleted: {desc}"));
            Ok(())
        }
    }
}

pub fn template(creation: Option<String>, cmd: TemplateCmd) -> Result<()> {
    match cmd {
        TemplateCmd::List => {
            for (n, d) in templates::list() {
                println!("{n:<10} {d}");
            }
            Ok(())
        }
        TemplateCmd::Apply { name, profile } => map(
            creation,
            MapArgs {
                profile,
                template: Some(name),
            },
        ),
    }
}

pub fn profile(creation: Option<String>, cmd: ProfileCmd) -> Result<()> {
    match cmd {
        ProfileCmd::List => {
            let cname = cmd_creation::resolve(creation)?;
            let c = brick_core::config::load_creation(&cname)?;
            let st = crate::cmd_status::fetch().ok();
            let active = st
                .filter(|s| s.creation.as_deref() == Some(cname.as_str()))
                .and_then(|s| s.profile);
            for (n, p) in &c.profiles {
                let mark = if active.as_deref() == Some(n.as_str()) {
                    "●"
                } else {
                    " "
                };
                let mut extra = vec![trf!("{} association(s)", "{} binding(s)", p.bindings.len())];
                if p.default {
                    extra.push(tr!("par défaut", "default").into());
                }
                if let Some(i) = &p.inherit {
                    extra.push(trf!("hérite de {i}", "inherits from {i}"));
                }
                if let Some(m) = p.max {
                    extra.push(trf!("max {m} %", "max {m}%"));
                }
                println!("{mark} {n:<16} {}", ui::dim(extra.join(", ")));
            }
            if let (Some(n), Some(p)) = (&c.profile_switch.next, &c.profile_switch.prev) {
                println!(
                    "{}",
                    ui::dim(trf!(
                        "changement à la manette : {} / {}",
                        "switch from the controller: {} / {}",
                        describe::input(n),
                        describe::input(p)
                    ))
                );
            }
            Ok(())
        }
        ProfileCmd::Use { name } => {
            let _: serde_json::Value = client::call(method::PROFILE_USE, Named { name: name.clone() })?;
            ui::ok(trf!("profil « {name} » actif", "profile “{name}” active"));
            Ok(())
        }
        ProfileCmd::New { name, inherit, max } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            if !brick_core::config::valid_name(&name) || c.profiles.contains_key(&name) {
                bail!(
                    "{}",
                    tr!("nom invalide ou déjà utilisé", "invalid name or already in use")
                );
            }
            d.ensure_profile(&name, c.profiles.is_empty());
            if let Some(i) = inherit {
                d.set_profile_field(&name, "inherit", Some(toml_edit::value(i)))?;
            }
            if let Some(m) = max {
                d.set_profile_field(&name, "max", Some(toml_edit::value(m as f64)))?;
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(trf!("profil « {name} » créé", "profile “{name}” created"));
            Ok(())
        }
        ProfileCmd::Default { name } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            if !c.profiles.contains_key(&name) {
                bail!(
                    "{}",
                    trf!("profil « {name} » introuvable", "profile “{name}” not found")
                );
            }
            for p in c.profiles.keys() {
                d.set_profile_field(p, "default", (p == &name).then(|| toml_edit::value(true)))?;
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(trf!(
                "« {name} » est le profil de démarrage",
                "“{name}” is the startup profile"
            ));
            Ok(())
        }
        ProfileCmd::Rm { name } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            if c.profiles
                .values()
                .any(|p| p.inherit.as_deref() == Some(name.as_str()))
            {
                bail!(
                    "{}",
                    trf!(
                        "d'autres profils héritent de « {name} »",
                        "other profiles inherit from “{name}”"
                    )
                );
            }
            if !d.remove_profile(&name) {
                bail!(
                    "{}",
                    trf!("profil « {name} » introuvable", "profile “{name}” not found")
                );
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(trf!("profil « {name} » supprimé", "profile “{name}” deleted"));
            Ok(())
        }
        ProfileCmd::Switch => {
            let mut s = session::open_session(creation, None)?;
            pad::profile_switch(&mut s)?;
            s.save()?;
            Ok(())
        }
    }
}

pub fn print_bindings(c: &Creation, profile: &str) {
    let Some(p) = c.profiles.get(profile) else {
        ui::warn(trf!(
            "profil « {profile} » introuvable",
            "profile “{profile}” not found"
        ));
        return;
    };
    if let Some(i) = &p.inherit {
        println!("{}", ui::dim(trf!("hérite de « {i} »", "inherits from “{i}”")));
    }
    if let Some(m) = p.max {
        println!(
            "{}",
            ui::dim(trf!("sorties bridées à {m} %", "outputs limited to {m}%"))
        );
    }
    if p.bindings.is_empty() {
        ui::info(tr!(
            "aucune association (`brickctl map`)",
            "no binding (`brickctl map`)"
        ));
    }
    for (i, b) in p.bindings.iter().enumerate() {
        println!("{:>3}. {}", i + 1, describe::binding(b, c));
    }
}

fn profile_of(c: &Creation, p: Option<String>) -> Result<String> {
    match p {
        Some(p) if c.profiles.contains_key(&p) => Ok(p),
        Some(p) => bail!(
            "{}",
            trf!("profil « {p} » introuvable", "profile “{p}” not found")
        ),
        None => c.default_profile().map(str::to_owned).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!("aucun profil (`brickctl map`)", "no profile (`brickctl map`)")
            )
        }),
    }
}
