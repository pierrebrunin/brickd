//! Catalogue des modèles de hubs : identifiants, ports, transport, niveau de support.
//!
//! Le niveau de support reflète ce qui a réellement été vérifié sur du matériel
//! (voir SPECIFICATIONS.md §2 bis) : seul le City Hub 88009 est « référence ».
//! Un pilote écrit d'après la documentation reste « expérimental » tant qu'il
//! n'a pas été essayé sur le vrai hub.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Niveau de support d'un modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SupportLevel {
    /// Testé sur le matériel réel avant chaque version.
    Reference,
    /// Testé au moins une fois sur le matériel.
    Supported,
    /// Écrit d'après la documentation du protocole, jamais vérifié sur le matériel.
    Experimental,
    /// Prévu, pas encore implémenté.
    Planned,
}

impl SupportLevel {
    pub fn label(self) -> &'static str {
        match self {
            SupportLevel::Reference => tr!("référence", "reference"),
            SupportLevel::Supported => tr!("supporté", "supported"),
            SupportLevel::Experimental => tr!("expérimental", "experimental"),
            SupportLevel::Planned => tr!("envisagé", "planned"),
        }
    }
}

/// Façon dont brickd parle au hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Transport {
    /// Connexion BLE et écriture d'une caractéristique GATT.
    Gatt,
    /// Pas de connexion : consignes diffusées dans des annonces BLE.
    Advertising,
}

/// Modèles de hubs connus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HubKind {
    LegoCity,
    LegoTechnic,
    LegoMove,
    LegoDuploTrain,
    LegoSpikeEssential,
    LegoSpikePrime,
    LegoWedo2,
    /// Télécommande 88010 : se déclare comme manette, pas comme hub.
    LegoRemote,
    Sbrick,
    SbrickPlus,
    Buwizz2,
    Buwizz3,
    CircuitCubes,
    MouldKing4,
    MouldKing6,
    Cada,
    PfxBrick,
    Pybricks,
}

/// Rôle d'un canal de sortie (ce qui est branché dessus).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ChannelKind {
    /// Moteur piloté en puissance (-100..100 %).
    #[default]
    Motor,
    /// Lumière (luminosité 0..100 %).
    Light,
    /// Moteur à encodeur piloté en angle absolu.
    Servo,
    /// Moteur à encodeur piloté par pas.
    Stepper,
}

impl ChannelKind {
    pub fn label(self) -> &'static str {
        match self {
            ChannelKind::Motor => tr!("moteur", "motor"),
            ChannelKind::Light => tr!("lumière", "light"),
            ChannelKind::Servo => tr!("servo", "servo"),
            ChannelKind::Stepper => tr!("pas à pas", "stepper"),
        }
    }
}

/// Port physique d'un hub.
#[derive(Debug, Clone, Copy)]
pub struct PortInfo {
    /// Nom affiché et utilisé dans la configuration (« A », « B »…).
    pub name: &'static str,
    /// Identifiant dans le protocole du hub.
    pub id: u8,
    /// Le port accepte-t-il des moteurs à encodeur (servo, pas à pas) ?
    pub encoder: bool,
}

const fn port(name: &'static str, id: u8) -> PortInfo {
    PortInfo {
        name,
        id,
        encoder: true,
    }
}

const fn plain(name: &'static str, id: u8) -> PortInfo {
    PortInfo {
        name,
        id,
        encoder: false,
    }
}

/// Fiche descriptive d'un modèle de hub.
#[derive(Debug, Clone, Copy)]
pub struct HubInfo {
    pub kind: HubKind,
    /// Nom lisible.
    pub label: &'static str,
    /// Référence(s) LEGO ou commerciale(s).
    pub model: &'static str,
    pub transport: Transport,
    pub support: SupportLevel,
    pub ports: &'static [PortInfo],
    /// Port de la LED du hub (LWP3), s'il y en a une pilotable.
    pub led_port: Option<u8>,
    /// Identifiant « system type » annoncé en BLE (hubs LWP3).
    pub lwp3_system_type: Option<u8>,
}

const ABCD: &[PortInfo] = &[port("A", 0), port("B", 1), port("C", 2), port("D", 3)];
const ABCD_PLAIN: &[PortInfo] = &[plain("A", 0), plain("B", 1), plain("C", 2), plain("D", 3)];

pub const HUBS: &[HubInfo] = &[
    HubInfo {
        kind: HubKind::LegoCity,
        label: "LEGO City Hub",
        model: "88009",
        transport: Transport::Gatt,
        support: SupportLevel::Reference,
        ports: &[port("A", 0x00), port("B", 0x01)],
        led_port: Some(0x32),
        lwp3_system_type: Some(0x41),
    },
    HubInfo {
        kind: HubKind::LegoTechnic,
        label: "LEGO Technic Hub",
        model: "88012",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: ABCD,
        led_port: Some(0x32),
        lwp3_system_type: Some(0x80),
    },
    HubInfo {
        kind: HubKind::LegoMove,
        label: "LEGO Boost Move Hub",
        model: "88006",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: ABCD,
        led_port: Some(0x32),
        lwp3_system_type: Some(0x40),
    },
    HubInfo {
        kind: HubKind::LegoDuploTrain,
        label: "LEGO Duplo Train Hub",
        model: "10874/10875",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[plain("M", 0x00)],
        led_port: Some(0x11),
        lwp3_system_type: Some(0x20),
    },
    HubInfo {
        kind: HubKind::LegoSpikeEssential,
        label: "LEGO Spike Essential Hub",
        model: "45609",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[port("A", 0x00), port("B", 0x01)],
        led_port: Some(0x31),
        lwp3_system_type: Some(0x83),
    },
    HubInfo {
        kind: HubKind::LegoSpikePrime,
        label: "LEGO Spike Prime Hub",
        model: "45678/51515",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[
            port("A", 0),
            port("B", 1),
            port("C", 2),
            port("D", 3),
            port("E", 4),
            port("F", 5),
        ],
        led_port: Some(0x32),
        lwp3_system_type: Some(0x81),
    },
    HubInfo {
        kind: HubKind::LegoWedo2,
        label: "LEGO WeDo 2.0 Smart Hub",
        model: "45301",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[plain("A", 1), plain("B", 2)],
        led_port: Some(6),
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::LegoRemote,
        label: "Télécommande LEGO Powered Up",
        model: "88010",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[],
        led_port: Some(0x34),
        lwp3_system_type: Some(0x42),
    },
    HubInfo {
        kind: HubKind::Sbrick,
        label: "SBrick",
        model: "SBrick",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: ABCD_PLAIN,
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::SbrickPlus,
        label: "SBrick Plus",
        model: "SBrick Plus",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: ABCD_PLAIN,
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::Buwizz2,
        label: "BuWizz 2.0",
        model: "BuWizz 2",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[plain("1", 0), plain("2", 1), plain("3", 2), plain("4", 3)],
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::Buwizz3,
        label: "BuWizz 3.0 Pro",
        model: "BuWizz 3",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[
            plain("1", 0),
            plain("2", 1),
            plain("3", 2),
            plain("4", 3),
            plain("A", 4),
            plain("B", 5),
        ],
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::CircuitCubes,
        label: "Circuit Cubes",
        model: "Circuit Cubes",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[plain("A", 0), plain("B", 1), plain("C", 2)],
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::MouldKing4,
        label: "Mould King 4.0",
        model: "MK 4.0",
        transport: Transport::Advertising,
        support: SupportLevel::Planned,
        ports: ABCD_PLAIN,
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::MouldKing6,
        label: "Mould King 6.0",
        model: "MK 6.0",
        transport: Transport::Advertising,
        support: SupportLevel::Planned,
        ports: &[
            plain("A", 0),
            plain("B", 1),
            plain("C", 2),
            plain("D", 3),
            plain("E", 4),
            plain("F", 5),
        ],
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::Cada,
        label: "CaDA",
        model: "CaDA RC",
        transport: Transport::Advertising,
        support: SupportLevel::Planned,
        ports: &[plain("A", 0), plain("B", 1), plain("C", 2)],
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::PfxBrick,
        label: "PFx Brick",
        model: "PFx Brick",
        transport: Transport::Gatt,
        support: SupportLevel::Planned,
        ports: &[plain("A", 0), plain("B", 1)],
        led_port: None,
        lwp3_system_type: None,
    },
    HubInfo {
        kind: HubKind::Pybricks,
        label: "Hub sous Pybricks",
        model: "Pybricks",
        transport: Transport::Gatt,
        support: SupportLevel::Experimental,
        ports: &[
            port("A", 0),
            port("B", 1),
            port("C", 2),
            port("D", 3),
            port("E", 4),
            port("F", 5),
        ],
        led_port: None,
        lwp3_system_type: None,
    },
];

impl HubInfo {
    /// Nom lisible, dans la langue des messages.
    pub fn name(&self) -> &'static str {
        match self.kind {
            HubKind::LegoRemote => tr!("Télécommande LEGO Powered Up", "LEGO Powered Up remote"),
            HubKind::Pybricks => tr!("Hub sous Pybricks", "Hub running Pybricks"),
            _ => self.label,
        }
    }
}

impl HubKind {
    pub fn info(self) -> &'static HubInfo {
        HUBS.iter().find(|h| h.kind == self).expect(tr!(
            "chaque HubKind a une fiche dans HUBS",
            "every HubKind has an entry in HUBS"
        ))
    }

    /// Nom utilisé dans les fichiers de configuration (`type = "lego-city"`).
    pub fn config_name(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    pub fn from_config_name(name: &str) -> Option<HubKind> {
        serde_json::from_value(serde_json::Value::String(name.to_owned())).ok()
    }

    /// Hub LWP3 correspondant à un « system type » annoncé en BLE.
    pub fn from_lwp3_system_type(id: u8) -> Option<HubKind> {
        HUBS.iter()
            .find(|h| h.lwp3_system_type == Some(id))
            .map(|h| h.kind)
    }

    /// Appareil d'entrée (télécommande) plutôt que hub à moteurs.
    pub fn is_controller(self) -> bool {
        self == HubKind::LegoRemote
    }

    /// Nom proposé pour un hub de ce modèle dans une création (`city`,
    /// `technic`, `sbrick`…).
    pub fn default_name(self) -> String {
        let n = self.config_name();
        n.strip_prefix("lego-").map(str::to_owned).unwrap_or(n)
    }

    pub fn is_lwp3(self) -> bool {
        self.info().lwp3_system_type.is_some()
    }

    pub fn port(self, name: &str) -> Option<&'static PortInfo> {
        self.info()
            .ports
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }
}

impl fmt::Display for HubKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let i = self.info();
        write!(f, "{} ({})", i.name(), i.model)
    }
}

/// Couleurs de la LED des hubs LEGO (index LWP3).
pub const LED_COLORS: &[(&str, u8)] = &[
    ("off", 0),
    ("pink", 1),
    ("purple", 2),
    ("blue", 3),
    ("light-blue", 4),
    ("cyan", 5),
    ("green", 6),
    ("yellow", 7),
    ("orange", 8),
    ("red", 9),
    ("white", 10),
];

/// Noms français acceptés en plus des noms anglais.
const LED_COLORS_FR: &[(&str, &str)] = &[
    ("eteint", "off"),
    ("éteint", "off"),
    ("rose", "pink"),
    ("violet", "purple"),
    ("bleu", "blue"),
    ("bleu-clair", "light-blue"),
    ("cyan", "cyan"),
    ("vert", "green"),
    ("jaune", "yellow"),
    ("orange", "orange"),
    ("rouge", "red"),
    ("blanc", "white"),
];

pub fn led_color_index(name: &str) -> Option<u8> {
    let n = name.trim().to_lowercase();
    let n = LED_COLORS_FR
        .iter()
        .find(|(fr, _)| *fr == n)
        .map(|(_, en)| en.to_string())
        .unwrap_or(n);
    LED_COLORS.iter().find(|(c, _)| *c == n).map(|(_, i)| *i)
}

/// Nom lisible d'un type d'appareil LWP3 (« IO type ID »).
pub fn lwp3_io_name(id: u16) -> Option<&'static str> {
    Some(match id {
        0x0001 => tr!(
            "moteur simple (Power Functions / 45303)",
            "simple motor (Power Functions / 45303)"
        ),
        0x0002 => tr!("moteur de train 88011", "train motor 88011"),
        0x0005 => tr!("bouton", "button"),
        0x0008 => tr!("lumières 88005", "lights 88005"),
        0x0014 => tr!("tension", "voltage"),
        0x0015 => tr!("courant", "current"),
        0x0016 => "haut-parleur",
        0x0017 => tr!("LED RGB du hub", "hub RGB LED"),
        0x0022 => tr!("capteur d'inclinaison WeDo", "WeDo tilt sensor"),
        0x0023 => tr!("capteur de mouvement WeDo", "WeDo motion sensor"),
        0x0025 => tr!(
            "capteur couleur et distance 88007",
            "colour and distance sensor 88007"
        ),
        0x0026 => tr!("moteur interactif Boost 88008", "Boost interactive motor 88008"),
        0x0027 => tr!("moteur interne du Move Hub", "Move Hub internal motor"),
        0x0028 => tr!("inclinaison du Move Hub", "Move Hub tilt"),
        0x0029 => tr!("moteur du train Duplo", "Duplo train motor"),
        0x002A => tr!("haut-parleur du train Duplo", "Duplo train speaker"),
        0x002B => tr!("capteur couleur du train Duplo", "Duplo train colour sensor"),
        0x002C => tr!("compteur de vitesse du train Duplo", "Duplo train speedometer"),
        0x002E => tr!("moteur Technic L 88013", "Technic L motor 88013"),
        0x002F => tr!("moteur Technic XL 88014", "Technic XL motor 88014"),
        0x0030 => tr!("moteur angulaire M (Spike)", "angular motor M (Spike)"),
        0x0031 => tr!("moteur angulaire L (Spike)", "angular motor L (Spike)"),
        0x0036 => tr!("gestes du Technic Hub", "Technic Hub gestures"),
        0x0037 => tr!("boutons de télécommande 88010", "remote buttons 88010"),
        0x0038 => "RSSI",
        0x0039 => tr!("accéléromètre du Technic Hub", "Technic Hub accelerometer"),
        0x003A => tr!("gyroscope du Technic Hub", "Technic Hub gyroscope"),
        0x003B => tr!("inclinaison du Technic Hub", "Technic Hub tilt"),
        0x003C => tr!("température", "temperature"),
        0x003D => tr!("capteur couleur Spike", "Spike colour sensor"),
        0x003E => tr!("capteur de distance Spike", "Spike distance sensor"),
        0x003F => tr!("capteur de force Spike", "Spike force sensor"),
        0x0041 => tr!(
            "petit moteur angulaire (Spike Essential)",
            "small angular motor (Spike Essential)"
        ),
        0x004B => tr!(
            "moteur angulaire M Technic (gris)",
            "Technic angular motor M (grey)"
        ),
        0x004C => tr!(
            "moteur angulaire L Technic (gris)",
            "Technic angular motor L (grey)"
        ),
        _ => return None,
    })
}

/// Type de canal conseillé pour un appareil LWP3 détecté sur un port.
pub fn lwp3_io_channel_kind(id: u16) -> Option<ChannelKind> {
    match id {
        0x0001 | 0x0002 | 0x0029 => Some(ChannelKind::Motor),
        0x0008 => Some(ChannelKind::Light),
        // Moteurs à encodeur : moteur par défaut, servo proposé dans l'assistant.
        0x0026 | 0x0027 | 0x002E | 0x002F | 0x0030 | 0x0031 | 0x0041 | 0x004B | 0x004C => {
            Some(ChannelKind::Motor)
        }
        _ => None,
    }
}

/// L'appareil sait-il donner sa position absolue (mode APOS) ? On s'en sert
/// pour aligner le centre d'un servo sur le repère du moteur.
pub fn lwp3_io_has_absolute_position(id: u16) -> bool {
    matches!(id, 0x002E | 0x002F | 0x0030 | 0x0031 | 0x0041 | 0x004B | 0x004C)
}

/// L'appareil possède-t-il un encodeur (utilisable en servo) ?
pub fn lwp3_io_has_encoder(id: u16) -> bool {
    matches!(
        id,
        0x0026 | 0x0027 | 0x002E | 0x002F | 0x0030 | 0x0031 | 0x0041 | 0x004B | 0x004C
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_modele_a_une_fiche() {
        for h in HUBS {
            assert_eq!(h.kind.info().kind, h.kind);
            assert_eq!(HubKind::from_config_name(&h.kind.config_name()), Some(h.kind));
        }
    }

    #[test]
    fn city_hub() {
        assert_eq!(HubKind::from_lwp3_system_type(0x41), Some(HubKind::LegoCity));
        assert_eq!(HubKind::LegoCity.config_name(), "lego-city");
        assert_eq!(HubKind::LegoCity.info().ports.len(), 2);
        assert_eq!(HubKind::LegoCity.port("b").unwrap().id, 1);
        assert!(HubKind::LegoCity.port("C").is_none());
        assert_eq!(HubKind::LegoCity.info().support, SupportLevel::Reference);
    }

    #[test]
    fn couleurs() {
        assert_eq!(led_color_index("bleu"), Some(3));
        assert_eq!(led_color_index("Blue"), Some(3));
        assert_eq!(led_color_index("bleu-clair"), Some(4));
        assert_eq!(led_color_index("mauve"), None);
    }
}
