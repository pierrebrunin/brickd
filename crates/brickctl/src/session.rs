//! Session d'édition d'une création pendant un assistant de mapping :
//! fichier en cours, profil, apprentissage des commandes, annulation.

use crate::cmd_controller;
use crate::cmd_creation;
use crate::cmd_hub;
use crate::doc::Doc;
use crate::learn::{Learned, Learner};
use crate::ui;
use anyhow::{Result, bail};
use brick_core::config::{ControllerConfig, Creation};
use brick_core::ipc::GamepadInfo;

/// Session d'édition d'une création pendant un assistant.
pub struct Session {
    pub doc: Doc,
    pub profile: String,
    learner: Option<Learner>,
    /// États précédents du fichier, pour annuler.
    history: Vec<String>,
}

impl Session {
    pub fn creation(&self) -> Result<Creation> {
        self.doc.creation()
    }

    pub fn learner(&mut self) -> Result<&Learner> {
        if self.learner.is_none() {
            self.learner = Some(Learner::start(true)?);
        }
        Ok(self.learner.as_ref().unwrap())
    }

    pub fn save(&mut self) -> Result<()> {
        cmd_creation::print_issues(&self.doc.save()?);
        Ok(())
    }

    /// Apprend une commande et renvoie l'entrée `manette:Commande`,
    /// en déclarant la manette si besoin.
    pub fn learn(&mut self, prompt: &str) -> Result<(String, Learned)> {
        let l = self.learner()?.ask(prompt, None)?;
        let alias = self.ensure_controller(&l)?;
        Ok((format!("{alias}:{}", l.control), l))
    }

    pub fn ensure_controller(&mut self, l: &Learned) -> Result<String> {
        let c = self.creation()?;
        if !l.controller.starts_with('_') && c.controllers.contains_key(&l.controller) {
            return Ok(l.controller.clone());
        }
        // Manette pas encore déclarée dans la création.
        let all: Vec<GamepadInfo> = cmd_controller::list().unwrap_or_default();
        let g = all.iter().find(|g| {
            g.mac.as_deref() == Some(l.device.as_str()) || g.path.as_deref() == Some(l.device.as_str())
        });
        let name = g.map(|g| g.name.clone());
        let mac = g
            .and_then(|g| g.mac.clone())
            .or_else(|| brick_core::config::valid_mac(&l.device).then(|| l.device.clone()));
        let taken: Vec<String> = c.controllers.keys().cloned().collect();
        let default = (1..)
            .map(|n| format!("pad{n}"))
            .find(|n| !taken.contains(n))
            .unwrap();
        ui::info(trf!(
            "cette manette ({}) n'est pas encore déclarée dans « {} »",
            "this controller ({}) is not declared in “{}” yet",
            name.clone().unwrap_or_else(|| l.device.clone()),
            c.name
        ));
        let alias = ui::name(
            tr!("Nom pour cette manette :", "Name for this controller:"),
            &default,
            &taken,
        )?;
        self.doc.set_controller(
            &alias,
            &ControllerConfig {
                mac,
                name,
                ..Default::default()
            },
        )?;
        self.save()?;
        // Le démon recharge la création : les alias changent.
        self.learner = None;
        Ok(alias)
    }

    /// Mémorise l'état actuel avant une modification.
    pub fn checkpoint(&mut self) {
        self.history.push(self.doc.snapshot());
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Revient à l'état précédent et l'enregistre.
    pub fn undo(&mut self) -> Result<()> {
        if let Some(prev) = self.history.pop() {
            self.doc.restore(&prev)?;
            self.save()?;
        }
        Ok(())
    }

    /// Learner déjà démarré à libérer (le démon reprend le pilotage).
    pub fn release_learner(&mut self) {
        self.learner = None;
    }
}

fn ensure_prerequisites(cname: &str) -> Result<()> {
    let c = brick_core::config::load_creation(cname)?;
    if c.hubs.is_empty() {
        ui::info(tr!(
            "la création n'a pas encore de hub",
            "the creation has no hub yet"
        ));
        if !ui::confirm(tr!("Ajouter un hub maintenant ?", "Add a hub now?"), true)? {
            bail!(
                "{}",
                tr!(
                    "il faut au moins un hub pour mapper des commandes",
                    "at least one hub is needed to map controls"
                )
            );
        }
        cmd_hub::add(Some(cname.to_string()), 10)?;
    }
    let c = brick_core::config::load_creation(cname)?;
    if c.hubs.values().all(|h| h.channels.is_empty()) {
        bail!(
            "{}",
            tr!(
                "aucun port configuré sur les hubs (`brickctl hub add` ou `brickctl creation edit`)",
                "no port configured on the hubs (`brickctl hub add` or `brickctl creation edit`)"
            )
        );
    }
    if c.controllers.is_empty() {
        ui::info(tr!(
            "la création n'a pas encore de manette",
            "the creation has no controller yet"
        ));
        if ui::confirm(
            tr!("Ajouter une manette maintenant ?", "Add a controller now?"),
            true,
        )? {
            cmd_controller::add(Some(cname.to_string()))?;
        }
    }
    Ok(())
}

fn choose_profile(c: &Creation, wanted: Option<String>) -> Result<(String, bool)> {
    if let Some(p) = wanted {
        let new = !c.profiles.contains_key(&p);
        return Ok((p, new));
    }
    if c.profiles.is_empty() {
        return Ok(("normal".to_string(), true));
    }
    if c.profiles.len() == 1 {
        return Ok((c.profiles.keys().next().unwrap().clone(), false));
    }
    let mut names: Vec<String> = c.profiles.keys().cloned().collect();
    names.push(tr!("(nouveau profil)", "(new profile)").into());
    let start = c
        .default_profile()
        .and_then(|d| names.iter().position(|n| n == d))
        .unwrap_or(0);
    let i = ui::pick_index(
        tr!("Profil à compléter :", "Profile to fill in:"),
        names.clone(),
        start,
    )?;
    if i == names.len() - 1 {
        let taken: Vec<String> = c.profiles.keys().cloned().collect();
        Ok((
            ui::name(
                tr!("Nom du nouveau profil :", "Name of the new profile:"),
                "",
                &taken,
            )?,
            true,
        ))
    } else {
        Ok((names[i].clone(), false))
    }
}

pub fn open_session(creation: Option<String>, profile: Option<String>) -> Result<Session> {
    let cname = cmd_creation::resolve(creation)?;
    ensure_prerequisites(&cname)?;
    let mut doc = Doc::load(&cname)?;
    let c = doc.creation()?;
    let (profile, new) = choose_profile(&c, profile)?;
    if new {
        doc.ensure_profile(&profile, c.profiles.is_empty());
    }
    ui::title(trf!(
        "Création « {cname} », profil « {profile} »",
        "Creation “{cname}”, profile “{profile}”"
    ));
    println!(
        "{}",
        ui::dim(tr!(
            "Pendant l'assistant, les moteurs ne réagissent pas à la manette.",
            "During the wizard, the motors do not react to the controller."
        ))
    );
    Ok(Session {
        doc,
        profile,
        learner: None,
        history: vec![],
    })
}
