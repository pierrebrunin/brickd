//! `brickctl map`, `binding`, `profile`, `template`, `sequence`.

use crate::client;
use crate::cmd_controller;
use crate::cmd_creation;
use crate::cmd_hub;
use crate::doc::Doc;
use crate::learn::{Learned, Learner};
use crate::ui;
use anyhow::{Result, anyhow, bail};
use brick_core::catalog::ChannelKind;
use brick_core::config::{
    Action, Binding, ControllerConfig, Creation, Curve, Mode, Range, Sequence, SequenceStep, Targets,
};
use brick_core::controls::{self, ControlKind};
use brick_core::ipc::{GamepadInfo, Named, OutputsSnapshot, method};
use clap::{Args, Subcommand};
use std::time::Duration;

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

pub const TEMPLATES: &[(&str, &str)] = &[
    (
        "train",
        "train : crans (+/−), gâchettes avant/arrière, arrêt du train, arrêt général, lumières",
    ),
    (
        "voiture",
        "voiture : avancer/reculer aux gâchettes, direction au stick",
    ),
    ("chenille", "engin à chenilles : un stick par chenille"),
];

/// Session d'édition d'une création pendant un assistant.
struct Session {
    doc: Doc,
    profile: String,
    learner: Option<Learner>,
}

impl Session {
    fn creation(&self) -> Result<Creation> {
        self.doc.creation()
    }

    fn learner(&mut self) -> Result<&Learner> {
        if self.learner.is_none() {
            self.learner = Some(Learner::start(true)?);
        }
        Ok(self.learner.as_ref().unwrap())
    }

    fn save(&mut self) -> Result<()> {
        cmd_creation::print_issues(&self.doc.save()?);
        Ok(())
    }

    /// Apprend une commande et renvoie l'entrée `manette:Commande`,
    /// en déclarant la manette si besoin.
    fn learn(&mut self, prompt: &str) -> Result<(String, Learned)> {
        let l = self.learner()?.ask(prompt, None)?;
        let alias = self.ensure_controller(&l)?;
        Ok((format!("{alias}:{}", l.control), l))
    }

    fn ensure_controller(&mut self, l: &Learned) -> Result<String> {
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
        ui::info(format!(
            "cette manette ({}) n'est pas encore déclarée dans « {} »",
            name.clone().unwrap_or_else(|| l.device.clone()),
            c.name
        ));
        let alias = ui::name("Nom pour cette manette :", &default, &taken)?;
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

    /// Ajoute une association, après vérification des conflits.
    fn add(&mut self, b: Binding) -> Result<bool> {
        let c = self.creation()?;
        let same: Vec<&Binding> = c
            .profiles
            .get(&self.profile)
            .map(|p| p.bindings.iter().filter(|o| o.input == b.input).collect())
            .unwrap_or_default();
        if !same.is_empty() {
            let what: Vec<String> = same.iter().map(|o| describe_binding(o)).collect();
            ui::warn(format!(
                "{} est déjà utilisé : {}",
                input_label(&b.input),
                what.join(" ; ")
            ));
            let choice = ui::pick_index(
                "Que faire ?",
                vec!["Remplacer", "Garder les deux", "Annuler cette association"],
                0,
            )?;
            match choice {
                0 => {
                    self.doc.remove_bindings_with_input(&self.profile, &b.input)?;
                }
                1 => {}
                _ => return Ok(false),
            }
        }
        self.doc.add_binding(&self.profile, &b)?;
        Ok(true)
    }
}

fn input_label(input: &str) -> String {
    match brick_core::config::InputRef::parse(input) {
        Some(i) => {
            let mut s = String::new();
            for m in &i.modifiers {
                s.push_str(&controls::label(m));
                s.push_str(" + ");
            }
            s.push_str(&controls::label(&i.control));
            format!("{s} ({})", i.controller)
        }
        None => input.to_string(),
    }
}

pub fn describe_binding(b: &Binding) -> String {
    let targets = b.target.list().join(", ");
    let what = if let Some(a) = b.action {
        match a {
            Action::Stop => format!("arrêter {targets} seulement"),
            Action::StopAll => "ARRÊT GÉNÉRAL (tous les canaux)".into(),
            Action::ProfileNext => "profil suivant".into(),
            Action::ProfilePrev => "profil précédent".into(),
            Action::Profile => format!("profil « {} »", b.profile.clone().unwrap_or_default()),
            Action::Sequence => format!("séquence « {} »", b.sequence.clone().unwrap_or_default()),
            Action::SequenceStop => "arrêter les séquences".into(),
        }
    } else {
        let mode = b.mode.unwrap_or_else(|| {
            match controls::kind(
                &brick_core::config::InputRef::parse(&b.input)
                    .map(|i| i.control)
                    .unwrap_or_default(),
            ) {
                ControlKind::Button => Mode::Button,
                _ => Mode::Axis,
            }
        });
        let inv = if b.invert { ", inversé" } else { "" };
        match mode {
            Mode::Button => format!("{targets} à {} % tant qu'appuyé{inv}", b.value.unwrap_or(100.0)),
            Mode::Toggle => format!("{targets} : marche/arrêt à {} %{inv}", b.value.unwrap_or(100.0)),
            Mode::Axis => {
                let range = match b.range.unwrap_or_default() {
                    Range::Full => "",
                    Range::Positive => ", sens +",
                    Range::Negative => ", sens −",
                };
                format!(
                    "{targets} proportionnel{range}{inv}, max {} %",
                    b.max.unwrap_or(100.0)
                )
            }
            Mode::TrainStep => {
                let s = b.step.unwrap_or(1.0);
                format!(
                    "{targets} : {} d'un cran ({} crans){inv}",
                    if s >= 0.0 { "accélère" } else { "ralentit" },
                    b.steps.unwrap_or(5)
                )
            }
            Mode::Step => format!("{targets} : {:+} % par appui", b.step.unwrap_or(10.0)),
        }
    };
    format!("{} → {what}", input_label(&b.input))
}

/// Canaux de la création, filtrés par type.
fn channels(c: &Creation, kinds: &[ChannelKind]) -> Vec<(String, ChannelKind)> {
    let mut v = vec![];
    for (h, hub) in &c.hubs {
        for (p, ch) in &hub.channels {
            if kinds.is_empty() || kinds.contains(&ch.kind) {
                v.push((format!("{h}:{p}"), ch.kind));
            }
        }
    }
    v
}

fn pick_channels(c: &Creation, msg: &str, kinds: &[ChannelKind], preselect_all: bool) -> Result<Vec<String>> {
    let ch = channels(c, kinds);
    if ch.is_empty() {
        bail!("aucun canal de ce type dans la création (`brickctl hub add`)");
    }
    if ch.len() == 1 {
        ui::info(format!("{msg} {}", ch[0].0));
        return Ok(vec![ch[0].0.clone()]);
    }
    let labels: Vec<String> = ch.iter().map(|(n, k)| format!("{n} ({})", k.label())).collect();
    let default: Vec<usize> = if preselect_all {
        (0..ch.len()).collect()
    } else {
        vec![0]
    };
    loop {
        let sel = ui::pick_many(msg, labels.clone(), &default)?;
        if !sel.is_empty() {
            return Ok(sel.into_iter().map(|i| ch[i].0.clone()).collect());
        }
        ui::warn("choisir au moins un canal");
    }
}

fn targets(v: Vec<String>) -> Targets {
    if v.len() == 1 {
        Targets::One(v.into_iter().next().unwrap())
    } else {
        Targets::Many(v)
    }
}

fn ensure_prerequisites(cname: &str) -> Result<()> {
    let c = brick_core::config::load_creation(cname)?;
    if c.hubs.is_empty() {
        ui::info("la création n'a pas encore de hub");
        if !ui::confirm("Ajouter un hub maintenant ?", true)? {
            bail!("il faut au moins un hub pour mapper des commandes");
        }
        cmd_hub::add(Some(cname.to_string()), 10)?;
    }
    let c = brick_core::config::load_creation(cname)?;
    if c.hubs.values().all(|h| h.channels.is_empty()) {
        bail!("aucun port configuré sur les hubs (`brickctl hub add` ou `brickctl creation edit`)");
    }
    if c.controllers.is_empty() {
        ui::info("la création n'a pas encore de manette");
        if ui::confirm("Ajouter une manette maintenant ?", true)? {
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
    names.push("(nouveau profil)".into());
    let start = c
        .default_profile()
        .and_then(|d| names.iter().position(|n| n == d))
        .unwrap_or(0);
    let i = ui::pick_index("Profil à compléter :", names.clone(), start)?;
    if i == names.len() - 1 {
        let taken: Vec<String> = c.profiles.keys().cloned().collect();
        Ok((ui::name("Nom du nouveau profil :", "", &taken)?, true))
    } else {
        Ok((names[i].clone(), false))
    }
}

fn open_session(creation: Option<String>, profile: Option<String>) -> Result<Session> {
    let cname = cmd_creation::resolve(creation)?;
    ensure_prerequisites(&cname)?;
    let mut doc = Doc::load(&cname)?;
    let c = doc.creation()?;
    let (profile, new) = choose_profile(&c, profile)?;
    if new {
        doc.ensure_profile(&profile, c.profiles.is_empty());
    }
    ui::title(format!("Création « {cname} », profil « {profile} »"));
    println!(
        "{}",
        ui::dim("Pendant l'assistant, les moteurs ne réagissent pas à la manette.")
    );
    Ok(Session {
        doc,
        profile,
        learner: None,
    })
}

pub fn map(creation: Option<String>, args: MapArgs) -> Result<()> {
    let mut s = open_session(creation, args.profile)?;
    if let Some(t) = &args.template {
        apply_template(&mut s, t)?;
        s.save()?;
    } else if s
        .creation()?
        .profiles
        .get(&s.profile)
        .is_none_or(|p| p.bindings.is_empty())
    {
        // Profil vide : on propose un modèle d'abord.
        let mut labels: Vec<String> = TEMPLATES.iter().map(|(_, d)| d.to_string()).collect();
        labels.push("aucun modèle : associations libres".into());
        let i = ui::pick_index("Partir d'un modèle ?", labels, 0)?;
        if i < TEMPLATES.len() {
            apply_template(&mut s, TEMPLATES[i].0)?;
            s.save()?;
            ui::ok("modèle appliqué");
        }
    }
    loop {
        let menu = vec![
            "Ajouter une association",
            "Appliquer un modèle",
            "Voir les associations",
            "Supprimer une association",
            "Changer de profil à la manette (choisir la combinaison)",
            "Tester (les moteurs réagissent à la manette)",
            "Terminer",
        ];
        match ui::pick_index("Que faire ?", menu, 0)? {
            0 => {
                if free_binding(&mut s)? {
                    s.save()?;
                    ui::ok("association enregistrée");
                }
            }
            1 => {
                let labels: Vec<String> = TEMPLATES.iter().map(|(_, d)| d.to_string()).collect();
                let i = ui::pick_index("Modèle :", labels, 0)?;
                apply_template(&mut s, TEMPLATES[i].0)?;
                s.save()?;
                ui::ok("modèle appliqué");
            }
            2 => print_bindings(&s.creation()?, &s.profile),
            3 => {
                let c = s.creation()?;
                let list: Vec<String> = c.profiles[&s.profile]
                    .bindings
                    .iter()
                    .map(describe_binding)
                    .collect();
                if list.is_empty() {
                    ui::info("aucune association");
                    continue;
                }
                let i = ui::pick_index("Association à supprimer :", list, 0)?;
                s.doc.remove_binding(&s.profile, i)?;
                s.save()?;
                ui::ok("supprimée");
            }
            4 => {
                profile_switch(&mut s)?;
                s.save()?;
            }
            5 => test(&mut s)?,
            _ => break,
        }
    }
    let c = s.creation()?;
    let n = c.profiles.get(&s.profile).map(|p| p.bindings.len()).unwrap_or(0);
    ui::ok(format!("profil « {} » : {n} association(s)", s.profile));
    Ok(())
}

/// Association libre, guidée par la commande apprise.
fn free_binding(s: &mut Session) -> Result<bool> {
    let (input, l) = s.learn("Appuyer sur le bouton (ou bouger la commande) à associer…")?;
    let c = s.creation()?;
    let is_axis = l.kind() != ControlKind::Button;
    let mut options = vec![];
    if is_axis {
        options.push("Piloter des canaux proportionnellement à la commande");
    }
    options.extend([
        "Piloter des canaux tant que la commande est appuyée",
        "Marche / arrêt à chaque appui (bascule)",
        "Vitesse par crans (train)",
        "Augmenter ou diminuer par pas (lumière…)",
        "Arrêter certains canaux (ex. le moteur seul)",
        "Arrêt général (tous les canaux)",
        "Profil suivant",
        "Profil précédent",
    ]);
    let has_seq = !c.sequences.is_empty();
    if has_seq {
        options.push("Lancer une séquence");
    }
    let choice = options[ui::pick_index("Action :", options.clone(), 0)?];
    let mut b = Binding {
        input: input.clone(),
        ..Default::default()
    };
    match choice {
        "Piloter des canaux proportionnellement à la commande" => {
            b.mode = Some(Mode::Axis);
            b.target = targets(pick_channels(
                &c,
                "Canaux pilotés :",
                &[ChannelKind::Motor, ChannelKind::Servo, ChannelKind::Light],
                false,
            )?);
            axis_params(&mut b, &l)?;
        }
        "Piloter des canaux tant que la commande est appuyée" => {
            b.mode = Some(Mode::Button);
            b.target = targets(pick_channels(&c, "Canaux pilotés :", &[], false)?);
            b.value = Some(ui::percent(
                "Valeur envoyée (%, négative = marche arrière) :",
                100.0,
                true,
            )?);
        }
        "Marche / arrêt à chaque appui (bascule)" => {
            b.mode = Some(Mode::Toggle);
            b.target = targets(pick_channels(
                &c,
                "Canaux pilotés :",
                &[ChannelKind::Motor, ChannelKind::Light],
                false,
            )?);
            b.value = Some(ui::percent("Valeur en marche (%) :", 100.0, true)?);
        }
        "Vitesse par crans (train)" => {
            let t = pick_channels(&c, "Moteur(s) du train :", &[ChannelKind::Motor], true)?;
            let accel = ui::pick_index(
                "Cette commande :",
                vec!["accélère d'un cran", "ralentit d'un cran"],
                0,
            )? == 0;
            let steps: u32 = ui::number("Nombre de crans par sens :", 5u32)?;
            b.mode = Some(Mode::TrainStep);
            b.target = targets(t.clone());
            b.step = Some(if accel { 1.0 } else { -1.0 });
            b.steps = Some(steps.max(1));
            if s.add(b)?
                && ui::confirm(
                    &format!(
                        "Choisir aussi la commande pour {} ?",
                        if accel { "ralentir" } else { "accélérer" }
                    ),
                    true,
                )?
            {
                let (input2, _) = s.learn("Appuyer sur cette commande…")?;
                s.add(Binding {
                    input: input2,
                    target: targets(t),
                    mode: Some(Mode::TrainStep),
                    step: Some(if accel { -1.0 } else { 1.0 }),
                    steps: Some(steps.max(1)),
                    ..Default::default()
                })?;
            }
            return Ok(true);
        }
        "Augmenter ou diminuer par pas (lumière…)" => {
            let t = pick_channels(&c, "Canaux :", &[ChannelKind::Light, ChannelKind::Motor], false)?;
            let step = ui::percent("Pas (%, négatif pour diminuer) :", 20.0, true)?;
            b.mode = Some(Mode::Step);
            b.target = targets(t.clone());
            b.step = Some(step);
            if s.add(b)? && ui::confirm("Choisir aussi la commande inverse ?", true)? {
                let (input2, _) = s.learn("Appuyer sur cette commande…")?;
                s.add(Binding {
                    input: input2,
                    target: targets(t),
                    mode: Some(Mode::Step),
                    step: Some(-step),
                    ..Default::default()
                })?;
            }
            return Ok(true);
        }
        "Arrêter certains canaux (ex. le moteur seul)" => {
            b.action = Some(Action::Stop);
            b.target = targets(pick_channels(&c, "Canaux à arrêter :", &[], true)?);
        }
        "Arrêt général (tous les canaux)" => b.action = Some(Action::StopAll),
        "Profil suivant" => b.action = Some(Action::ProfileNext),
        "Profil précédent" => b.action = Some(Action::ProfilePrev),
        "Lancer une séquence" => {
            let names: Vec<String> = c.sequences.keys().cloned().collect();
            b.action = Some(Action::Sequence);
            b.sequence = Some(ui::pick("Séquence :", names)?);
        }
        _ => unreachable!(),
    }
    s.add(b)
}

/// Réglages d'une association proportionnelle, d'après le geste appris.
fn axis_params(b: &mut Binding, l: &Learned) -> Result<()> {
    match l.kind() {
        ControlKind::Trigger => {
            b.range = Some(Range::Positive);
        }
        ControlKind::Stick => {
            let dir = if l.value >= 0.0 {
                "ce sens"
            } else {
                "ce sens (l'autre côté)"
            };
            let both = ui::pick_index(
                "Utiliser :",
                vec![
                    "les deux sens du stick (avant et arrière)".to_string(),
                    format!("seulement {dir}"),
                ],
                0,
            )? == 0;
            if both {
                b.range = None;
                // Le geste appris indique le sens « avant ».
                b.invert = l.value < 0.0;
            } else {
                b.range = Some(if l.value >= 0.0 {
                    Range::Positive
                } else {
                    Range::Negative
                });
            }
        }
        ControlKind::Button => {}
    }
    if ui::pick_index("Sens de rotation :", vec!["normal", "inversé"], 0)? == 1 {
        b.invert = !b.invert;
    }
    let curve = ui::pick_index(
        "Réponse :",
        vec![
            "linéaire",
            "progressive (précise à faible vitesse)",
            "rapide (réagit vite au début)",
        ],
        if l.kind() == ControlKind::Trigger { 1 } else { 0 },
    )?;
    b.curve = match curve {
        1 => Some(Curve::Exponential),
        2 => Some(Curve::Logarithmic),
        _ => None,
    };
    let max = ui::percent("Puissance maximale (%) :", 100.0, false)?;
    b.max = (max < 100.0).then_some(max);
    Ok(())
}

fn apply_template(s: &mut Session, name: &str) -> Result<()> {
    let c = s.creation()?;
    match name {
        "train" => {
            let motors = pick_channels(&c, "Moteur(s) du train :", &[ChannelKind::Motor], true)?;
            let steps: u32 = ui::number("Nombre de crans par sens :", 5u32)?;
            let (up, _) = s.learn("Commande pour ACCÉLÉRER d'un cran (ex. RB)…")?;
            s.add(Binding {
                input: up,
                target: targets(motors.clone()),
                mode: Some(Mode::TrainStep),
                step: Some(1.0),
                steps: Some(steps),
                ..Default::default()
            })?;
            let (down, _) = s.learn("Commande pour RALENTIR d'un cran (ex. LB)…")?;
            s.add(Binding {
                input: down,
                target: targets(motors.clone()),
                mode: Some(Mode::TrainStep),
                step: Some(-1.0),
                steps: Some(steps),
                ..Default::default()
            })?;
            let (stop, _) = s.learn(&format!(
                "Commande d'ARRÊT DU TRAIN : {} seulement, crans remis à zéro (ex. X)…",
                motors.join(", ")
            ))?;
            s.add(Binding {
                input: stop,
                target: targets(motors.clone()),
                action: Some(Action::Stop),
                ..Default::default()
            })?;
            if ui::confirm(
                "Conduite progressive aux gâchettes (une pour avancer, une pour reculer) ?",
                true,
            )? {
                let (t, l) = s.learn("Gâchette pour AVANCER (ex. RT)…")?;
                s.add(trigger_binding(t, &l, &motors, false))?;
                let (t, l) = s.learn("Gâchette pour RECULER (ex. LT)…")?;
                s.add(trigger_binding(t, &l, &motors, true))?;
            }
            let lights = channels(&c, &[ChannelKind::Light]);
            if !lights.is_empty() && ui::confirm("Commandes pour les lumières ?", true)? {
                let lt = targets(lights.iter().map(|(n, _)| n.clone()).collect());
                let (on, _) = s.learn("Commande pour ALLUMER / ÉTEINDRE (ex. A)…")?;
                s.add(Binding {
                    input: on,
                    target: lt.clone(),
                    mode: Some(Mode::Toggle),
                    value: Some(100.0),
                    ..Default::default()
                })?;
                if ui::confirm("Régler l'intensité (+/−) ?", true)? {
                    let (p, _) = s.learn("Commande pour AUGMENTER l'intensité (ex. croix haut)…")?;
                    s.add(Binding {
                        input: p,
                        target: lt.clone(),
                        mode: Some(Mode::Step),
                        step: Some(20.0),
                        ..Default::default()
                    })?;
                    let (m, _) = s.learn("Commande pour DIMINUER l'intensité (ex. croix bas)…")?;
                    s.add(Binding {
                        input: m,
                        target: lt,
                        mode: Some(Mode::Step),
                        step: Some(-20.0),
                        ..Default::default()
                    })?;
                }
            }
            stop_all_binding(s)?;
        }
        "voiture" => {
            let drive = pick_channels(&c, "Moteur(s) de propulsion :", &[ChannelKind::Motor], true)?;
            let steer_opts = channels(&c, &[ChannelKind::Servo, ChannelKind::Motor]);
            let steer = if steer_opts.len() > 1 {
                let labels: Vec<String> = steer_opts
                    .iter()
                    .map(|(n, k)| format!("{n} ({})", k.label()))
                    .collect();
                let start = steer_opts
                    .iter()
                    .position(|(_, k)| *k == ChannelKind::Servo)
                    .unwrap_or(steer_opts.len() - 1);
                Some(
                    steer_opts[ui::pick_index("Canal de direction :", labels, start)?]
                        .0
                        .clone(),
                )
            } else {
                ui::warn("pas de second canal pour la direction");
                None
            };
            let drive: Vec<String> = drive.into_iter().filter(|d| Some(d) != steer.as_ref()).collect();
            let (fwd, lf) = s.learn("Commande pour AVANCER (ex. gâchette RT)…")?;
            let mut b = Binding {
                input: fwd,
                target: targets(drive.clone()),
                mode: Some(Mode::Axis),
                curve: Some(Curve::Exponential),
                ..Default::default()
            };
            if lf.kind() == ControlKind::Button {
                b.mode = Some(Mode::Button);
                b.curve = None;
            } else {
                b.range = Some(if lf.value >= 0.0 {
                    Range::Positive
                } else {
                    Range::Negative
                });
            }
            s.add(b)?;
            let (back, lb) = s.learn("Commande pour RECULER (ex. gâchette LT)…")?;
            let mut b = Binding {
                input: back,
                target: targets(drive),
                mode: Some(Mode::Axis),
                invert: true,
                curve: Some(Curve::Exponential),
                ..Default::default()
            };
            if lb.kind() == ControlKind::Button {
                b.mode = Some(Mode::Button);
                b.curve = None;
                b.invert = false;
                b.value = Some(-100.0);
            } else {
                b.range = Some(if lb.value >= 0.0 {
                    Range::Positive
                } else {
                    Range::Negative
                });
            }
            s.add(b)?;
            if let Some(st) = steer {
                let (turn, lt) =
                    s.learn("Bouger la commande de direction vers la DROITE (ex. stick gauche)…")?;
                s.add(Binding {
                    input: turn,
                    target: Targets::One(st),
                    mode: Some(Mode::Axis),
                    invert: lt.value < 0.0,
                    ..Default::default()
                })?;
            }
            stop_all_binding(s)?;
        }
        "chenille" => {
            let motors = channels(&c, &[ChannelKind::Motor]);
            if motors.len() < 2 {
                bail!("il faut deux moteurs (un par chenille)");
            }
            let labels: Vec<String> = motors.iter().map(|(n, _)| n.clone()).collect();
            let left = labels[ui::pick_index("Moteur de la chenille GAUCHE :", labels.clone(), 0)?].clone();
            let right = labels[ui::pick_index("Moteur de la chenille DROITE :", labels.clone(), 1)?].clone();
            let (li, ll) =
                s.learn("Pousser vers l'AVANT la commande de la chenille gauche (ex. stick gauche)…")?;
            s.add(Binding {
                input: li,
                target: Targets::One(left),
                mode: Some(Mode::Axis),
                invert: ll.value < 0.0,
                ..Default::default()
            })?;
            let (ri, rl) =
                s.learn("Pousser vers l'AVANT la commande de la chenille droite (ex. stick droit)…")?;
            s.add(Binding {
                input: ri,
                target: Targets::One(right),
                mode: Some(Mode::Axis),
                invert: rl.value < 0.0,
                ..Default::default()
            })?;
            stop_all_binding(s)?;
        }
        other => bail!("modèle inconnu : {other} (train, voiture, chenille)"),
    }
    Ok(())
}

/// Gâchette (ou axe) qui pousse les moteurs dans un sens, progressivement.
fn trigger_binding(input: String, l: &Learned, motors: &[String], reverse: bool) -> Binding {
    let mut b = Binding {
        input,
        target: targets(motors.to_vec()),
        mode: Some(Mode::Axis),
        curve: Some(Curve::Exponential),
        invert: reverse,
        ..Default::default()
    };
    if l.kind() != ControlKind::Button {
        b.range = Some(if l.value >= 0.0 {
            Range::Positive
        } else {
            Range::Negative
        });
    }
    b
}

fn stop_all_binding(s: &mut Session) -> Result<()> {
    let all: Vec<String> = channels(&s.creation()?, &[])
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    let all = if all.is_empty() {
        "tous les canaux".to_string()
    } else {
        all.join(", ")
    };
    if ui::confirm(&format!("Ajouter une commande d'ARRÊT GÉNÉRAL ({all}) ?"), true)? {
        let (i, _) = s.learn(&format!("Commande d'ARRÊT GÉNÉRAL : {all} (ex. Y)…"))?;
        s.add(Binding {
            input: i,
            action: Some(Action::StopAll),
            ..Default::default()
        })?;
    }
    Ok(())
}

fn profile_switch(s: &mut Session) -> Result<()> {
    ui::info("combinaison : maintenir une commande (ex. bouton Xbox) et appuyer sur une autre");
    let (m, lm) = s.learn("Appuyer sur la commande À MAINTENIR (ex. bouton Xbox)…")?;
    let (n, ln) = s.learn("Commande « profil SUIVANT » (ex. croix droite)…")?;
    let (p, lp) = s.learn("Commande « profil PRÉCÉDENT » (ex. croix gauche)…")?;
    let alias = m.split(':').next().unwrap_or("any").to_string();
    let _ = (ln, lp);
    let next = format!(
        "{alias}:{}+{}",
        lm.control,
        n.split_once(':').map(|x| x.1).unwrap_or(&n)
    );
    let prev = format!(
        "{alias}:{}+{}",
        lm.control,
        p.split_once(':').map(|x| x.1).unwrap_or(&p)
    );
    s.doc.set_profile_switch(&next, &prev);
    ui::ok(format!(
        "profil suivant : {}, précédent : {}",
        input_label(&next),
        input_label(&prev)
    ));
    Ok(())
}

fn test(s: &mut Session) -> Result<()> {
    // Le mode exclusif doit être relâché pour que les moteurs réagissent.
    s.learner = None;
    let active = crate::cmd_status::fetch()?.creation;
    if active.as_deref() != Some(s.doc.name.as_str()) {
        cmd_creation::activate(&s.doc.name)?;
    }
    let _: serde_json::Value = client::call(
        method::PROFILE_USE,
        Named {
            name: s.profile.clone(),
        },
    )?;
    let watch = client::background::<_, OutputsSnapshot>(method::OUTPUT_WATCH, ())?;
    println!("Les moteurs réagissent à la manette. Entrée pour terminer le test.");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop2 = stop.clone();
    let printer = std::thread::spawn(move || {
        use std::io::Write;
        while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
            let mut last = None;
            while let Ok(o) = watch.rx.try_recv() {
                last = Some(o);
            }
            if let Some(o) = last {
                let line: Vec<String> = o
                    .values
                    .iter()
                    .map(|(c, v)| format!("{c} {:>4.0}%", v * 100.0))
                    .collect();
                print!("\r\x1b[2K  {}", line.join("   "));
                let _ = std::io::stdout().flush();
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    ui::wait_enter("");
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = printer.join();
    println!();
    let _: serde_json::Value = client::call(method::STOP_ALL, ())?;

    // Réglage rapide du sens des moteurs.
    let c = s.creation()?;
    let motors = channels(&c, &[ChannelKind::Motor, ChannelKind::Servo]);
    if !motors.is_empty() && ui::confirm("Un moteur tourne-t-il à l'envers ?", false)? {
        let labels: Vec<String> = motors.iter().map(|(n, _)| n.clone()).collect();
        for i in ui::pick_many("Moteur(s) à inverser :", labels, &[])? {
            let (hub, port) = motors[i].0.split_once(':').unwrap();
            let cur = c.hubs[hub]
                .channels
                .get(port)
                .map(|ch| ch.invert)
                .unwrap_or(false);
            s.doc
                .set_channel_field(hub, port, "invert", if cur { None } else { Some(true.into()) })?;
        }
        s.save()?;
        ui::ok("sens mis à jour");
    }
    Ok(())
}

fn print_bindings(c: &Creation, profile: &str) {
    let Some(p) = c.profiles.get(profile) else {
        ui::warn(format!("profil « {profile} » introuvable"));
        return;
    };
    if let Some(i) = &p.inherit {
        println!("{}", ui::dim(format!("hérite de « {i} »")));
    }
    if let Some(m) = p.max {
        println!("{}", ui::dim(format!("sorties bridées à {m} %")));
    }
    if p.bindings.is_empty() {
        ui::info("aucune association (`brickctl map`)");
    }
    for (i, b) in p.bindings.iter().enumerate() {
        println!("{:>3}. {}", i + 1, describe_binding(b));
    }
}

fn profile_of(c: &Creation, p: Option<String>) -> Result<String> {
    match p {
        Some(p) if c.profiles.contains_key(&p) => Ok(p),
        Some(p) => bail!("profil « {p} » introuvable"),
        None => c
            .default_profile()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("aucun profil (`brickctl map`)")),
    }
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
            let mut s = open_session(creation, profile)?;
            if free_binding(&mut s)? {
                s.save()?;
                ui::ok("association enregistrée");
            }
            Ok(())
        }
        BindingCmd::Rm { n, profile } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            let p = profile_of(&c, profile)?;
            if n == 0 {
                bail!("numéro à partir de 1");
            }
            let desc = c.profiles[&p]
                .bindings
                .get(n - 1)
                .map(describe_binding)
                .ok_or_else(|| anyhow!("pas d'association n° {n}"))?;
            d.remove_binding(&p, n - 1)?;
            cmd_creation::print_issues(&d.save()?);
            ui::ok(format!("supprimée : {desc}"));
            Ok(())
        }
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
                let mut extra = vec![format!("{} association(s)", p.bindings.len())];
                if p.default {
                    extra.push("par défaut".into());
                }
                if let Some(i) = &p.inherit {
                    extra.push(format!("hérite de {i}"));
                }
                if let Some(m) = p.max {
                    extra.push(format!("max {m} %"));
                }
                println!("{mark} {n:<16} {}", ui::dim(extra.join(", ")));
            }
            if let (Some(n), Some(p)) = (&c.profile_switch.next, &c.profile_switch.prev) {
                println!(
                    "{}",
                    ui::dim(format!(
                        "changement à la manette : {} / {}",
                        input_label(n),
                        input_label(p)
                    ))
                );
            }
            Ok(())
        }
        ProfileCmd::Use { name } => {
            let _: serde_json::Value = client::call(method::PROFILE_USE, Named { name: name.clone() })?;
            ui::ok(format!("profil « {name} » actif"));
            Ok(())
        }
        ProfileCmd::New { name, inherit, max } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            if !brick_core::config::valid_name(&name) || c.profiles.contains_key(&name) {
                bail!("nom invalide ou déjà utilisé");
            }
            d.ensure_profile(&name, c.profiles.is_empty());
            if let Some(i) = inherit {
                d.set_profile_field(&name, "inherit", Some(toml_edit::value(i)))?;
            }
            if let Some(m) = max {
                d.set_profile_field(&name, "max", Some(toml_edit::value(m as f64)))?;
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(format!("profil « {name} » créé"));
            Ok(())
        }
        ProfileCmd::Default { name } => {
            let cname = cmd_creation::resolve(creation)?;
            let mut d = Doc::load(&cname)?;
            let c = d.creation()?;
            if !c.profiles.contains_key(&name) {
                bail!("profil « {name} » introuvable");
            }
            for p in c.profiles.keys() {
                d.set_profile_field(p, "default", (p == &name).then(|| toml_edit::value(true)))?;
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(format!("« {name} » est le profil de démarrage"));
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
                bail!("d'autres profils héritent de « {name} »");
            }
            if !d.remove_profile(&name) {
                bail!("profil « {name} » introuvable");
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(format!("profil « {name} » supprimé"));
            Ok(())
        }
        ProfileCmd::Switch => {
            let mut s = open_session(creation, None)?;
            profile_switch(&mut s)?;
            s.save()?;
            Ok(())
        }
    }
}

pub fn template(creation: Option<String>, cmd: TemplateCmd) -> Result<()> {
    match cmd {
        TemplateCmd::List => {
            for (n, d) in TEMPLATES {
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

pub fn sequence(creation: Option<String>, cmd: SequenceCmd) -> Result<()> {
    match cmd {
        SequenceCmd::List => {
            let c = brick_core::config::load_creation(&cmd_creation::resolve(creation)?)?;
            if c.sequences.is_empty() {
                ui::info("aucune séquence (`brickctl sequence new`)");
            }
            for (n, s) in &c.sequences {
                let total: u64 = s.steps.iter().map(|x| x.duration_ms).sum();
                println!(
                    "{n:<16} {} étape(s), {:.1} s{}",
                    s.steps.len(),
                    total as f64 / 1000.0,
                    if s.repeat { ", en boucle" } else { "" }
                );
                for st in &s.steps {
                    println!(
                        "    {} → {} % pendant {} ms",
                        st.target.list().join(", "),
                        st.value,
                        st.duration_ms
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
                None => ui::name("Nom de la séquence :", "", &taken)?,
            };
            let mut seq = Sequence {
                repeat: ui::confirm("Rejouer en boucle ?", false)?,
                steps: vec![],
            };
            loop {
                let t = pick_channels(&c, "Canaux de l'étape :", &[], false)?;
                let value = ui::percent("Valeur (%, 0 = arrêt) :", 50.0, true)?;
                let ms: u64 = ui::number("Durée (ms) :", 1000u64)?;
                seq.steps.push(SequenceStep {
                    target: targets(t),
                    value,
                    duration_ms: ms,
                });
                if !ui::confirm("Ajouter une étape ?", true)? {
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
                .ok_or_else(|| anyhow!("`sequences` illisible"))?
                .insert(&name, toml_edit::Item::Table(t));
            cmd_creation::print_issues(&d.save()?);
            ui::ok(format!(
                "séquence « {name} » créée ; l'associer à un bouton : `brickctl binding add`"
            ));
            Ok(())
        }
        SequenceCmd::Run { name } => {
            let _: serde_json::Value = client::call(method::SEQUENCE_RUN, Named { name: name.clone() })?;
            ui::ok(format!("séquence « {name} » lancée"));
            Ok(())
        }
        SequenceCmd::Stop => {
            let _: serde_json::Value = client::call(method::SEQUENCE_STOP, ())?;
            ui::ok("séquences arrêtées");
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
                bail!("{uses} association(s) utilisent cette séquence : les supprimer d'abord");
            }
            let removed = d
                .doc
                .get_mut("sequences")
                .and_then(|s| s.as_table_mut())
                .and_then(|t| t.remove(&name))
                .is_some();
            if !removed {
                bail!("séquence « {name} » introuvable");
            }
            cmd_creation::print_issues(&d.save()?);
            ui::ok(format!("séquence « {name} » supprimée"));
            Ok(())
        }
    }
}
