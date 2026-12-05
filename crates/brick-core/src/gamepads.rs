//! Fiches de manettes connues, telles que le noyau Linux les présente
//! (codes evdev et plages des axes, d'après les pilotes `xpad`,
//! `hid-microsoft`/`hid-generic`, `hid-playstation`, `hid-nintendo` et les
//! manettes HID génériques). Elles servent à tester la normalisation sans
//! le matériel, et à créer des manettes virtuelles (uinput) dans les tests
//! du démon.
//!
//! Chaque fiche dit quel code produit quel bouton **par sa position
//! physique** : le bouton du bas doit toujours s'appeler `A`, celui du haut
//! `Y`, quelle que soit l'étiquette (croix, B Nintendo…).

use crate::controls::{AbsRange, DeviceDesc, code::*};

pub const BUS_USB: u16 = 0x03;
pub const BUS_BLUETOOTH: u16 = 0x05;

const BTN_TRIGGER: u16 = 0x120;
const BTN_TOUCH: u16 = 0x14a;
const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_TOOL_FINGER: u16 = 0x145;

/// Position physique d'un bouton, et nom normalisé attendu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phys {
    Bottom,
    Right,
    Left,
    Top,
    LB,
    RB,
    View,
    Menu,
    Home,
    Share,
    LS,
    RS,
}

impl Phys {
    pub fn expected(self) -> &'static str {
        match self {
            Phys::Bottom => "A",
            Phys::Right => "B",
            Phys::Left => "X",
            Phys::Top => "Y",
            Phys::LB => "LB",
            Phys::RB => "RB",
            Phys::View => "Back",
            Phys::Menu => "Start",
            Phys::Home => "Guide",
            Phys::Share => "Share",
            Phys::LS => "LS",
            Phys::RS => "RS",
        }
    }
}

/// Un stick : axes X et Y, valeur brute d'un stick poussé à fond vers la
/// droite et vers le haut.
#[derive(Debug, Clone, Copy)]
pub struct Stick {
    pub x: u16,
    pub y: u16,
    pub right: i32,
    pub up: i32,
    pub rest: i32,
}

#[derive(Debug, Clone, Copy)]
pub enum Triggers {
    /// Axes LT, RT et valeur brute à fond.
    Analog { lt: u16, rt: u16, full: i32 },
    /// Boutons (gâchettes tout ou rien).
    Digital { lt: u16, rt: u16 },
}

#[derive(Debug, Clone, Copy)]
pub enum Dpad {
    /// ABS_HAT0X / ABS_HAT0Y, -1..1.
    Hat,
    /// Quatre boutons BTN_DPAD_*.
    Buttons,
}

#[derive(Debug, Clone)]
pub struct Fixture {
    pub name: &'static str,
    pub driver: &'static str,
    pub bus: u16,
    pub desc: DeviceDesc,
    pub buttons: Vec<(Phys, u16)>,
    pub left: Stick,
    pub right: Stick,
    pub triggers: Triggers,
    pub dpad: Dpad,
    /// Les noms normalisés couvrent les modèles de mapping (A, RT, LB…).
    pub template_ready: bool,
}

fn r(min: i32, max: i32, flat: i32) -> AbsRange {
    AbsRange { min, max, flat }
}

fn hat() -> [(u16, AbsRange); 2] {
    [(ABS_HAT0X, r(-1, 1, 0)), (ABS_HAT0Y, r(-1, 1, 0))]
}

/// Boutons d'une manette au pilote xpad (Xbox 360, One, Series en USB) et
/// de l'Xbox en Bluetooth LE : 0x133 (« BTN_X ») est le bouton de gauche.
fn xbox_buttons() -> Vec<(Phys, u16)> {
    vec![
        (Phys::Bottom, BTN_SOUTH),
        (Phys::Right, BTN_EAST),
        (Phys::Left, BTN_NORTH),
        (Phys::Top, BTN_WEST),
        (Phys::LB, BTN_TL),
        (Phys::RB, BTN_TR),
        (Phys::View, BTN_SELECT),
        (Phys::Menu, BTN_START),
        (Phys::Home, BTN_MODE),
        (Phys::LS, BTN_THUMBL),
        (Phys::RS, BTN_THUMBR),
    ]
}

/// Manette au pilote xpad : sticks signés, gâchettes ABS_Z / ABS_RZ.
fn xpad(name: &'static str, vendor: u16, product: u16, trigger_max: i32, share: bool) -> Fixture {
    let mut buttons = xbox_buttons();
    if share {
        buttons.push((Phys::Share, KEY_RECORD));
    }
    let stick = r(-32768, 32767, 128);
    let mut abs = vec![
        (ABS_X, stick),
        (ABS_Y, stick),
        (ABS_RX, stick),
        (ABS_RY, stick),
        (ABS_Z, r(0, trigger_max, 0)),
        (ABS_RZ, r(0, trigger_max, 0)),
    ];
    abs.extend(hat());
    Fixture {
        name,
        driver: "xpad",
        bus: BUS_USB,
        desc: DeviceDesc {
            vendor,
            product,
            keys: buttons.iter().map(|(_, c)| *c).collect(),
            abs,
        },
        buttons,
        left: Stick {
            x: ABS_X,
            y: ABS_Y,
            right: 32767,
            up: -32768,
            rest: 0,
        },
        right: Stick {
            x: ABS_RX,
            y: ABS_RY,
            right: 32767,
            up: -32768,
            rest: 0,
        },
        triggers: Triggers::Analog {
            lt: ABS_Z,
            rt: ABS_RZ,
            full: trigger_max,
        },
        dpad: Dpad::Hat,
        template_ready: true,
    }
}

/// Manette Sony (hid-playstation) : boutons à leur position (croix en bas,
/// triangle en haut), axes 0..255, gâchettes analogiques ET boutons L2/R2.
fn playstation(name: &'static str, product: u16) -> Fixture {
    let buttons = vec![
        (Phys::Bottom, BTN_SOUTH),
        (Phys::Right, BTN_EAST),
        (Phys::Top, BTN_NORTH),
        (Phys::Left, BTN_WEST),
        (Phys::LB, BTN_TL),
        (Phys::RB, BTN_TR),
        (Phys::View, BTN_SELECT),
        (Phys::Menu, BTN_START),
        (Phys::Home, BTN_MODE),
        (Phys::LS, BTN_THUMBL),
        (Phys::RS, BTN_THUMBR),
    ];
    let mut keys: Vec<u16> = buttons.iter().map(|(_, c)| *c).collect();
    keys.extend([BTN_TL2, BTN_TR2]);
    let stick = r(0, 255, 0);
    let mut abs = vec![
        (ABS_X, stick),
        (ABS_Y, stick),
        (ABS_RX, stick),
        (ABS_RY, stick),
        (ABS_Z, stick),
        (ABS_RZ, stick),
    ];
    abs.extend(hat());
    let s = |x, y| Stick {
        x,
        y,
        right: 255,
        up: 0,
        rest: 128,
    };
    Fixture {
        name,
        driver: "hid-playstation",
        bus: BUS_BLUETOOTH,
        desc: DeviceDesc {
            vendor: 0x054c,
            product,
            keys,
            abs,
        },
        buttons,
        left: s(ABS_X, ABS_Y),
        right: s(ABS_RX, ABS_RY),
        triggers: Triggers::Analog {
            lt: ABS_Z,
            rt: ABS_RZ,
            full: 255,
        },
        dpad: Dpad::Hat,
        template_ready: true,
    }
}

/// Toutes les manettes de la table.
pub fn all() -> Vec<Fixture> {
    let stick16 = r(0, 65535, 0);
    let mut xbox_ble_abs = vec![
        (ABS_X, stick16),
        (ABS_Y, stick16),
        (ABS_Z, stick16),
        (ABS_RZ, stick16),
        (ABS_GAS, r(0, 1023, 0)),
        (ABS_BRAKE, r(0, 1023, 0)),
    ];
    xbox_ble_abs.extend(hat());
    let mut xbox_ble_buttons = xbox_buttons();
    xbox_ble_buttons.push((Phys::Share, KEY_RECORD));
    let ble = |x, y| Stick {
        x,
        y,
        right: 65535,
        up: 0,
        rest: 32768,
    };

    let switch_buttons = vec![
        (Phys::Bottom, BTN_SOUTH),
        (Phys::Right, BTN_EAST),
        (Phys::Top, BTN_NORTH),
        (Phys::Left, BTN_WEST),
        (Phys::LB, BTN_TL),
        (Phys::RB, BTN_TR),
        (Phys::View, BTN_SELECT),
        (Phys::Menu, BTN_START),
        (Phys::Home, BTN_MODE),
        (Phys::Share, BTN_Z),
        (Phys::LS, BTN_THUMBL),
        (Phys::RS, BTN_THUMBR),
    ];
    let mut switch_keys: Vec<u16> = switch_buttons.iter().map(|(_, c)| *c).collect();
    switch_keys.extend([
        BTN_TL2,
        BTN_TR2,
        BTN_DPAD_UP,
        BTN_DPAD_DOWN,
        BTN_DPAD_LEFT,
        BTN_DPAD_RIGHT,
    ]);
    let nin = r(-32767, 32767, 500);
    let nin_stick = |x, y| Stick {
        x,
        y,
        right: 32767,
        up: -32767,
        rest: 0,
    };

    let generic_stick = |x, y| Stick {
        x,
        y,
        right: 255,
        up: 0,
        rest: 128,
    };
    let mut generic_abs = vec![
        (ABS_X, r(0, 255, 15)),
        (ABS_Y, r(0, 255, 15)),
        (ABS_Z, r(0, 255, 15)),
        (ABS_RZ, r(0, 255, 15)),
    ];
    generic_abs.extend(hat());

    vec![
        Fixture {
            name: "Xbox Series X|S / One en Bluetooth LE",
            driver: "hid-microsoft",
            bus: BUS_BLUETOOTH,
            desc: DeviceDesc {
                vendor: 0x045e,
                product: 0x0b13,
                keys: xbox_ble_buttons.iter().map(|(_, c)| *c).collect(),
                abs: xbox_ble_abs,
            },
            buttons: xbox_ble_buttons,
            left: ble(ABS_X, ABS_Y),
            right: ble(ABS_Z, ABS_RZ),
            triggers: Triggers::Analog {
                lt: ABS_BRAKE,
                rt: ABS_GAS,
                full: 1023,
            },
            dpad: Dpad::Hat,
            template_ready: true,
        },
        xpad("Xbox 360 filaire", 0x045e, 0x028e, 255, false),
        xpad("Xbox Series X|S en USB", 0x045e, 0x0b12, 1023, true),
        xpad("PowerA filaire (xpad)", 0x20d6, 0x2001, 255, false),
        xpad("8BitDo en mode X-input", 0x045e, 0x028e, 255, false),
        playstation("DualShock 4", 0x09cc),
        playstation("DualSense", 0x0ce6),
        Fixture {
            name: "Nintendo Switch Pro",
            driver: "hid-nintendo",
            bus: BUS_BLUETOOTH,
            desc: DeviceDesc {
                vendor: 0x057e,
                product: 0x2009,
                keys: switch_keys,
                abs: vec![(ABS_X, nin), (ABS_Y, nin), (ABS_RX, nin), (ABS_RY, nin)],
            },
            buttons: switch_buttons,
            left: nin_stick(ABS_X, ABS_Y),
            right: nin_stick(ABS_RX, ABS_RY),
            triggers: Triggers::Digital {
                lt: BTN_TL2,
                rt: BTN_TR2,
            },
            dpad: Dpad::Buttons,
            template_ready: true,
        },
        Fixture {
            name: "Manette USB générique (DirectInput)",
            driver: "hid-generic",
            bus: BUS_USB,
            desc: DeviceDesc {
                vendor: 0x0079,
                product: 0x0006,
                keys: (BTN_TRIGGER..BTN_TRIGGER + 12).collect(),
                abs: generic_abs,
            },
            // Numérotation propre à chaque modèle : pas de position connue.
            buttons: vec![],
            left: generic_stick(ABS_X, ABS_Y),
            right: generic_stick(ABS_Z, ABS_RZ),
            triggers: Triggers::Digital {
                lt: BTN_TRIGGER + 6,
                rt: BTN_TRIGGER + 7,
            },
            dpad: Dpad::Hat,
            template_ready: false,
        },
    ]
}

/// Périphériques d'entrée qui ne sont pas des manettes (à ignorer).
pub fn not_gamepads() -> Vec<(&'static str, DeviceDesc)> {
    let big = r(-32768, 32767, 0);
    vec![
        (
            "capteurs de mouvement d'une DualSense",
            DeviceDesc {
                vendor: 0x054c,
                product: 0x0ce6,
                keys: vec![],
                abs: vec![
                    (ABS_X, big),
                    (ABS_Y, big),
                    (ABS_Z, big),
                    (ABS_RX, big),
                    (ABS_RY, big),
                    (ABS_RZ, big),
                ],
            },
        ),
        (
            "pavé tactile d'une DualSense",
            DeviceDesc {
                vendor: 0x054c,
                product: 0x0ce6,
                keys: vec![BTN_LEFT, BTN_TOOL_FINGER, BTN_TOUCH],
                abs: vec![(ABS_X, r(0, 1919, 0)), (ABS_Y, r(0, 1079, 0))],
            },
        ),
        (
            "souris",
            DeviceDesc {
                vendor: 0x046d,
                product: 0xc08b,
                keys: vec![BTN_LEFT, BTN_RIGHT],
                abs: vec![],
            },
        ),
        (
            "clavier",
            DeviceDesc {
                vendor: 0x046d,
                product: 0xc31c,
                keys: (1..=120).collect(),
                abs: vec![],
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    //! Chaque manette de la table, passée par la normalisation.

    use super::*;
    use crate::controls::Layout;

    fn axis(l: &Layout, code: u16, v: i32) -> Vec<(String, f32)> {
        l.abs(code, v).into_iter().map(|n| (n.control, n.value)).collect()
    }

    fn one(l: &Layout, code: u16, v: i32, f: &Fixture) -> (String, f32) {
        let out = axis(l, code, v);
        assert_eq!(out.len(), 1, "{} : axe {code:#x} → {out:?}", f.name);
        out[0].clone()
    }

    fn check_stick(l: &Layout, s: Stick, name_x: &str, name_y: &str, f: &Fixture) {
        assert_eq!(
            one(l, s.x, s.right, f),
            (name_x.into(), 1.0),
            "{} : {name_x} à droite",
            f.name
        );
        assert_eq!(
            one(l, s.y, s.up, f),
            (name_y.into(), 1.0),
            "{} : {name_y} vers le haut",
            f.name
        );
        assert_eq!(one(l, s.x, s.rest, f).1, 0.0, "{} : {name_x} au repos", f.name);
        assert_eq!(one(l, s.y, s.rest, f).1, 0.0, "{} : {name_y} au repos", f.name);
    }

    #[test]
    fn chaque_manette_est_reconnue() {
        for f in all() {
            assert!(f.desc.is_gamepad(), "{} non reconnue comme manette", f.name);
            assert!(!f.desc.is_keyboard(), "{} prise pour un clavier", f.name);
        }
        for (name, d) in not_gamepads() {
            assert!(!d.is_gamepad(), "{name} pris pour une manette");
        }
    }

    #[test]
    fn boutons_a_leur_position() {
        for f in all() {
            let l = Layout::for_device(&f.desc);
            for (phys, code) in &f.buttons {
                let n = l
                    .key(*code, 1)
                    .unwrap_or_else(|| panic!("{} : {code:#x} ignoré", f.name));
                assert_eq!(n.control, phys.expected(), "{} : bouton {phys:?}", f.name);
                assert_eq!(n.value, 1.0);
                assert_eq!(l.key(*code, 0).unwrap().value, 0.0);
            }
        }
    }

    #[test]
    fn sticks_droite_et_haut_positifs() {
        for f in all() {
            let l = Layout::for_device(&f.desc);
            check_stick(&l, f.left, "LS_X", "LS_Y", &f);
            check_stick(&l, f.right, "RS_X", "RS_Y", &f);
        }
    }

    #[test]
    fn gachettes_de_0_a_1() {
        for f in all() {
            let l = Layout::for_device(&f.desc);
            match f.triggers {
                Triggers::Analog { lt, rt, full } => {
                    assert_eq!(one(&l, lt, full, &f), ("LT".into(), 1.0), "{}", f.name);
                    assert_eq!(one(&l, rt, full, &f), ("RT".into(), 1.0), "{}", f.name);
                    assert_eq!(one(&l, rt, 0, &f).1, 0.0, "{}", f.name);
                }
                Triggers::Digital { lt, rt } if f.template_ready => {
                    assert_eq!(l.key(lt, 1).unwrap().control, "LT", "{}", f.name);
                    assert_eq!(l.key(rt, 1).unwrap().control, "RT", "{}", f.name);
                }
                Triggers::Digital { lt, .. } => {
                    // Manette générique : nom brut, toujours utilisable.
                    assert!(
                        l.key(lt, 1).unwrap().control.starts_with("raw:key:"),
                        "{}",
                        f.name
                    );
                }
            }
        }
    }

    #[test]
    fn croix_directionnelle() {
        for f in all() {
            let l = Layout::for_device(&f.desc);
            match f.dpad {
                Dpad::Hat => {
                    let up = axis(&l, ABS_HAT0Y, -1);
                    assert!(up.contains(&("DPad_Up".into(), 1.0)), "{} : {up:?}", f.name);
                    let right = axis(&l, ABS_HAT0X, 1);
                    assert!(
                        right.contains(&("DPad_Right".into(), 1.0)),
                        "{} : {right:?}",
                        f.name
                    );
                    let rest = axis(&l, ABS_HAT0Y, 0);
                    assert!(rest.iter().all(|(_, v)| *v == 0.0), "{}", f.name);
                }
                Dpad::Buttons => {
                    assert_eq!(l.key(BTN_DPAD_UP, 1).unwrap().control, "DPad_Up", "{}", f.name);
                    assert_eq!(
                        l.key(BTN_DPAD_LEFT, 1).unwrap().control,
                        "DPad_Left",
                        "{}",
                        f.name
                    );
                }
            }
        }
    }

    /// Les modèles de mapping (train, voiture, chenille) utilisent ces noms.
    #[test]
    fn modeles_de_mapping_utilisables() {
        let needed = [
            "A",
            "B",
            "X",
            "Y",
            "LB",
            "RB",
            "LT",
            "RT",
            "LS_X",
            "LS_Y",
            "RS_X",
            "RS_Y",
            "DPad_Up",
            "DPad_Down",
            "Guide",
        ];
        for f in all().into_iter().filter(|f| f.template_ready) {
            let c = Layout::for_device(&f.desc).controls();
            for n in needed {
                assert!(c.iter().any(|x| x == n), "{} : {n} absent ({c:?})", f.name);
            }
        }
    }

    #[test]
    fn manette_generique_tout_reste_utilisable() {
        let f = all().into_iter().find(|f| f.driver == "hid-generic").unwrap();
        let l = Layout::for_device(&f.desc);
        for k in &f.desc.keys {
            assert!(l.key(*k, 1).is_some(), "bouton {k:#x} perdu");
        }
    }
}
