//! Modèles de mapping : une disposition complète proposée d'un coup, à
//! partir des rôles des sorties (traction, lumières, direction, grue).

use crate::intent::Intent;
use anyhow::{Result, bail};
use brick_core::config::{Binding, Creation, Role};
use brick_core::controls;

/// Modèles : (nom, description).
pub fn list() -> [(&'static str, &'static str); 3] {
    [
        (
            "train",
            tr!(
                "train : gâchettes avant/arrière, crans, arrêt du train, arrêt général, lumières",
                "train: forward/reverse triggers, steps, train stop, emergency stop, lights"
            ),
        ),
        (
            "voiture",
            tr!(
                "voiture : avancer/reculer aux gâchettes, direction au stick gauche",
                "car: forward/reverse with the triggers, steering with the left stick"
            ),
        ),
        (
            "chenille",
            tr!(
                "engin à chenilles : un stick par chenille",
                "tracked vehicle: one stick per track"
            ),
        ),
    ]
}

/// Chenilles gauche et droite (canaux de traction).
pub struct Tracks {
    pub left: String,
    pub right: String,
}

struct Builder<'a> {
    c: &'a Creation,
    alias: &'a str,
    out: Vec<Binding>,
}

impl Builder<'_> {
    fn add(&mut self, control: &str, intent: Intent) {
        let targets = intent
            .role()
            .map(|r| self.c.channels_with_role(r))
            .unwrap_or_default();
        self.add_to(control, intent, targets);
    }

    fn add_to(&mut self, control: &str, intent: Intent, targets: Vec<String>) {
        if intent.role().is_some() && targets.is_empty() {
            return;
        }
        let input = format!("{}:{control}", self.alias);
        let kind = controls::kind(control);
        self.out.push(intent.binding(&input, kind, 1.0, targets, 5));
    }

    fn has(&self, r: Role) -> bool {
        !self.c.channels_with_role(r).is_empty()
    }
}

/// Associations proposées par un modèle. `remote` : télécommande LEGO
/// 88010 au lieu d'une manette.
pub fn propose(
    name: &str,
    c: &Creation,
    alias: &str,
    remote: bool,
    tracks: Option<&Tracks>,
) -> Result<Vec<Binding>> {
    use Intent::*;
    let mut b = Builder {
        c,
        alias,
        out: vec![],
    };
    if !b.has(Role::Traction) {
        bail!(
            "{}",
            tr!(
                "aucune sortie de traction dans la création (`brickctl hub add`)",
                "no traction output in the creation (`brickctl hub add`)"
            )
        );
    }
    let t = Role::Traction;
    match (name, remote) {
        ("train", false) => {
            b.add(
                "RT",
                Progressive {
                    role: t,
                    positive: true,
                },
            );
            b.add(
                "LT",
                Progressive {
                    role: t,
                    positive: false,
                },
            );
            b.add("RB", StepUp);
            b.add("LB", StepDown);
            b.add("X", Stop { role: t });
            b.add("Y", StopAll);
            b.add("A", LightsToggle);
            b.add("DPad_Up", LightsBrighter);
            b.add("DPad_Down", LightsDimmer);
            b.add("LS_X", BothWays { role: Role::Steering });
            b.add("RS_Y", BothWays { role: Role::Crane });
        }
        ("voiture", false) => {
            b.add(
                "RT",
                Progressive {
                    role: t,
                    positive: true,
                },
            );
            b.add(
                "LT",
                Progressive {
                    role: t,
                    positive: false,
                },
            );
            b.add("LS_X", BothWays { role: Role::Steering });
            b.add("X", Stop { role: t });
            b.add("Y", StopAll);
            b.add("A", LightsToggle);
            b.add("RS_Y", BothWays { role: Role::Crane });
        }
        ("chenille", false) => {
            let Some(tr) = tracks else { bail!("{}", need_two()) };
            b.add_to("LS_Y", BothWays { role: t }, vec![tr.left.clone()]);
            b.add_to("RS_Y", BothWays { role: t }, vec![tr.right.clone()]);
            b.add("X", Stop { role: t });
            b.add("Y", StopAll);
            b.add("A", LightsToggle);
            b.add(
                "RT",
                Progressive {
                    role: Role::Crane,
                    positive: true,
                },
            );
            b.add(
                "LT",
                Progressive {
                    role: Role::Crane,
                    positive: false,
                },
            );
        }
        ("train", true) => {
            b.add("L_Plus", StepUp);
            b.add("L_Minus", StepDown);
            b.add("L_Stop", Stop { role: t });
            if b.has(Role::Lights) {
                b.add("R_Plus", LightsBrighter);
                b.add("R_Minus", LightsDimmer);
                b.add("R_Stop", LightsToggle);
            } else {
                b.add(
                    "R_Plus",
                    Hold {
                        role: Role::Crane,
                        positive: true,
                    },
                );
                b.add(
                    "R_Minus",
                    Hold {
                        role: Role::Crane,
                        positive: false,
                    },
                );
            }
            b.add("Green", StopAll);
        }
        ("voiture", true) => {
            b.add(
                "L_Plus",
                Hold {
                    role: t,
                    positive: true,
                },
            );
            b.add(
                "L_Minus",
                Hold {
                    role: t,
                    positive: false,
                },
            );
            b.add("L_Stop", Stop { role: t });
            b.add(
                "R_Plus",
                Hold {
                    role: Role::Steering,
                    positive: true,
                },
            );
            b.add(
                "R_Minus",
                Hold {
                    role: Role::Steering,
                    positive: false,
                },
            );
            b.add("R_Stop", LightsToggle);
            b.add("Green", StopAll);
        }
        ("chenille", true) => {
            let Some(tr) = tracks else { bail!("{}", need_two()) };
            for (side, ch) in [("L", &tr.left), ("R", &tr.right)] {
                b.add_to(
                    &format!("{side}_Plus"),
                    Hold {
                        role: t,
                        positive: true,
                    },
                    vec![ch.clone()],
                );
                b.add_to(
                    &format!("{side}_Minus"),
                    Hold {
                        role: t,
                        positive: false,
                    },
                    vec![ch.clone()],
                );
                b.add_to(&format!("{side}_Stop"), Stop { role: t }, vec![ch.clone()]);
            }
            b.add("Green", StopAll);
        }
        (other, _) => bail!(
            "{}",
            trf!(
                "modèle inconnu : {other} (train, voiture, chenille)",
                "unknown template: {other} (train, voiture, chenille)"
            )
        ),
    }
    Ok(b.out)
}

fn need_two() -> &'static str {
    tr!(
        "il faut deux sorties de traction (une par chenille)",
        "two traction outputs are needed (one per track)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creation(extra: &str) -> Creation {
        brick_core::config::parse_creation(&format!(
            r#"
name = "t"
[hubs.city]
type = "lego-city"
address = "90:84:2B:00:00:01"
[hubs.city.channels]
A = {{ kind = "motor" }}
{extra}
[controllers.pad1]
mac = "44:16:22:00:00:01"
"#
        ))
        .unwrap()
    }

    #[test]
    fn train_sans_lumieres() {
        let c = creation("");
        let v = propose("train", &c, "pad1", false, None).unwrap();
        let inputs: Vec<&str> = v.iter().map(|b| b.input.as_str()).collect();
        assert_eq!(
            inputs,
            ["pad1:RT", "pad1:LT", "pad1:RB", "pad1:LB", "pad1:X", "pad1:Y"]
        );
        assert!(v[1].invert);
    }

    #[test]
    fn train_avec_lumieres_valide() {
        let c = creation(r#"B = { kind = "light" }"#);
        let v = propose("train", &c, "pad1", false, None).unwrap();
        assert_eq!(v.len(), 9);
        // Les associations proposées passent la validation de la création.
        let mut c2 = c.clone();
        c2.profiles.insert(
            "p".into(),
            brick_core::config::Profile {
                default: true,
                bindings: v,
                ..Default::default()
            },
        );
        let errors: Vec<_> = c2.validate().into_iter().filter(|i| i.error).collect();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn chenille_demande_deux_tractions() {
        let c = creation("");
        assert!(propose("chenille", &c, "pad1", false, None).is_err());
    }
}
