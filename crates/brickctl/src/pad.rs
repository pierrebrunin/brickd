//! Écran « manette » : ce que fait chaque commande, et modification en
//! appuyant directement sur la commande à changer.

use crate::describe;
use crate::intent::{self, Group, Intent, Trial};
use crate::learn::{Detector, Learned};
use crate::session::Session;
use crate::templates::{self, Tracks};
use crate::ui::{self, Paint};
use crate::{client, cmd_creation};
use anyhow::{Result, bail};
use brick_core::config::{Binding, ControllerType, Creation, InputRef, Mode, Role};
use brick_core::controls;
use brick_core::ipc::{Named, OutputsSnapshot, method};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use std::time::Duration;

/// Disposition d'une manette type Xbox : (colonne gauche, colonne droite).
const PAD_ROWS: &[(&str, &str)] = &[
    ("LT", "RT"),
    ("LB", "RB"),
    ("LS_Y", "RS_Y"),
    ("LS_X", "RS_X"),
    ("LS", "RS"),
    ("DPad_Up", "Y"),
    ("DPad_Down", "A"),
    ("DPad_Left", "X"),
    ("DPad_Right", "B"),
    ("Back", "Start"),
    ("Guide", "Share"),
];

/// Télécommande LEGO 88010.
const REMOTE_ROWS: &[(&str, &str)] = &[
    ("L_Plus", "R_Plus"),
    ("L_Stop", "R_Stop"),
    ("L_Minus", "R_Minus"),
    ("Green", ""),
];

const LABEL_WIDTH: usize = 13;

fn is_remote(c: &Creation, alias: &str) -> bool {
    c.controllers
        .get(alias)
        .is_some_and(|k| k.kind == ControllerType::LegoRemote)
}

/// L'association s'applique-t-elle à cette commande seule (sans combinaison) ?
fn on_control(b: &Binding, alias: &str, control: &str) -> bool {
    InputRef::parse(&b.input).is_some_and(|i| {
        (i.controller == alias || i.controller == "any") && i.modifiers.is_empty() && i.control == control
    })
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn pad(s: &str, n: usize) -> String {
    let len = s.chars().count();
    format!("{s}{}", " ".repeat(n.saturating_sub(len)))
}

/// Une case de l'écran : nom de la commande et ce qu'elle fait.
fn cell(c: &Creation, bindings: &[Binding], alias: &str, control: &str, width: usize) -> String {
    if control.is_empty() {
        return " ".repeat(width);
    }
    let label = pad(&describe::short_control(control), LABEL_WIDTH);
    let what: Vec<String> = bindings
        .iter()
        .filter(|b| on_control(b, alias, control))
        .map(|b| describe::action(b, c))
        .collect();
    let room = width.saturating_sub(LABEL_WIDTH + 1);
    // Remplissage calculé avant la mise en couleur (les codes ANSI n'ont
    // pas de largeur à l'écran).
    if what.is_empty() {
        format!(
            "{} {}{}",
            label.bold(),
            ui::dim("—"),
            " ".repeat(room.saturating_sub(1))
        )
    } else {
        let text = truncate(&what.join(" + "), room);
        format!("{} {}", label.bold(), pad(&text, room))
    }
}

/// Texte de l'écran pour une manette et une liste d'associations.
pub fn render(c: &Creation, alias: &str, bindings: &[Binding]) -> String {
    let width = crossterm::terminal::size()
        .map(|(w, _)| w as usize)
        .unwrap_or(100)
        .clamp(70, 160);
    let col = (width - 3) / 2;
    let remote = is_remote(c, alias);
    let rows = if remote { REMOTE_ROWS } else { PAD_ROWS };
    let mut out = String::new();
    for (l, r) in rows {
        out.push_str(&cell(c, bindings, alias, l, col));
        out.push_str(&ui::dim(" │ "));
        out.push_str(&cell(c, bindings, alias, r, col));
        out.push('\n');
    }
    // Arrêt d'urgence du démon (bouton maintenu), réglé dans brickd.toml.
    if !remote
        && let Some(es) = brick_core::config::load_settings()
            .unwrap_or_default()
            .emergency_stop
    {
        out.push_str(&ui::dim(trf!(
            "{} maintenu {:.0} s : arrêt d'urgence (réglage de brickd)\n",
            "{} held for {:.0} s: emergency stop (brickd setting)\n",
            describe::short_control(&es.input),
            es.hold_ms as f32 / 1000.0
        )));
    }
    // Combinaisons et commandes hors de la disposition.
    let shown: Vec<&str> = rows.iter().flat_map(|(l, r)| [*l, *r]).collect();
    let others: Vec<String> = bindings
        .iter()
        .filter(|b| {
            InputRef::parse(&b.input).is_some_and(|i| {
                (i.controller == alias || i.controller == "any")
                    && (!i.modifiers.is_empty() || !shown.contains(&i.control.as_str()))
            })
        })
        .map(|b| describe::binding(b, c))
        .collect();
    let ps = &c.profile_switch;
    let mut extra = others;
    if let Some(n) = &ps.next {
        extra.push(trf!(
            "{} → profil suivant",
            "{} → next profile",
            describe::input(n)
        ));
    }
    if let Some(p) = &ps.prev {
        extra.push(trf!(
            "{} → profil précédent",
            "{} → previous profile",
            describe::input(p)
        ));
    }
    for e in extra {
        out.push_str(&format!("  {e}\n"));
    }
    out
}

/// Manette affichée : celle de la création s'il n'y en a qu'une.
fn choose_alias(s: &mut Session) -> Result<String> {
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

enum Selection {
    Control(Learned),
    Menu,
    Quit,
}

/// Mode brut du terminal le temps de lire les touches une à une.
struct RawMode;

impl RawMode {
    fn enable() -> Result<RawMode> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(RawMode)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Attend une commande de la manette, ou une touche du clavier.
fn select(s: &mut Session) -> Result<Selection> {
    let learner = s.learner()?;
    learner.flush();
    let mut d = Detector::default();
    let _raw = RawMode::enable()?;
    loop {
        if event::poll(Duration::from_millis(30))?
            && let Event::Key(k) = event::read()?
            && k.kind == KeyEventKind::Press
        {
            match k.code {
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Err(inquire::InquireError::OperationInterrupted.into());
                }
                KeyCode::Enter | KeyCode::Char('m') => return Ok(Selection::Menu),
                KeyCode::Char('q') | KeyCode::Esc => return Ok(Selection::Quit),
                _ => {}
            }
        }
        if let Some(l) = learner.poll(&mut d, Duration::from_millis(30)) {
            return Ok(Selection::Control(l));
        }
    }
}

/// Écran manette : boucle principale de `brickctl map`.
pub fn screen(s: &mut Session) -> Result<()> {
    let mut alias = choose_alias(s)?;
    loop {
        let c = s.creation()?;
        let bindings = c.resolved_bindings(&s.profile).unwrap_or_default();
        print!("\x1b[H\x1b[2J");
        ui::title(trf!(
            "« {} » · profil « {} » · {}",
            "“{}” · profile “{}” · {}",
            c.name,
            s.profile,
            alias
        ));
        println!();
        print!("{}", render(&c, &alias, &bindings));
        println!();
        println!(
            "{}",
            ui::dim(tr!(
                "Appuyer sur une commande de la manette pour la modifier · Entrée : menu · q : terminer",
                "Press a control on the controller to change it · Enter: menu · q: finish"
            ))
        );
        match select(s)? {
            Selection::Control(l) => {
                let a = s.ensure_controller(&l)?;
                alias = a;
                edit_control(s, &alias, &l)?;
            }
            Selection::Menu => {
                if !menu(s, &alias)? {
                    break;
                }
            }
            Selection::Quit => break,
        }
    }
    Ok(())
}

/// Modification d'une commande choisie sur l'écran.
fn edit_control(s: &mut Session, alias: &str, l: &Learned) -> Result<()> {
    let input = format!("{alias}:{}", l.control);
    let c = s.creation()?;
    let own: Vec<Binding> = c
        .profiles
        .get(&s.profile)
        .map(|p| p.bindings.iter().filter(|b| b.input == input).cloned().collect())
        .unwrap_or_default();
    println!();
    ui::title(describe::short_control(&l.control));
    if own.is_empty() {
        return assign(s, &input, l, true);
    }
    for b in &own {
        println!("  {}", describe::action(b, &c));
    }
    let opts = vec![
        tr!(
            "Changer ce que fait cette commande",
            "Change what this control does"
        ),
        tr!("Ajouter une action en plus", "Add another action"),
        tr!("Effacer", "Clear"),
        tr!("Échanger avec une autre commande", "Swap with another control"),
        tr!("Retour", "Back"),
    ];
    match ui::pick_index(tr!("Que faire ?", "What to do?"), opts, 0)? {
        0 => assign(s, &input, l, true),
        1 => assign(s, &input, l, false),
        2 => {
            s.checkpoint();
            s.doc.remove_bindings_with_input(&s.profile, &input)?;
            s.save()?;
            Ok(())
        }
        3 => swap(s, alias, &input, l),
        _ => Ok(()),
    }
}

fn swap(s: &mut Session, alias: &str, input: &str, l: &Learned) -> Result<()> {
    let other = s.learner()?.ask(
        tr!("Appuyer sur l'autre commande…", "Press the other control…"),
        Some(alias),
    )?;
    if controls::kind(&other.control) != controls::kind(&l.control) {
        ui::warn(tr!(
            "échange impossible entre un bouton, une gâchette et un stick",
            "cannot swap between a button, a trigger and a stick"
        ));
        return Ok(());
    }
    s.checkpoint();
    let other_input = format!("{alias}:{}", other.control);
    s.doc.swap_inputs(&s.profile, input, &other_input)?;
    s.save()?;
    Ok(())
}

/// Choisit ce que fait la commande (d'abord le quoi, ensuite le comment),
/// l'enregistre puis l'essaie. `replace` : remplace les actions existantes.
fn assign(s: &mut Session, input: &str, l: &Learned, replace: bool) -> Result<()> {
    let c = s.creation()?;
    let kind = controls::kind(&l.control);
    let groups: Vec<Group> = intent::groups(&c)
        .into_iter()
        .filter(|g| !intent::choices(*g, kind, &c).is_empty())
        .collect();
    if groups.is_empty() {
        ui::warn(tr!(
            "rien à associer à cette commande",
            "nothing to bind to this control"
        ));
        return Ok(());
    }
    let mut labels: Vec<String> = groups.iter().map(|g| g.label()).collect();
    labels.push(tr!("← retour", "← back").into());
    let gi = ui::pick_index(
        &trf!(
            "{} doit piloter :",
            "{} should drive:",
            describe::short_control(&l.control)
        ),
        labels,
        0,
    )?;
    if gi >= groups.len() {
        return Ok(());
    }
    let choices = intent::choices(groups[gi], kind, &c);
    let mut labels: Vec<String> = choices.iter().map(Intent::label).collect();
    labels.push(tr!("← retour", "← back").into());
    let ci = ui::pick_index(tr!("Comment ?", "How?"), labels, 0)?;
    if ci >= choices.len() {
        return Ok(());
    }
    let it = choices[ci].clone();

    // Sorties visées : toutes celles du rôle, sauf choix contraire.
    let mut targets = it.role().map(|r| c.channels_with_role(r)).unwrap_or_default();
    if targets.len() > 1 {
        let all: Vec<usize> = (0..targets.len()).collect();
        loop {
            let sel = ui::pick_many(
                tr!("Sorties concernées :", "Outputs involved:"),
                targets.clone(),
                &all,
            )?;
            if !sel.is_empty() {
                targets = sel.into_iter().map(|i| targets[i].clone()).collect();
                break;
            }
            ui::warn(tr!("choisir au moins une sortie", "choose at least one output"));
        }
    }
    // Nombre de crans : celui des autres commandes de crans, sinon 5.
    let steps = c
        .profiles
        .get(&s.profile)
        .and_then(|p| {
            p.bindings
                .iter()
                .find(|b| b.mode == Some(Mode::TrainStep))
                .and_then(|b| b.steps)
        })
        .unwrap_or(5);
    let b = it.binding(input, kind, l.value, targets.clone(), steps);

    s.checkpoint();
    if replace {
        s.doc.remove_bindings_with_input(&s.profile, input)?;
    }
    s.doc.add_binding(&s.profile, &b)?;
    s.save()?;
    ui::ok(describe::binding(&b, &s.creation()?));
    check_direction(s, &it, &targets)
}

/// Essai immédiat ; inverse le sens des sorties qui tournent à l'envers.
fn check_direction(s: &mut Session, it: &Intent, targets: &[String]) -> Result<()> {
    let c = s.creation()?;
    let mut changed = false;
    for t in intent::try_it(it, targets, &c)? {
        if let Trial::Reversed(target) = t
            && let Some((hub, port)) = target.split_once(':')
        {
            let cur = c.channel_config(&target).is_some_and(|ch| ch.invert);
            s.doc
                .set_channel_field(hub, port, "invert", if cur { None } else { Some(true.into()) })?;
            ui::ok(trf!(
                "sens inversé pour {target}",
                "direction reversed for {target}"
            ));
            changed = true;
        }
    }
    if changed {
        s.save()?;
    }
    Ok(())
}

/// Menu (touche Entrée). Renvoie `false` pour quitter l'écran.
fn menu(s: &mut Session, alias: &str) -> Result<bool> {
    let mut opts = vec![
        (
            1,
            tr!(
                "Appliquer un modèle (train, voiture, chenille)",
                "Apply a template (train, car, tracks)"
            ),
        ),
        (
            2,
            tr!(
                "Essayer : les moteurs réagissent à la manette",
                "Try it: motors react to the controller"
            ),
        ),
        (
            3,
            tr!("Vérifier le sens des moteurs", "Check the motors' direction"),
        ),
        (
            4,
            tr!(
                "Changer de profil à la manette (combinaison)",
                "Switch profiles from the controller (combination)"
            ),
        ),
        (
            5,
            tr!("Liste détaillée des associations", "Detailed list of bindings"),
        ),
    ];
    if s.can_undo() {
        opts.insert(
            0,
            (0, tr!("Annuler la dernière modification", "Undo the last change")),
        );
    }
    opts.push((
        6,
        tr!("Retour à l'écran manette", "Back to the controller screen"),
    ));
    opts.push((7, tr!("Terminer", "Finish")));
    let labels: Vec<&str> = opts.iter().map(|(_, l)| *l).collect();
    let i = ui::pick_index(tr!("Menu :", "Menu:"), labels, 0)?;
    match opts[i].0 {
        0 => s.undo()?,
        1 => {
            if template_flow(s, alias, None)? == TemplateOutcome::Cancelled {
                return Ok(true);
            }
        }
        2 => live_test(s)?,
        3 => check_all_directions(s)?,
        4 => {
            s.checkpoint();
            profile_switch(s)?;
            s.save()?;
        }
        5 => {
            crate::cmd_map::print_bindings(&s.creation()?, &s.profile);
            ui::wait_enter(tr!("Entrée pour revenir", "Enter to go back"));
        }
        6 => {}
        _ => return Ok(false),
    }
    Ok(true)
}

#[derive(PartialEq)]
pub enum TemplateOutcome {
    Kept,
    Customize,
    Cancelled,
}

/// Propose la disposition complète d'un modèle, puis l'applique.
pub fn template_flow(s: &mut Session, alias: &str, name: Option<&str>) -> Result<TemplateOutcome> {
    let c = s.creation()?;
    let name = match name {
        Some(n) => n.to_string(),
        None => {
            let list = templates::list();
            let labels: Vec<&str> = list.iter().map(|(_, d)| *d).collect();
            list[ui::pick_index(tr!("Modèle :", "Template:"), labels, 0)?]
                .0
                .to_string()
        }
    };
    let tracks = if name == "chenille" {
        Some(pick_tracks(&c)?)
    } else {
        None
    };
    let proposed = templates::propose(&name, &c, alias, is_remote(&c, alias), tracks.as_ref())?;
    println!();
    ui::title(trf!(
        "Disposition proposée « {name} »",
        "Suggested layout “{name}”"
    ));
    print!("{}", render(&c, alias, &proposed));
    let choice = ui::pick_index(
        tr!("Cette disposition :", "This layout:"),
        vec![
            tr!("la garder", "keep it"),
            tr!(
                "la personnaliser (écran manette)",
                "customise it (controller screen)"
            ),
            tr!("annuler", "cancel"),
        ],
        0,
    )?;
    if choice == 2 {
        return Ok(TemplateOutcome::Cancelled);
    }
    let own: Vec<Binding> = c
        .profiles
        .get(&s.profile)
        .map(|p| p.bindings.clone())
        .unwrap_or_default();
    let mut replace = true;
    if !own.is_empty() {
        replace = ui::pick_index(
            tr!("Associations déjà présentes :", "Existing bindings:"),
            vec![
                tr!("les remplacer par le modèle", "replace them with the template"),
                tr!(
                    "les garder (le modèle complète les commandes libres)",
                    "keep them (the template fills free controls)"
                ),
            ],
            0,
        )? == 0;
    }
    s.checkpoint();
    if replace {
        s.doc.clear_bindings(&s.profile)?;
    }
    for b in &proposed {
        if replace || !own.iter().any(|o| o.input == b.input) {
            s.doc.add_binding(&s.profile, b)?;
        }
    }
    s.save()?;
    ui::ok(tr!("modèle appliqué", "template applied"));
    if ui::confirm(
        tr!(
            "Vérifier maintenant le sens des moteurs (ils vont bouger) ?",
            "Check the motors' direction now (they will move)?"
        ),
        true,
    )? {
        check_all_directions(s)?;
    }
    Ok(if choice == 1 {
        TemplateOutcome::Customize
    } else {
        TemplateOutcome::Kept
    })
}

/// Chenilles gauche et droite parmi les sorties de traction.
fn pick_tracks(c: &Creation) -> Result<Tracks> {
    let t = c.channels_with_role(Role::Traction);
    if t.len() < 2 {
        bail!(
            "{}",
            tr!(
                "il faut deux sorties de traction (une par chenille)",
                "two traction outputs are needed (one per track)"
            )
        );
    }
    let l = ui::pick_index(
        tr!("Sortie de la chenille GAUCHE :", "LEFT track output:"),
        t.clone(),
        0,
    )?;
    let rest: Vec<String> = t
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != l)
        .map(|(_, x)| x.clone())
        .collect();
    let r = if rest.len() == 1 {
        0
    } else {
        ui::pick_index(
            tr!("Sortie de la chenille DROITE :", "RIGHT track output:"),
            rest.clone(),
            0,
        )?
    };
    Ok(Tracks {
        left: t[l].clone(),
        right: rest[r].clone(),
    })
}

/// Essai du sens de chaque moteur (traction, direction, grue).
pub fn check_all_directions(s: &mut Session) -> Result<()> {
    let c = s.creation()?;
    for role in [Role::Traction, Role::Steering, Role::Crane] {
        let targets = c.channels_with_role(role);
        if !targets.is_empty() {
            check_direction(s, &Intent::Progressive { role, positive: true }, &targets)?;
        }
    }
    Ok(())
}

/// Les moteurs réagissent à la manette, avec affichage des sorties.
fn live_test(s: &mut Session) -> Result<()> {
    // Le mode exclusif doit être relâché pour que les moteurs réagissent.
    s.release_learner();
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
    println!(
        "{}",
        tr!(
            "Les moteurs réagissent à la manette. Entrée pour terminer l'essai.",
            "Motors react to the controller. Enter to end the trial."
        )
    );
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
    Ok(())
}

/// Combinaison « profil suivant / précédent ».
pub fn profile_switch(s: &mut Session) -> Result<()> {
    ui::info(tr!(
        "combinaison : maintenir une commande (ex. bouton Xbox) et appuyer sur une autre",
        "combination: hold one control (e.g. Xbox button) and press another"
    ));
    let (m, lm) = s.learn(tr!(
        "Appuyer sur la commande À MAINTENIR (ex. bouton Xbox)…",
        "Press the control to HOLD (e.g. Xbox button)…"
    ))?;
    let (n, _) = s.learn(tr!(
        "Commande « profil SUIVANT » (ex. croix droite)…",
        "“NEXT profile” control (e.g. D-pad right)…"
    ))?;
    let (p, _) = s.learn(tr!(
        "Commande « profil PRÉCÉDENT » (ex. croix gauche)…",
        "“PREVIOUS profile” control (e.g. D-pad left)…"
    ))?;
    let alias = m.split(':').next().unwrap_or("any").to_string();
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
    ui::ok(trf!(
        "profil suivant : {}, précédent : {}",
        "next profile: {}, previous: {}",
        describe::input(&next),
        describe::input(&prev)
    ));
    Ok(())
}

/// Pour `brickctl binding add` : une commande, puis son action.
pub fn add_one(s: &mut Session) -> Result<()> {
    let l = s.learner()?.ask(
        tr!(
            "Appuyer sur la commande à associer…",
            "Press the control to bind…"
        ),
        None,
    )?;
    let alias = s.ensure_controller(&l)?;
    let input = format!("{alias}:{}", l.control);
    assign(s, &input, &l, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use brick_core::i18n::{Lang, set_thread};

    #[test]
    fn rendu_modele_train() {
        set_thread(Some(Lang::Fr));
        crate::ui::set_color(false);
        let c = brick_core::config::parse_creation(
            r#"
name = "t"
[hubs.city]
type = "lego-city"
address = "90:84:2B:00:00:01"
[hubs.city.channels]
A = { kind = "motor" }
B = { kind = "light" }
[controllers.pad1]
mac = "44:16:22:00:00:01"
"#,
        )
        .unwrap();
        let b = templates::propose("train", &c, "pad1", false, None).unwrap();
        let out = render(&c, "pad1", &b);
        println!("{out}");
        let rt = out.lines().find(|l| l.starts_with("LT")).unwrap();
        assert!(rt.contains("reculer progressivement"), "{rt}");
        assert!(rt.contains("avancer progressivement"), "{rt}");
        assert!(out.contains("ARRÊT GÉNÉRAL"));
    }
}
