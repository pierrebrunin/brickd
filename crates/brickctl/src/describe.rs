//! Descriptions des associations en langage courant
//! (« avancer progressivement (max 80 %) » plutôt que
//! « city:A proportionnel, sens +, max 80 % »).

use brick_core::config::{Action, Binding, Creation, InputRef, Mode, Range, Role};
use brick_core::controls::{self, ControlKind};

/// Nom lisible d'une entrée (`pad1:LB+DPad_Up` → « LB + croix : haut »).
pub fn input(input: &str) -> String {
    match InputRef::parse(input) {
        Some(i) => {
            let mut s = String::new();
            for m in &i.modifiers {
                s.push_str(&short_control(m));
                s.push_str(" + ");
            }
            s.push_str(&short_control(&i.control));
            s
        }
        None => input.to_string(),
    }
}

/// Nom court d'une commande, pour l'écran manette.
pub fn short_control(name: &str) -> String {
    let s = match name {
        "LS_X" => tr!("stick G ↔", "L stick ↔"),
        "LS_Y" => tr!("stick G ↕", "L stick ↕"),
        "RS_X" => tr!("stick D ↔", "R stick ↔"),
        "RS_Y" => tr!("stick D ↕", "R stick ↕"),
        "LS" => tr!("clic stick G", "L stick click"),
        "RS" => tr!("clic stick D", "R stick click"),
        "DPad_Up" => tr!("croix ↑", "D-pad ↑"),
        "DPad_Down" => tr!("croix ↓", "D-pad ↓"),
        "DPad_Left" => tr!("croix ←", "D-pad ←"),
        "DPad_Right" => tr!("croix →", "D-pad →"),
        "Start" => "Menu",
        "Back" => tr!("Affichage", "View"),
        "Guide" => "Xbox",
        "Share" => tr!("Partage", "Share"),
        "L_Plus" => tr!("+ gauche", "left +"),
        "L_Minus" => tr!("− gauche", "left −"),
        "L_Stop" => tr!("stop gauche", "left stop"),
        "R_Plus" => tr!("+ droite", "right +"),
        "R_Minus" => tr!("− droite", "right −"),
        "R_Stop" => tr!("stop droite", "right stop"),
        "Green" => tr!("bouton vert", "green button"),
        other => return other.to_string(),
    };
    s.to_string()
}

/// Rôle commun à toutes les cibles, s'il y en a un.
fn common_role(b: &Binding, c: &Creation) -> Option<Role> {
    let mut role = None;
    for t in b.target.list() {
        let r = c.channel_config(t)?.effective_role();
        if role.is_some_and(|x| x != r) {
            return None;
        }
        role = Some(r);
    }
    role
}

/// Ce que désignent les cibles : « la traction », ou la liste des ports.
fn subject(b: &Binding, c: &Creation) -> String {
    let targets = b.target.list();
    match common_role(b, c) {
        Some(r) => {
            let all = c.channels_with_role(r);
            if all.len() == targets.len() {
                r.label().to_string()
            } else {
                format!("{} ({})", r.label(), targets.join(", "))
            }
        }
        None => targets.join(", "),
    }
}

/// Verbe d'un sens de mouvement, selon le rôle (`positive` : sens +).
fn verb(role: Option<Role>, positive: bool) -> &'static str {
    match (role, positive) {
        (Some(Role::Traction), true) => tr!("avancer", "go forward"),
        (Some(Role::Traction), false) => tr!("reculer", "reverse"),
        (Some(Role::Steering), true) => tr!("tourner à droite", "turn right"),
        (Some(Role::Steering), false) => tr!("tourner à gauche", "turn left"),
        (Some(Role::Crane), true) => tr!("monter la grue", "raise the crane"),
        (Some(Role::Crane), false) => tr!("descendre la grue", "lower the crane"),
        (Some(Role::Lights), true) => tr!("allumer les lumières", "turn the lights on"),
        (Some(Role::Lights), false) => tr!("éteindre les lumières", "turn the lights off"),
        (None, true) => tr!("sens +", "+ direction"),
        (None, false) => tr!("sens −", "− direction"),
    }
}

/// Les deux sens d'un stick, selon le rôle.
fn both_ways(role: Option<Role>) -> &'static str {
    match role {
        Some(Role::Traction) => tr!("avancer et reculer", "forward and reverse"),
        Some(Role::Steering) => tr!("tourner (gauche / droite)", "steer (left / right)"),
        Some(Role::Crane) => tr!("monter et descendre la grue", "raise and lower the crane"),
        Some(Role::Lights) => tr!("intensité des lumières", "lights brightness"),
        None => tr!("dans les deux sens", "both directions"),
    }
}

fn max_suffix(max: Option<f32>) -> String {
    match max {
        Some(m) if m < 100.0 => trf!(" (max {m} %)", " (max {m}%)"),
        _ => String::new(),
    }
}

/// Ce que fait une association, sans la commande.
pub fn action(b: &Binding, c: &Creation) -> String {
    let role = common_role(b, c);
    let subj = subject(b, c);
    // Précision quand seule une partie des sorties du rôle est visée.
    let detail = match role {
        Some(r) if c.channels_with_role(r).len() != b.target.list().len() => format!(" [{subj}]"),
        _ => String::new(),
    };
    if let Some(a) = b.action {
        return match a {
            Action::Stop => match role {
                Some(Role::Traction) => tr!("arrêt du train", "stop the train").to_string() + &detail,
                _ => trf!("arrêter : {subj}", "stop: {subj}"),
            },
            Action::StopAll => tr!("ARRÊT GÉNÉRAL", "EMERGENCY STOP").into(),
            Action::ProfileNext => tr!("profil suivant", "next profile").into(),
            Action::ProfilePrev => tr!("profil précédent", "previous profile").into(),
            Action::Profile => trf!(
                "profil « {} »",
                "profile “{}”",
                b.profile.clone().unwrap_or_default()
            ),
            Action::Sequence => trf!(
                "séquence « {} »",
                "sequence “{}”",
                b.sequence.clone().unwrap_or_default()
            ),
            Action::SequenceStop => tr!("arrêter les séquences", "stop sequences").into(),
        };
    }
    let control = InputRef::parse(&b.input).map(|i| i.control).unwrap_or_default();
    let mode = b.mode.unwrap_or(match controls::kind(&control) {
        ControlKind::Button => Mode::Button,
        _ => Mode::Axis,
    });
    let sign = |v: f32| (v >= 0.0) != b.invert;
    let text = match mode {
        Mode::Axis => {
            (match b.range.unwrap_or_default() {
                Range::Full => {
                    let mut s = both_ways(role).to_string();
                    if b.invert {
                        s.push_str(tr!(" (inversé)", " (reversed)"));
                    }
                    s
                }
                Range::Positive | Range::Negative => {
                    trf!("{} progressivement", "{} progressively", verb(role, !b.invert))
                }
            }) + &max_suffix(b.max)
        }
        Mode::Button => {
            let v = b.value.unwrap_or(100.0);
            match role {
                Some(Role::Lights) => {
                    tr!("lumières allumées tant qu'appuyé", "lights on while pressed").to_string()
                }
                _ => trf!(
                    "{} tant qu'appuyé ({} %)",
                    "{} while pressed ({}%)",
                    verb(role, sign(v)),
                    v.abs()
                ),
            }
        }
        Mode::Toggle => match role {
            Some(Role::Lights) => tr!("lumières marche / arrêt", "lights on / off").to_string(),
            _ => trf!(
                "marche / arrêt : {} ({} %)",
                "on / off: {} ({}%)",
                verb(role, sign(b.value.unwrap_or(100.0))),
                b.value.unwrap_or(100.0).abs()
            ),
        },
        Mode::TrainStep => {
            if sign(b.step.unwrap_or(1.0)) {
                tr!("accélérer d'un cran", "speed up one step").to_string()
            } else {
                tr!("ralentir d'un cran", "slow down one step").to_string()
            }
        }
        Mode::Step => {
            let up = sign(b.step.unwrap_or(10.0));
            match role {
                Some(Role::Lights) if up => tr!("lumières plus fort", "lights brighter").to_string(),
                Some(Role::Lights) => tr!("lumières moins fort", "lights dimmer").to_string(),
                _ => trf!(
                    "{} : {:+} % par appui",
                    "{}: {:+}% per press",
                    subj,
                    b.step.unwrap_or(10.0)
                ),
            }
        }
    };
    text + &detail
}

/// « commande → action ».
pub fn binding(b: &Binding, c: &Creation) -> String {
    format!("{} → {}", input(&b.input), action(b, c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use brick_core::i18n::{Lang, set_thread};

    fn creation() -> Creation {
        brick_core::config::parse_creation(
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
        .unwrap()
    }

    fn b(toml: &str) -> Binding {
        toml::from_str(toml).unwrap()
    }

    #[test]
    fn descriptions() {
        set_thread(Some(Lang::Fr));
        let c = creation();
        let rt = b(r#"input = "pad1:RT"
target = "city:A"
mode = "axis"
range = "positive"
max = 80"#);
        assert_eq!(binding(&rt, &c), "RT → avancer progressivement (max 80 %)");
        let lt = b(r#"input = "pad1:LT"
target = "city:A"
mode = "axis"
range = "positive"
invert = true"#);
        assert_eq!(action(&lt, &c), "reculer progressivement");
        let x = b(r#"input = "pad1:X"
target = "city:A"
action = "stop""#);
        assert_eq!(action(&x, &c), "arrêt du train");
        let a = b(r#"input = "pad1:A"
target = "city:B"
mode = "toggle""#);
        assert_eq!(action(&a, &c), "lumières marche / arrêt");
        let lb = b(r#"input = "pad1:LB"
target = "city:A"
mode = "train-step"
step = -1"#);
        assert_eq!(action(&lb, &c), "ralentir d'un cran");
        set_thread(Some(Lang::En));
        assert_eq!(binding(&rt, &c), "RT → go forward progressively (max 80%)");
    }
}
