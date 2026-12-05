//! Noms normalisés des commandes de manette, et traduction des codes evdev.
//!
//! Les noms suivent la disposition Xbox, par position : `A` est toujours le
//! bouton du bas, `B` celui de droite, `X` celui de gauche, `Y` celui du haut.
//! Sur une manette PlayStation, `A` = croix, `B` = rond, `X` = carré,
//! `Y` = triangle.
//!
//! Valeurs normalisées :
//! - bouton : 0.0 (relâché) ou 1.0 (appuyé) ;
//! - stick : -1.0..1.0, **haut et droite positifs** ;
//! - gâchette : 0.0..1.0.

use std::collections::HashMap;

/// Nature d'une commande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    Button,
    /// Axe centré (-1..1).
    Stick,
    /// Axe à un seul sens (0..1).
    Trigger,
}

pub const BUTTONS: &[&str] = &[
    "A",
    "B",
    "X",
    "Y",
    "LB",
    "RB",
    "LS",
    "RS",
    "Start",
    "Back",
    "Guide",
    "Share",
    "DPad_Up",
    "DPad_Down",
    "DPad_Left",
    "DPad_Right",
];
pub const STICKS: &[&str] = &["LS_X", "LS_Y", "RS_X", "RS_Y"];
pub const TRIGGERS: &[&str] = &["LT", "RT"];
/// Boutons de la télécommande LEGO Powered Up 88010.
pub const REMOTE_BUTTONS: &[&str] = &[
    "L_Plus", "L_Stop", "L_Minus", "R_Plus", "R_Stop", "R_Minus", "Green",
];

/// Nature d'une commande d'après son nom.
pub fn kind(name: &str) -> ControlKind {
    if STICKS.contains(&name) || name.starts_with("raw:abs:") {
        ControlKind::Stick
    } else if TRIGGERS.contains(&name) {
        ControlKind::Trigger
    } else {
        ControlKind::Button
    }
}

/// Le nom est-il connu (ou un nom brut valide) ?
pub fn is_known(name: &str) -> bool {
    BUTTONS.contains(&name)
        || STICKS.contains(&name)
        || TRIGGERS.contains(&name)
        || REMOTE_BUTTONS.contains(&name)
        || name.starts_with("raw:key:")
        || name.starts_with("raw:abs:")
}

/// Libellé lisible en français.
pub fn label(name: &str) -> String {
    let s = match name {
        "A" | "B" | "X" | "Y" => return trf!("bouton {name}", "{name} button"),
        "LB" => tr!("bouton LB (épaule gauche)", "LB button (left shoulder)"),
        "RB" => tr!("bouton RB (épaule droite)", "RB button (right shoulder)"),
        "LT" => tr!("gâchette gauche LT", "left trigger LT"),
        "RT" => tr!("gâchette droite RT", "right trigger RT"),
        "LS" => tr!("clic du stick gauche", "left stick click"),
        "RS" => tr!("clic du stick droit", "right stick click"),
        "LS_X" => tr!("stick gauche, horizontal", "left stick, horizontal"),
        "LS_Y" => tr!("stick gauche, vertical", "left stick, vertical"),
        "RS_X" => tr!("stick droit, horizontal", "right stick, horizontal"),
        "RS_Y" => tr!("stick droit, vertical", "right stick, vertical"),
        "Start" => tr!("bouton Menu (Start)", "Menu button (Start)"),
        "Back" => tr!("bouton Affichage (Back)", "View button (Back)"),
        "Guide" => tr!("bouton Xbox (Guide)", "Xbox button (Guide)"),
        "Share" => tr!("bouton Partage", "Share button"),
        "DPad_Up" => tr!("croix : haut", "D-pad: up"),
        "DPad_Down" => tr!("croix : bas", "D-pad: down"),
        "DPad_Left" => tr!("croix : gauche", "D-pad: left"),
        "DPad_Right" => tr!("croix : droite", "D-pad: right"),
        "L_Plus" => tr!("télécommande : + gauche", "remote: left +"),
        "L_Minus" => tr!("télécommande : − gauche", "remote: left −"),
        "L_Stop" => tr!("télécommande : stop gauche", "remote: left stop"),
        "R_Plus" => tr!("télécommande : + droite", "remote: right +"),
        "R_Minus" => tr!("télécommande : − droite", "remote: right −"),
        "R_Stop" => tr!("télécommande : stop droite", "remote: right stop"),
        "Green" => tr!("télécommande : bouton vert", "remote: green button"),
        other => return other.to_string(),
    };
    s.to_string()
}

// Codes evdev (linux/input-event-codes.h).
pub mod code {
    pub const BTN_JOYSTICK: u16 = 0x120;
    pub const BTN_SOUTH: u16 = 0x130;
    pub const BTN_EAST: u16 = 0x131;
    pub const BTN_NORTH: u16 = 0x133;
    pub const BTN_WEST: u16 = 0x134;
    pub const BTN_TL: u16 = 0x136;
    pub const BTN_TR: u16 = 0x137;
    pub const BTN_TL2: u16 = 0x138;
    pub const BTN_TR2: u16 = 0x139;
    pub const BTN_Z: u16 = 0x135;
    pub const BTN_SELECT: u16 = 0x13a;
    pub const BTN_START: u16 = 0x13b;
    pub const BTN_MODE: u16 = 0x13c;
    pub const BTN_THUMBL: u16 = 0x13d;
    pub const BTN_THUMBR: u16 = 0x13e;
    pub const BTN_DPAD_UP: u16 = 0x220;
    pub const BTN_DPAD_DOWN: u16 = 0x221;
    pub const BTN_DPAD_LEFT: u16 = 0x222;
    pub const BTN_DPAD_RIGHT: u16 = 0x223;
    pub const KEY_MENU: u16 = 139;
    pub const KEY_BACK: u16 = 158;
    pub const KEY_RECORD: u16 = 167;
    pub const KEY_HOMEPAGE: u16 = 172;

    pub const ABS_X: u16 = 0x00;
    pub const ABS_Y: u16 = 0x01;
    pub const ABS_Z: u16 = 0x02;
    pub const ABS_RX: u16 = 0x03;
    pub const ABS_RY: u16 = 0x04;
    pub const ABS_RZ: u16 = 0x05;
    pub const ABS_GAS: u16 = 0x09;
    pub const ABS_BRAKE: u16 = 0x0a;
    pub const ABS_HAT0X: u16 = 0x10;
    pub const ABS_HAT0Y: u16 = 0x11;
}

/// Plage d'un axe evdev.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbsRange {
    pub min: i32,
    pub max: i32,
    pub flat: i32,
}

/// Description d'un périphérique evdev, indépendante de la crate evdev.
#[derive(Debug, Clone, Default)]
pub struct DeviceDesc {
    pub vendor: u16,
    pub product: u16,
    pub keys: Vec<u16>,
    pub abs: Vec<(u16, AbsRange)>,
}

impl DeviceDesc {
    pub fn has_key(&self, k: u16) -> bool {
        self.keys.contains(&k)
    }
    pub fn has_abs(&self, a: u16) -> bool {
        self.abs.iter().any(|(c, _)| *c == a)
    }
    /// Le périphérique est-il un clavier (touches A, Z et Entrée) ?
    pub fn is_keyboard(&self) -> bool {
        // KEY_Q = 16, KEY_A = 30, KEY_ENTER = 28 ; KEY_KP0 = 82 pour les pavés numériques.
        (self.has_key(16) && self.has_key(30) && self.has_key(28)) || (self.has_key(82) && self.has_key(96))
    }

    /// Le périphérique ressemble-t-il à une manette de jeu ?
    pub fn is_gamepad(&self) -> bool {
        let gamepad_buttons = self.has_key(code::BTN_SOUTH);
        let joystick = self
            .keys
            .iter()
            .any(|k| (code::BTN_JOYSTICK..code::BTN_JOYSTICK + 16).contains(k))
            && self.has_abs(code::ABS_X);
        gamepad_buttons || joystick
    }
}

/// Ce que produit un axe evdev.
#[derive(Debug, Clone, PartialEq)]
pub enum AxisRole {
    Stick {
        name: String,
        invert: bool,
    },
    Trigger {
        name: String,
    },
    /// Croix directionnelle en axe (-1 = gauche/haut, 1 = droite/bas).
    HatX,
    HatY,
}

/// Événement normalisé produit à partir d'un événement evdev.
#[derive(Debug, Clone, PartialEq)]
pub struct Normalized {
    pub control: String,
    pub value: f32,
}

/// Table de correspondance d'un périphérique.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub keys: HashMap<u16, String>,
    pub axes: HashMap<u16, (AxisRole, AbsRange)>,
}

/// Fabricants dont les pilotes numérotent X/Y à la manière Xbox
/// (code 0x133 = X à gauche, 0x134 = Y en haut).
fn xbox_style(vendor: u16) -> bool {
    matches!(
        vendor,
        0x045e // Microsoft (dont les 8BitDo en mode X-input)
        | 0x0e6f // PDP
        | 0x24c6 // PowerA
        | 0x20d6 // PowerA / BDA
        | 0x0f0d // Hori
    )
}

impl Layout {
    /// Construit la table d'un périphérique. Couvre les pilotes `xpad`,
    /// `xpadneo`, `hid-microsoft`/`hid-generic` (Xbox en BLE),
    /// `hid-playstation`, `hid-sony`, `hid-nintendo` et les manettes HID
    /// génériques. Les codes inconnus restent accessibles sous un nom brut.
    pub fn for_device(d: &DeviceDesc) -> Layout {
        use code::*;
        let mut keys: HashMap<u16, String> = HashMap::new();
        let xbox = xbox_style(d.vendor);
        let face = [
            (BTN_SOUTH, "A"),
            (BTN_EAST, "B"),
            (BTN_NORTH, if xbox { "X" } else { "Y" }),
            (BTN_WEST, if xbox { "Y" } else { "X" }),
            (BTN_TL, "LB"),
            (BTN_TR, "RB"),
            (BTN_SELECT, "Back"),
            (BTN_START, "Start"),
            (BTN_MODE, "Guide"),
            (BTN_THUMBL, "LS"),
            (BTN_THUMBR, "RS"),
            (BTN_DPAD_UP, "DPad_Up"),
            (BTN_DPAD_DOWN, "DPad_Down"),
            (BTN_DPAD_LEFT, "DPad_Left"),
            (BTN_DPAD_RIGHT, "DPad_Right"),
            (KEY_BACK, "Back"),
            (KEY_MENU, "Start"),
            (KEY_HOMEPAGE, "Guide"),
            (KEY_RECORD, "Share"),
        ];
        for (c, n) in face {
            if d.has_key(c) {
                keys.insert(c, n.to_string());
            }
        }
        // Nintendo (hid-nintendo) : le bouton Capture arrive en BTN_Z.
        if d.vendor == 0x057e && d.has_key(BTN_Z) {
            keys.insert(BTN_Z, "Share".into());
        }

        let range = |a: u16| d.abs.iter().find(|(c, _)| *c == a).map(|(_, r)| *r);
        let mut axes: HashMap<u16, (AxisRole, AbsRange)> = HashMap::new();
        let mut put = |a: u16, role: AxisRole| {
            if let Some(r) = range(a) {
                axes.insert(a, (role, r));
            }
        };
        let stick = |n: &str, invert: bool| AxisRole::Stick {
            name: n.into(),
            invert,
        };
        let trigger = |n: &str| AxisRole::Trigger { name: n.into() };

        put(ABS_X, stick("LS_X", false));
        put(ABS_Y, stick("LS_Y", true));
        put(ABS_HAT0X, AxisRole::HatX);
        put(ABS_HAT0Y, AxisRole::HatY);

        let analog_triggers = if d.has_abs(ABS_RX) {
            // xpad, xpadneo, hid-playstation, hid-nintendo
            put(ABS_RX, stick("RS_X", false));
            put(ABS_RY, stick("RS_Y", true));
            put(ABS_Z, trigger("LT"));
            put(ABS_RZ, trigger("RT"));
            d.has_abs(ABS_Z)
        } else if d.has_abs(ABS_GAS) || d.has_abs(ABS_BRAKE) {
            // Xbox en Bluetooth LE avec hid-generic / hid-microsoft
            put(ABS_Z, stick("RS_X", false));
            put(ABS_RZ, stick("RS_Y", true));
            put(ABS_BRAKE, trigger("LT"));
            put(ABS_GAS, trigger("RT"));
            true
        } else {
            // Manettes HID génériques (DirectInput)
            put(ABS_Z, stick("RS_X", false));
            put(ABS_RZ, stick("RS_Y", true));
            false
        };
        if !analog_triggers {
            if d.has_key(BTN_TL2) {
                keys.insert(BTN_TL2, "LT".into());
            }
            if d.has_key(BTN_TR2) {
                keys.insert(BTN_TR2, "RT".into());
            }
        }
        // Tout le reste reste utilisable sous un nom brut.
        for k in &d.keys {
            keys.entry(*k).or_insert_with(|| format!("raw:key:{k:#x}"));
        }
        for (a, r) in &d.abs {
            axes.entry(*a).or_insert_with(|| {
                (
                    AxisRole::Stick {
                        name: format!("raw:abs:{a:#x}"),
                        invert: false,
                    },
                    *r,
                )
            });
        }
        Layout { keys, axes }
    }

    /// Traduit un événement touche (valeur 0 / 1 / 2 = répétition).
    pub fn key(&self, code: u16, value: i32) -> Option<Normalized> {
        let name = self.keys.get(&code)?;
        Some(Normalized {
            control: name.clone(),
            value: if value != 0 { 1.0 } else { 0.0 },
        })
    }

    /// Traduit un événement axe. Une croix en axe produit deux boutons.
    pub fn abs(&self, code: u16, value: i32) -> Vec<Normalized> {
        let Some((role, r)) = self.axes.get(&code) else {
            return vec![];
        };
        match role {
            AxisRole::Stick { name, invert } => {
                let mut v = normalize_centered(value, r);
                if *invert {
                    v = -v;
                }
                vec![Normalized {
                    control: name.clone(),
                    value: v,
                }]
            }
            AxisRole::Trigger { name } => vec![Normalized {
                control: name.clone(),
                value: normalize_trigger(value, r),
            }],
            AxisRole::HatX | AxisRole::HatY => {
                let (neg, pos) = if *role == AxisRole::HatX {
                    ("DPad_Left", "DPad_Right")
                } else {
                    ("DPad_Up", "DPad_Down")
                };
                let v = normalize_centered(value, r);
                vec![
                    Normalized {
                        control: neg.into(),
                        value: (v < -0.5) as u8 as f32,
                    },
                    Normalized {
                        control: pos.into(),
                        value: (v > 0.5) as u8 as f32,
                    },
                ]
            }
        }
    }

    /// Liste des commandes disponibles (noms normalisés, sans doublons).
    pub fn controls(&self) -> Vec<String> {
        let mut v: Vec<String> = self.keys.values().cloned().collect();
        for (role, _) in self.axes.values() {
            match role {
                AxisRole::Stick { name, .. } | AxisRole::Trigger { name } => v.push(name.clone()),
                AxisRole::HatX => v.extend(["DPad_Left".into(), "DPad_Right".into()]),
                AxisRole::HatY => v.extend(["DPad_Up".into(), "DPad_Down".into()]),
            }
        }
        v.sort();
        v.dedup();
        v
    }
}

fn normalize_centered(value: i32, r: &AbsRange) -> f32 {
    let span = (r.max as f32 - r.min as f32).max(1.0);
    let center = (r.max as f32 + r.min as f32) / 2.0;
    let off = value as f32 - center;
    // Zone morte : celle du pilote, au moins 2 % de la course (certains
    // pilotes n'en déclarent pas, et le centre d'une plage paire tombe
    // entre deux valeurs).
    let flat = (r.flat as f32).max(span / 2.0 * 0.02);
    if off.abs() <= flat {
        return 0.0;
    }
    (off / (span / 2.0)).clamp(-1.0, 1.0)
}

fn normalize_trigger(value: i32, r: &AbsRange) -> f32 {
    let span = (r.max as f32 - r.min as f32).max(1.0);
    ((value - r.min) as f32 / span).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::code::*;
    use super::*;

    fn r(min: i32, max: i32) -> AbsRange {
        AbsRange { min, max, flat: 0 }
    }

    /// Manette Xbox Series en BLE (hid-generic) : sticks 0..65535,
    /// gâchettes ABS_BRAKE/ABS_GAS 0..1023, boutons à la numérotation HID.
    fn xbox_ble() -> DeviceDesc {
        DeviceDesc {
            vendor: 0x045e,
            product: 0x0b13,
            keys: vec![
                BTN_SOUTH, BTN_EAST, BTN_NORTH, BTN_WEST, BTN_TL, BTN_TR, BTN_SELECT, BTN_START, BTN_MODE,
                BTN_THUMBL, BTN_THUMBR, KEY_RECORD,
            ],
            abs: vec![
                (ABS_X, r(0, 65535)),
                (ABS_Y, r(0, 65535)),
                (ABS_Z, r(0, 65535)),
                (ABS_RZ, r(0, 65535)),
                (ABS_GAS, r(0, 1023)),
                (ABS_BRAKE, r(0, 1023)),
                (ABS_HAT0X, r(-1, 1)),
                (ABS_HAT0Y, r(-1, 1)),
            ],
        }
    }

    fn dualsense() -> DeviceDesc {
        DeviceDesc {
            vendor: 0x054c,
            product: 0x0ce6,
            keys: vec![
                BTN_SOUTH, BTN_EAST, BTN_NORTH, BTN_WEST, BTN_TL, BTN_TR, BTN_TL2, BTN_TR2,
            ],
            abs: vec![
                (ABS_X, r(0, 255)),
                (ABS_Y, r(0, 255)),
                (ABS_RX, r(0, 255)),
                (ABS_RY, r(0, 255)),
                (ABS_Z, r(0, 255)),
                (ABS_RZ, r(0, 255)),
            ],
        }
    }

    #[test]
    fn xbox_ble_boutons() {
        let d = xbox_ble();
        assert!(d.is_gamepad());
        let l = Layout::for_device(&d);
        assert_eq!(l.key(BTN_NORTH, 1).unwrap().control, "X");
        assert_eq!(l.key(BTN_WEST, 1).unwrap().control, "Y");
        assert_eq!(l.key(KEY_RECORD, 1).unwrap().control, "Share");
        assert_eq!(l.key(BTN_SOUTH, 0).unwrap().value, 0.0);
    }

    #[test]
    fn xbox_ble_axes() {
        let l = Layout::for_device(&xbox_ble());
        let rt = &l.abs(ABS_GAS, 1023)[0];
        assert_eq!((rt.control.as_str(), rt.value), ("RT", 1.0));
        let lt = &l.abs(ABS_BRAKE, 0)[0];
        assert_eq!((lt.control.as_str(), lt.value), ("LT", 0.0));
        // Stick gauche poussé vers le haut : evdev 0, normalisé +1.
        let up = &l.abs(ABS_Y, 0)[0];
        assert_eq!(up.control, "LS_Y");
        assert!((up.value - 1.0).abs() < 1e-3);
        let rx = &l.abs(ABS_Z, 65535)[0];
        assert_eq!(rx.control, "RS_X");
        assert!(rx.value > 0.99);
    }

    #[test]
    fn croix() {
        let l = Layout::for_device(&xbox_ble());
        let ev = l.abs(ABS_HAT0X, 1);
        assert_eq!(
            ev[1],
            Normalized {
                control: "DPad_Right".into(),
                value: 1.0
            }
        );
        assert_eq!(ev[0].value, 0.0);
        let ev = l.abs(ABS_HAT0Y, -1);
        assert_eq!(
            ev[0],
            Normalized {
                control: "DPad_Up".into(),
                value: 1.0
            }
        );
    }

    #[test]
    fn playstation_suit_les_positions() {
        let l = Layout::for_device(&dualsense());
        assert_eq!(l.key(BTN_NORTH, 1).unwrap().control, "Y"); // triangle
        assert_eq!(l.key(BTN_WEST, 1).unwrap().control, "X"); // carré
        assert_eq!(l.abs(ABS_Z, 255)[0].control, "LT");
        assert_eq!(l.abs(ABS_RX, 255)[0].control, "RS_X");
        // Gâchettes analogiques présentes : BTN_TL2 garde un nom brut.
        assert!(l.key(BTN_TL2, 1).unwrap().control.starts_with("raw:key:"));
    }

    #[test]
    fn noms() {
        assert_eq!(kind("LS_X"), ControlKind::Stick);
        assert_eq!(kind("RT"), ControlKind::Trigger);
        assert_eq!(kind("A"), ControlKind::Button);
        assert!(is_known("raw:key:0x2c0"));
        assert!(!is_known("Z"));
    }
}
