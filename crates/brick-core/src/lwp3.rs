//! LEGO Wireless Protocol 3 (hubs Powered Up / Control+ / Spike / Duplo).
//!
//! Référence : « LEGO Wireless Protocol 3.0.00 » publié par LEGO.
//! Toutes les trames passent par une seule caractéristique GATT, en écriture
//! (commandes) et en notification (réponses, événements).
//!
//! Format commun : `[longueur, hub_id = 0, type, charge utile…]`.

/// Service GATT des hubs LWP3.
pub const SERVICE_UUID: &str = "00001623-1212-efde-1623-785feabcd123";
/// Caractéristique unique (écriture + notification).
pub const CHARACTERISTIC_UUID: &str = "00001624-1212-efde-1623-785feabcd123";
/// Identifiant fabricant LEGO dans les annonces BLE.
pub const MANUFACTURER_ID: u16 = 0x0397;

/// Types de messages utilisés par brickd.
pub mod msg {
    pub const HUB_PROPERTIES: u8 = 0x01;
    pub const HUB_ACTIONS: u8 = 0x02;
    pub const HUB_ATTACHED_IO: u8 = 0x04;
    pub const GENERIC_ERROR: u8 = 0x05;
    pub const PORT_INPUT_FORMAT_SETUP: u8 = 0x41;
    pub const PORT_VALUE_SINGLE: u8 = 0x45;
    pub const PORT_INPUT_FORMAT_SINGLE: u8 = 0x47;
    pub const PORT_OUTPUT_COMMAND: u8 = 0x81;
    pub const PORT_OUTPUT_FEEDBACK: u8 = 0x82;
}

/// Propriétés du hub.
pub mod prop {
    pub const ADVERTISING_NAME: u8 = 0x01;
    pub const BUTTON: u8 = 0x02;
    pub const FW_VERSION: u8 = 0x03;
    pub const RSSI: u8 = 0x05;
    pub const BATTERY_VOLTAGE: u8 = 0x06;
    pub const SYSTEM_TYPE_ID: u8 = 0x0B;
}

/// Opérations sur les propriétés.
pub mod op {
    pub const SET: u8 = 0x01;
    pub const ENABLE_UPDATES: u8 = 0x02;
    pub const DISABLE_UPDATES: u8 = 0x03;
    pub const REQUEST_UPDATE: u8 = 0x05;
    pub const UPDATE: u8 = 0x06;
}

/// « Startup and completion » : exécution immédiate, sans retour de fin.
/// (Le retour 0x01 génère un message 0x82 par commande : inutile à 30 Hz.)
const EXEC_IMMEDIATE: u8 = 0x10;

/// Longueur maximale du nom annoncé par un hub.
pub const MAX_NAME_LEN: usize = 14;

/// État final d'un moteur à la fin d'une commande de position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndState {
    Float = 0,
    Hold = 126,
    Brake = 127,
}

fn frame(msg_type: u8, payload: &[u8]) -> Vec<u8> {
    let len = 3 + payload.len();
    debug_assert!(
        len < 128,
        "{}",
        tr!(
            "les trames longues ne sont pas utilisées par brickd",
            "long frames are not used by brickd"
        )
    );
    let mut v = Vec::with_capacity(len);
    v.push(len as u8);
    v.push(0x00);
    v.push(msg_type);
    v.extend_from_slice(payload);
    v
}

fn output(port: u8, subcommand: u8, args: &[u8]) -> Vec<u8> {
    let mut p = vec![port, EXEC_IMMEDIATE, subcommand];
    p.extend_from_slice(args);
    frame(msg::PORT_OUTPUT_COMMAND, &p)
}

/// Convertit une consigne -1.0..1.0 en puissance LWP3 -100..100.
pub fn power_from_unit(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 100.0).round() as i8
}

/// Puissance d'un moteur (ou luminosité d'une lumière), -100..100.
/// 0 = roue libre. Fonctionne avec tous les moteurs et les lumières 88005.
pub fn start_power(port: u8, power: i8) -> Vec<u8> {
    // WriteDirectModeData (0x51), mode 0 = puissance.
    output(port, 0x51, &[0x00, power.clamp(-100, 100) as u8])
}

/// Freinage actif (puissance 127 = frein).
pub fn brake(port: u8) -> Vec<u8> {
    output(port, 0x51, &[0x00, 127])
}

/// Vitesse régulée (moteurs à encodeur), -100..100 %.
pub fn start_speed(port: u8, speed: i8, max_power: u8) -> Vec<u8> {
    output(
        port,
        0x07,
        &[speed.clamp(-100, 100) as u8, max_power.min(100), 0x00],
    )
}

/// Aller à une position absolue (degrés), moteurs à encodeur absolu.
pub fn goto_absolute(port: u8, degrees: i32, speed: u8, max_power: u8, end: EndState) -> Vec<u8> {
    let mut a = degrees.to_le_bytes().to_vec();
    a.extend_from_slice(&[speed.min(100), max_power.min(100), end as u8, 0x00]);
    output(port, 0x0D, &a)
}

/// Tourner d'un angle relatif (degrés), moteurs à encodeur.
pub fn start_speed_for_degrees(port: u8, degrees: u32, speed: i8, max_power: u8, end: EndState) -> Vec<u8> {
    let mut a = degrees.to_le_bytes().to_vec();
    a.extend_from_slice(&[speed.clamp(-100, 100) as u8, max_power.min(100), end as u8, 0x00]);
    output(port, 0x0B, &a)
}

/// Redéfinit la position courante de l'encodeur (mode 2 = PRESET).
pub fn preset_encoder(port: u8, degrees: i32) -> Vec<u8> {
    let mut a = vec![0x02];
    a.extend_from_slice(&degrees.to_le_bytes());
    output(port, 0x51, &a)
}

/// Couleur de la LED du hub (index 0..10, voir `catalog::LED_COLORS`).
pub fn led_color(led_port: u8, color: u8) -> Vec<u8> {
    output(led_port, 0x51, &[0x00, color.min(10)])
}

/// Abonnement aux valeurs d'un port dans un mode donné.
pub fn input_format_setup(port: u8, mode: u8, delta: u32, notify: bool) -> Vec<u8> {
    let mut p = vec![port, mode];
    p.extend_from_slice(&delta.to_le_bytes());
    p.push(notify as u8);
    frame(msg::PORT_INPUT_FORMAT_SETUP, &p)
}

pub fn property_enable_updates(property: u8) -> Vec<u8> {
    frame(msg::HUB_PROPERTIES, &[property, op::ENABLE_UPDATES])
}

pub fn property_request(property: u8) -> Vec<u8> {
    frame(msg::HUB_PROPERTIES, &[property, op::REQUEST_UPDATE])
}

/// Change le nom annoncé par le hub (conservé après extinction).
pub fn set_advertising_name(name: &str) -> Vec<u8> {
    let mut p = vec![prop::ADVERTISING_NAME, op::SET];
    let bytes: Vec<u8> = name.bytes().take(MAX_NAME_LEN).collect();
    p.extend_from_slice(&bytes);
    frame(msg::HUB_PROPERTIES, &p)
}

/// Éteint le hub.
pub fn switch_off() -> Vec<u8> {
    frame(msg::HUB_ACTIONS, &[0x01])
}

/// Demande au hub de se déconnecter.
pub fn disconnect() -> Vec<u8> {
    frame(msg::HUB_ACTIONS, &[0x02])
}

/// Événement « appareil branché/débranché » sur un port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IoEvent {
    Detached,
    Attached { io_type: u16 },
    AttachedVirtual { io_type: u16, port_a: u8, port_b: u8 },
}

/// Messages reçus d'un hub, décodés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    HubProperty { property: u8, data: Vec<u8> },
    AttachedIo { port: u8, event: IoEvent },
    PortValue { port: u8, data: Vec<u8> },
    Error { command: u8, code: u8 },
    Other { msg_type: u8, data: Vec<u8> },
}

/// Décode une trame reçue. Renvoie `None` si elle est tronquée ou invalide.
pub fn decode(bytes: &[u8]) -> Option<Message> {
    // Longueur sur 1 octet (< 128) ou 2 octets (bit 7 du premier = suite).
    let (len, header) = if *bytes.first()? & 0x80 == 0 {
        (bytes[0] as usize, 1)
    } else {
        let lo = (bytes[0] & 0x7F) as usize;
        let hi = *bytes.get(1)? as usize;
        (lo | (hi << 7), 2)
    };
    if bytes.len() < len || len < header + 2 {
        return None;
    }
    let msg_type = bytes[header + 1];
    let p = &bytes[header + 2..len];
    Some(match msg_type {
        msg::HUB_PROPERTIES if p.len() >= 2 && p[1] == op::UPDATE => Message::HubProperty {
            property: p[0],
            data: p[2..].to_vec(),
        },
        msg::HUB_ATTACHED_IO if p.len() >= 2 => {
            let port = p[0];
            let event = match p[1] {
                0x00 => IoEvent::Detached,
                0x01 if p.len() >= 4 => IoEvent::Attached {
                    io_type: u16::from_le_bytes([p[2], p[3]]),
                },
                0x02 if p.len() >= 6 => IoEvent::AttachedVirtual {
                    io_type: u16::from_le_bytes([p[2], p[3]]),
                    port_a: p[4],
                    port_b: p[5],
                },
                _ => return None,
            };
            Message::AttachedIo { port, event }
        }
        msg::PORT_VALUE_SINGLE if !p.is_empty() => Message::PortValue {
            port: p[0],
            data: p[1..].to_vec(),
        },
        msg::GENERIC_ERROR if p.len() >= 2 => Message::Error {
            command: p[0],
            code: p[1],
        },
        _ => Message::Other {
            msg_type,
            data: p.to_vec(),
        },
    })
}

/// Version au format LWP3 (BCD) : « majeur.mineur.correctif.build ».
pub fn decode_version(v: u32) -> String {
    format!(
        "{}.{}.{:02x}.{:04x}",
        (v >> 28) & 0x7,
        (v >> 24) & 0xF,
        (v >> 16) & 0xFF,
        v & 0xFFFF
    )
}

/// Chargeur d'amorçage des hubs LEGO (mise à jour du firmware).
pub mod boot {
    pub const SERVICE: &str = "00001625-1212-efde-1623-785feabcd123";
    pub const CHARACTERISTIC: &str = "00001626-1212-efde-1623-785feabcd123";
    pub const ERASE_FLASH: u8 = 0x11;
    pub const PROGRAM_FLASH: u8 = 0x22;
    pub const START_APP: u8 = 0x33;
    pub const INIT_LOADER: u8 = 0x44;
    pub const GET_INFO: u8 = 0x55;
    pub const GET_CHECKSUM: u8 = 0x66;
    /// Octets de données par trame d'écriture (trame BLE de 20 octets).
    pub const CHUNK: usize = 14;

    pub fn init_loader(size: u32) -> Vec<u8> {
        let mut v = vec![INIT_LOADER];
        v.extend_from_slice(&size.to_le_bytes());
        v
    }

    pub fn program(address: u32, data: &[u8]) -> Vec<u8> {
        let mut v = vec![PROGRAM_FLASH, data.len() as u8];
        v.extend_from_slice(&address.to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    /// Somme de contrôle calculée par le chargeur : OU exclusif des octets.
    pub fn checksum(data: &[u8]) -> u8 {
        data.iter().fold(0, |a, b| a ^ b)
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Info {
        pub version: u32,
        pub start: u32,
        pub end: u32,
        pub hub_type: u8,
    }

    pub fn parse_info(r: &[u8]) -> Option<Info> {
        if r.len() < 14 || r[0] != GET_INFO {
            return None;
        }
        let u = |i: usize| u32::from_le_bytes([r[i], r[i + 1], r[i + 2], r[i + 3]]);
        Some(Info {
            version: u(1),
            start: u(5),
            end: u(9),
            hub_type: r[13],
        })
    }
}

/// Informations lues dans les données fabricant d'une annonce BLE
/// (identifiant fabricant 0x0397 déjà retiré).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Advertisement {
    pub button_pressed: bool,
    pub system_type: u8,
}

pub fn parse_manufacturer_data(data: &[u8]) -> Option<Advertisement> {
    if data.len() < 2 {
        return None;
    }
    Some(Advertisement {
        button_pressed: data[0] != 0,
        system_type: data[1],
    })
}

/// Boutons de la télécommande 88010, mode 0 (« RCKEY ») : valeur reçue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteKey {
    Released,
    Plus,
    Minus,
    Stop,
}

pub fn decode_remote_key(v: u8) -> RemoteKey {
    match v as i8 {
        1 => RemoteKey::Plus,
        -1 => RemoteKey::Minus,
        127 => RemoteKey::Stop,
        _ => RemoteKey::Released,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puissance_moteur() {
        assert_eq!(
            start_power(0, 50),
            vec![0x08, 0x00, 0x81, 0x00, 0x10, 0x51, 0x00, 50]
        );
        assert_eq!(
            start_power(1, -100),
            vec![0x08, 0x00, 0x81, 0x01, 0x10, 0x51, 0x00, 0x9C]
        );
        assert_eq!(power_from_unit(0.5), 50);
        assert_eq!(power_from_unit(-2.0), -100);
    }

    #[test]
    fn led() {
        assert_eq!(
            led_color(0x32, 3),
            vec![0x08, 0x00, 0x81, 0x32, 0x10, 0x51, 0x00, 0x03]
        );
    }

    #[test]
    fn nom() {
        let f = set_advertising_name("loco");
        assert_eq!(f, vec![9, 0, 0x01, 0x01, 0x01, b'l', b'o', b'c', b'o']);
        assert_eq!(
            set_advertising_name("un nom beaucoup trop long").len(),
            5 + MAX_NAME_LEN
        );
    }

    #[test]
    fn position_absolue() {
        let f = goto_absolute(0, -90, 50, 100, EndState::Hold);
        assert_eq!(f[0] as usize, f.len());
        assert_eq!(&f[6..10], &(-90i32).to_le_bytes());
        assert_eq!(&f[10..], &[50, 100, 126, 0]);
    }

    #[test]
    fn decodage_io() {
        // Moteur de train 88011 branché sur A.
        let m = decode(&[
            0x0F, 0x00, 0x04, 0x00, 0x01, 0x02, 0x00, 0, 0, 0, 0x10, 0, 0, 0, 0x10,
        ])
        .unwrap();
        assert_eq!(
            m,
            Message::AttachedIo {
                port: 0,
                event: IoEvent::Attached { io_type: 0x0002 }
            }
        );
        let m = decode(&[0x05, 0x00, 0x04, 0x01, 0x00]).unwrap();
        assert_eq!(
            m,
            Message::AttachedIo {
                port: 1,
                event: IoEvent::Detached
            }
        );
    }

    #[test]
    fn decodage_batterie() {
        let m = decode(&[0x06, 0x00, 0x01, 0x06, 0x06, 0x55]).unwrap();
        assert_eq!(
            m,
            Message::HubProperty {
                property: prop::BATTERY_VOLTAGE,
                data: vec![0x55]
            }
        );
    }

    #[test]
    fn decodage_tronque() {
        assert_eq!(decode(&[]), None);
        assert_eq!(decode(&[0x06, 0x00, 0x01]), None);
    }

    #[test]
    fn annonce() {
        let a = parse_manufacturer_data(&[0x00, 0x41, 0x07, 0x00, 0x00, 0x00]).unwrap();
        assert_eq!(a.system_type, 0x41);
        assert!(!a.button_pressed);
    }

    #[test]
    fn version() {
        assert_eq!(decode_version(0x1100_0000 | 0x0002_0013), "1.1.02.0013");
    }

    #[test]
    fn chargeur() {
        let p = boot::program(0x0800_8000, &[1, 2, 3]);
        assert_eq!(p, vec![0x22, 3, 0x00, 0x80, 0x00, 0x08, 1, 2, 3]);
        assert_eq!(boot::checksum(&[0x0F, 0xF0, 0x01]), 0xFE);
        let mut r = vec![0x55];
        r.extend(0x0001_0203u32.to_le_bytes());
        r.extend(0x0800_8000u32.to_le_bytes());
        r.extend(0x0804_0000u32.to_le_bytes());
        r.push(0x41);
        let i = boot::parse_info(&r).unwrap();
        assert_eq!((i.start, i.end, i.hub_type), (0x0800_8000, 0x0804_0000, 0x41));
    }

    #[test]
    fn telecommande() {
        assert_eq!(decode_remote_key(0x01), RemoteKey::Plus);
        assert_eq!(decode_remote_key(0xFF), RemoteKey::Minus);
        assert_eq!(decode_remote_key(0x7F), RemoteKey::Stop);
        assert_eq!(decode_remote_key(0x00), RemoteKey::Released);
    }
}
