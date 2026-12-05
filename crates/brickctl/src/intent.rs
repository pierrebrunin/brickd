//! Ce que l'utilisateur veut faire d'une commande (« avancer
//! progressivement », « allumer les lumières »…), traduit en association,
//! puis essayé tout de suite sur le matériel.

use crate::{client, ui};
use anyhow::Result;
use brick_core::config::{Action, Binding, Creation, Curve, Mode, Range, Role, Targets};
use brick_core::controls::ControlKind;
use brick_core::ipc::{HubTest, method};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Proportionnel, dans un seul sens (gâchette, ou stick poussé d'un côté).
    Progressive {
        role: Role,
        positive: bool,
    },
    /// Proportionnel, les deux sens du stick.
    BothWays {
        role: Role,
    },
    /// Tant que la commande est appuyée.
    Hold {
        role: Role,
        positive: bool,
    },
    StepUp,
    StepDown,
    Stop {
        role: Role,
    },
    LightsToggle,
    LightsBrighter,
    LightsDimmer,
    StopAll,
    ProfileNext,
    ProfilePrev,
    Sequence(String),
}

/// Groupe du premier menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Group {
    Role(Role),
    General,
}

impl Group {
    pub fn label(self) -> String {
        match self {
            Group::Role(Role::Traction) => {
                tr!("la traction (avancer, reculer)", "traction (forward, reverse)").into()
            }
            Group::Role(Role::Lights) => tr!("les lumières", "the lights").into(),
            Group::Role(Role::Steering) => tr!("la direction", "the steering").into(),
            Group::Role(Role::Crane) => tr!("la grue (monter, descendre)", "the crane (raise, lower)").into(),
            Group::General => tr!(
                "arrêt général, profils, séquences",
                "emergency stop, profiles, sequences"
            )
            .into(),
        }
    }
}

impl Intent {
    pub fn label(&self) -> String {
        use Intent::*;
        let s = match self {
            Progressive {
                role: Role::Traction,
                positive: true,
            } => {
                tr!("avancer progressivement", "go forward progressively")
            }
            Progressive {
                role: Role::Traction,
                positive: false,
            } => {
                tr!("reculer progressivement", "reverse progressively")
            }
            Progressive {
                role: Role::Steering,
                positive: true,
            } => {
                tr!("tourner à droite progressivement", "turn right progressively")
            }
            Progressive {
                role: Role::Steering,
                positive: false,
            } => {
                tr!("tourner à gauche progressivement", "turn left progressively")
            }
            Progressive {
                role: Role::Crane,
                positive: true,
            } => {
                tr!("monter progressivement", "raise progressively")
            }
            Progressive {
                role: Role::Crane,
                positive: false,
            } => {
                tr!("descendre progressivement", "lower progressively")
            }
            Progressive {
                role: Role::Lights, ..
            } => {
                tr!("intensité selon la commande", "brightness follows the control")
            }
            BothWays { role: Role::Traction } => tr!(
                "avancer et reculer (les deux sens du stick)",
                "forward and reverse (both stick directions)"
            ),
            BothWays { role: Role::Steering } => {
                tr!("tourner à gauche et à droite", "steer left and right")
            }
            BothWays { role: Role::Crane } => tr!("monter et descendre", "raise and lower"),
            BothWays { role: Role::Lights } => {
                tr!("intensité selon la commande", "brightness follows the control")
            }
            Hold {
                role: Role::Traction,
                positive: true,
            } => {
                tr!("avancer tant qu'appuyé", "go forward while pressed")
            }
            Hold {
                role: Role::Traction,
                positive: false,
            } => {
                tr!("reculer tant qu'appuyé", "reverse while pressed")
            }
            Hold {
                role: Role::Steering,
                positive: true,
            } => {
                tr!("tourner à droite tant qu'appuyé", "turn right while pressed")
            }
            Hold {
                role: Role::Steering,
                positive: false,
            } => {
                tr!("tourner à gauche tant qu'appuyé", "turn left while pressed")
            }
            Hold {
                role: Role::Crane,
                positive: true,
            } => {
                tr!("monter tant qu'appuyé", "raise while pressed")
            }
            Hold {
                role: Role::Crane,
                positive: false,
            } => {
                tr!("descendre tant qu'appuyé", "lower while pressed")
            }
            Hold {
                role: Role::Lights, ..
            } => {
                tr!("allumées tant qu'appuyé", "on while pressed")
            }
            StepUp => tr!("accélérer d'un cran", "speed up one step"),
            StepDown => tr!(
                "ralentir d'un cran (puis reculer)",
                "slow down one step (then reverse)"
            ),
            Stop { role: Role::Traction } => tr!("arrêter le train", "stop the train"),
            Stop { role: Role::Crane } => tr!("arrêter la grue", "stop the crane"),
            Stop { .. } => tr!("arrêter", "stop"),
            LightsToggle => tr!("allumer / éteindre", "on / off"),
            LightsBrighter => tr!("plus fort", "brighter"),
            LightsDimmer => tr!("moins fort", "dimmer"),
            StopAll => tr!(
                "ARRÊT GÉNÉRAL (tout s'arrête)",
                "EMERGENCY STOP (everything stops)"
            ),
            ProfileNext => tr!("profil suivant", "next profile"),
            ProfilePrev => tr!("profil précédent", "previous profile"),
            Sequence(name) => return trf!("lancer la séquence « {name} »", "start sequence “{name}”"),
        };
        s.to_string()
    }

    /// Rôle des sorties pilotées, s'il y en a.
    pub fn role(&self) -> Option<Role> {
        use Intent::*;
        match self {
            Progressive { role, .. } | BothWays { role } | Hold { role, .. } | Stop { role } => Some(*role),
            StepUp | StepDown => Some(Role::Traction),
            LightsToggle | LightsBrighter | LightsDimmer => Some(Role::Lights),
            StopAll | ProfileNext | ProfilePrev | Sequence(_) => None,
        }
    }

    /// Association correspondante. `pushed` : sens dans lequel le stick a
    /// été poussé pendant l'apprentissage (sans effet pour les boutons).
    pub fn binding(
        &self,
        input: &str,
        kind: ControlKind,
        pushed: f32,
        targets: Vec<String>,
        steps: u32,
    ) -> Binding {
        use Intent::*;
        let target = if targets.len() == 1 {
            Targets::One(targets[0].clone())
        } else {
            Targets::Many(targets)
        };
        let curve = |role: Role| match role {
            Role::Traction | Role::Crane => Some(Curve::Exponential),
            _ => None,
        };
        let one_side = if kind == ControlKind::Stick && pushed < 0.0 {
            Range::Negative
        } else {
            Range::Positive
        };
        let mut b = Binding {
            input: input.to_string(),
            ..Default::default()
        };
        match self {
            Progressive { role, positive } => {
                b.target = target;
                b.mode = Some(Mode::Axis);
                b.range = Some(one_side);
                b.invert = !positive;
                b.curve = curve(*role);
            }
            BothWays { role } => {
                b.target = target;
                b.mode = Some(Mode::Axis);
                b.curve = curve(*role);
            }
            Hold { role, positive } => {
                let power = match role {
                    Role::Traction => 50.0,
                    Role::Crane => 60.0,
                    _ => 100.0,
                };
                b.target = target;
                b.mode = Some(Mode::Button);
                b.value = Some(if *positive { power } else { -power });
            }
            StepUp | StepDown => {
                b.target = target;
                b.mode = Some(Mode::TrainStep);
                b.step = Some(if *self == StepUp { 1.0 } else { -1.0 });
                b.steps = Some(steps);
            }
            Stop { .. } => {
                b.target = target;
                b.action = Some(Action::Stop);
            }
            LightsToggle => {
                b.target = target;
                b.mode = Some(Mode::Toggle);
                b.value = Some(100.0);
            }
            LightsBrighter | LightsDimmer => {
                b.target = target;
                b.mode = Some(Mode::Step);
                b.step = Some(if *self == LightsBrighter { 20.0 } else { -20.0 });
            }
            StopAll => b.action = Some(Action::StopAll),
            ProfileNext => b.action = Some(Action::ProfileNext),
            ProfilePrev => b.action = Some(Action::ProfilePrev),
            Sequence(name) => {
                b.action = Some(Action::Sequence);
                b.sequence = Some(name.clone());
            }
        }
        b
    }
}

/// Groupes proposés pour cette création.
pub fn groups(c: &Creation) -> Vec<Group> {
    let mut g: Vec<Group> = c.roles().into_iter().map(Group::Role).collect();
    g.push(Group::General);
    g
}

/// Actions proposées pour un groupe et un type de commande.
pub fn choices(group: Group, kind: ControlKind, c: &Creation) -> Vec<Intent> {
    use ControlKind::*;
    use Intent::*;
    let stick = kind == Stick;
    let trigger = kind == Trigger;
    let press = kind != Stick; // boutons et gâchettes
    let mut v = vec![];
    match group {
        Group::Role(role @ Role::Traction) => {
            if stick {
                v.push(BothWays { role });
            }
            if stick || trigger {
                v.push(Progressive { role, positive: true });
                v.push(Progressive {
                    role,
                    positive: false,
                });
            }
            if press {
                v.extend([StepUp, StepDown]);
                v.push(Hold { role, positive: true });
                v.push(Hold {
                    role,
                    positive: false,
                });
                v.push(Stop { role });
            }
        }
        Group::Role(role @ Role::Lights) => {
            if press {
                v.extend([LightsToggle, LightsBrighter, LightsDimmer]);
                v.push(Hold { role, positive: true });
            }
            if stick || trigger {
                v.push(Progressive { role, positive: true });
            }
        }
        Group::Role(role @ (Role::Steering | Role::Crane)) => {
            if stick {
                v.push(BothWays { role });
            }
            if trigger {
                v.push(Progressive { role, positive: true });
                v.push(Progressive {
                    role,
                    positive: false,
                });
            }
            if press {
                v.push(Hold { role, positive: true });
                v.push(Hold {
                    role,
                    positive: false,
                });
            }
            if press && role == Role::Crane {
                v.push(Stop { role });
            }
        }
        Group::General => {
            if press {
                v.push(StopAll);
                v.push(ProfileNext);
                v.push(ProfilePrev);
                for name in c.sequences.keys() {
                    v.push(Sequence(name.clone()));
                }
            }
        }
    }
    v
}

/// Essai d'une sortie : valeur (%) et question à poser.
fn trial(intent: &Intent) -> Option<(f32, String)> {
    use Intent::*;
    let q = |s: &str| Some(s.to_string());
    let (value, question) = match intent {
        Progressive { role, positive } | Hold { role, positive } => {
            let v = if *positive { 50.0 } else { -50.0 };
            (v, question(*role, *positive)?)
        }
        BothWays { role } => (50.0, question(*role, true)?),
        StepUp => (40.0, question(Role::Traction, true)?),
        LightsToggle | LightsBrighter => (
            100.0,
            q(tr!(
                "Les lumières se sont-elles allumées ?",
                "Did the lights come on?"
            ))?,
        ),
        _ => return None,
    };
    Some((value, question))
}

fn question(role: Role, positive: bool) -> Option<String> {
    let s = match (role, positive) {
        (Role::Traction, true) => tr!("Le modèle a-t-il avancé ?", "Did the model go forward?"),
        (Role::Traction, false) => tr!("Le modèle a-t-il reculé ?", "Did the model reverse?"),
        (Role::Steering, true) => tr!("La direction a-t-elle tourné à droite ?", "Did it steer right?"),
        (Role::Steering, false) => tr!("La direction a-t-elle tourné à gauche ?", "Did it steer left?"),
        (Role::Crane, true) => tr!("La grue est-elle montée ?", "Did the crane go up?"),
        (Role::Crane, false) => tr!("La grue est-elle descendue ?", "Did the crane go down?"),
        (Role::Lights, _) => tr!("Les lumières se sont-elles allumées ?", "Did the lights come on?"),
    };
    Some(s.to_string())
}

/// Résultat d'un essai, pour une sortie.
pub enum Trial {
    Ok,
    /// Le moteur tourne à l'envers : inverser le canal.
    Reversed(String),
    Skipped,
}

/// Fait l'essai sur chaque sortie visée et demande si c'est le bon sens.
pub fn try_it(intent: &Intent, targets: &[String], c: &Creation) -> Result<Vec<Trial>> {
    let Some((value, question)) = trial(intent) else {
        return Ok(vec![]);
    };
    let mut out = vec![];
    for t in targets {
        let Some((hub, port)) = t.split_once(':') else {
            continue;
        };
        let Some(address) = c.hubs.get(hub).and_then(|h| h.address.clone()) else {
            continue;
        };
        let ch = c.channel_config(t);
        // L'essai passe outre le mapping : l'inversion du canal s'applique ici.
        let v = if ch.is_some_and(|ch| ch.invert) {
            -value
        } else {
            value
        };
        ui::info(trf!("essai : {t}…", "trial: {t}…"));
        let r: Result<serde_json::Value> = client::call(
            method::HUB_TEST,
            HubTest {
                address,
                port: port.to_string(),
                value: v,
                duration_ms: 1000,
            },
        );
        if let Err(e) = r {
            ui::warn(trf!("essai impossible : {e:#}", "trial failed: {e:#}"));
            out.push(Trial::Skipped);
            continue;
        }
        std::thread::sleep(Duration::from_millis(1100));
        let lights = intent.role() == Some(Role::Lights);
        let mut opts = vec![tr!("oui", "yes")];
        if !lights {
            opts.push(tr!("non, dans l'autre sens", "no, the other way"));
        }
        opts.push(tr!("rien ne s'est passé", "nothing happened"));
        let i = ui::pick_index(&question, opts.clone(), 0)?;
        out.push(match (i, lights) {
            (0, _) => Trial::Ok,
            (1, false) => Trial::Reversed(t.clone()),
            _ => {
                ui::warn(tr!(
                    "vérifier le branchement et que le hub est connecté (`brickctl status`)",
                    "check the wiring and that the hub is connected (`brickctl status`)"
                ));
                Trial::Skipped
            }
        });
    }
    Ok(out)
}
