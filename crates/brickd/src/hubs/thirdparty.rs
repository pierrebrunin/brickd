//! Hubs d'autres marques (transport GATT). Pilotes expérimentaux : écrits
//! d'après les descriptions publiques des protocoles, pas encore vérifiés
//! sur le matériel.

use super::{ChannelParams, Output, Protocol};
use brick_core::catalog::{ChannelKind, HubKind, PortInfo};
use brick_core::ipc::HubStatus;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use uuid::Uuid;

/// Identifiant fabricant Vengit (SBrick) dans les annonces BLE.
pub const VENGIT_ID: u16 = 0x0198;
pub const SBRICK_SERVICE: Uuid = Uuid::from_u128(0x4dc591b0_857c_41de_b5f1_15abda665b0c);
pub const SBRICK_CHAR: Uuid = Uuid::from_u128(0x02b8cbcc_0e25_4bda_8790_a15f53e6010f);
pub const BUWIZZ2_SERVICE: Uuid = Uuid::from_u128(0x4e050000_74fb_4481_88b3_9919b1676e93);
pub const BUWIZZ2_CHAR: Uuid = Uuid::from_u128(0x000092d1_0000_1000_8000_00805f9b34fb);
pub const BUWIZZ3_SERVICE: Uuid = Uuid::from_u128(0x500592d1_74fb_4481_88b3_9919b1676e93);
pub const BUWIZZ3_CHAR: Uuid = Uuid::from_u128(0x50052901_74fb_4481_88b3_9919b1676e93);
/// Circuit Cubes : profil « Nordic UART ».
pub const NUS_SERVICE: Uuid = Uuid::from_u128(0x6e400001_b5a3_f393_e0a9_e50e24dcca9e);
pub const NUS_TX: Uuid = Uuid::from_u128(0x6e400002_b5a3_f393_e0a9_e50e24dcca9e);
pub const NUS_RX: Uuid = Uuid::from_u128(0x6e400003_b5a3_f393_e0a9_e50e24dcca9e);
/// WeDo 2.0.
pub const WEDO2_SERVICE: Uuid = Uuid::from_u128(0x00004f0e_1212_efde_1523_785feabcd123);
pub const WEDO2_IO_SERVICE: Uuid = Uuid::from_u128(0x00001523_1212_efde_1523_785feabcd123);
pub const WEDO2_OUTPUT: Uuid = Uuid::from_u128(0x00001565_1212_efde_1523_785feabcd123);

/// Reconnaissance d'après les annonces.
pub fn classify(uuids: &HashSet<Uuid>, mdata: &HashMap<u16, Vec<u8>>, name: &str) -> Option<HubKind> {
    if mdata.contains_key(&VENGIT_ID) || uuids.contains(&SBRICK_SERVICE) {
        // Le SBrick Plus annonce le même fabricant ; on se fie au nom.
        return Some(if name.to_lowercase().contains("plus") {
            HubKind::SbrickPlus
        } else {
            HubKind::Sbrick
        });
    }
    if uuids.contains(&BUWIZZ3_SERVICE) {
        return Some(HubKind::Buwizz3);
    }
    if uuids.contains(&BUWIZZ2_SERVICE) {
        return Some(HubKind::Buwizz2);
    }
    let n = name.to_lowercase();
    if n.starts_with("buwizz") {
        return Some(if n.contains('3') {
            HubKind::Buwizz3
        } else {
            HubKind::Buwizz2
        });
    }
    if uuids.contains(&NUS_SERVICE) && n.starts_with("tenka") {
        return Some(HubKind::CircuitCubes);
    }
    if uuids.contains(&WEDO2_SERVICE) || uuids.contains(&WEDO2_IO_SERVICE) || n == "lpf2 smart hub" {
        return Some(HubKind::LegoWedo2);
    }
    None
}

fn signed_byte(v: f32, max: f32) -> u8 {
    (v.clamp(-1.0, 1.0) * max).round() as i8 as u8
}

// ------------------------------------------------------------------ SBrick

/// SBrick / SBrick Plus : commande « drive » par canal, chien de garde
/// matériel (les moteurs s'arrêtent sans commande régulière).
pub struct Sbrick {
    values: [f32; 4],
}

impl Sbrick {
    pub fn new() -> Sbrick {
        Sbrick { values: [0.0; 4] }
    }

    fn drive_all(&self) -> Vec<u8> {
        let mut f = vec![0x01];
        for (ch, v) in self.values.iter().enumerate() {
            f.push(ch as u8);
            f.push(if *v < 0.0 { 1 } else { 0 });
            f.push((v.abs().min(1.0) * 255.0).round() as u8);
        }
        f
    }
}

impl Protocol for Sbrick {
    fn service(&self) -> Uuid {
        SBRICK_SERVICE
    }
    fn write_char(&self) -> Uuid {
        SBRICK_CHAR
    }
    fn init(&mut self, _led: Option<u8>) -> Vec<Vec<u8>> {
        // Chien de garde : 0,5 s (unités de 0,1 s).
        vec![vec![0x0D, 5]]
    }
    fn output(&mut self, port: &PortInfo, out: Output, _p: ChannelParams) -> Vec<Vec<u8>> {
        let v = match out.kind {
            ChannelKind::Light => out.value.clamp(0.0, 1.0),
            _ => out.value,
        };
        if let Some(slot) = self.values.get_mut(port.id as usize) {
            *slot = v;
        }
        vec![self.drive_all()]
    }
    fn stop_all(&mut self, _ports: &[PortInfo]) -> Vec<Vec<u8>> {
        self.values = [0.0; 4];
        vec![vec![0x00, 0, 1, 2, 3]]
    }
    fn keepalive(&self) -> Option<Duration> {
        Some(Duration::from_millis(200))
    }
}

// ------------------------------------------------------------------ BuWizz

/// BuWizz 2.0 (4 sorties) et 3.0 Pro (4 ports Powered Up + 2 ports PF).
pub struct Buwizz {
    v3: bool,
    values: [f32; 6],
}

impl Buwizz {
    pub fn new(kind: HubKind) -> Buwizz {
        Buwizz {
            v3: kind == HubKind::Buwizz3,
            values: [0.0; 6],
        }
    }

    fn frame(&self) -> Vec<u8> {
        if self.v3 {
            let mut f = vec![0x30];
            f.extend(self.values.iter().map(|v| signed_byte(*v, 127.0)));
            f.extend([0x00, 0x00]); // pas de freinage, table de puissance par défaut
            f
        } else {
            let mut f = vec![0x10];
            f.extend(self.values[..4].iter().map(|v| signed_byte(*v, 127.0)));
            f.push(0x00);
            f
        }
    }
}

impl Protocol for Buwizz {
    fn service(&self) -> Uuid {
        if self.v3 { BUWIZZ3_SERVICE } else { BUWIZZ2_SERVICE }
    }
    fn write_char(&self) -> Uuid {
        if self.v3 { BUWIZZ3_CHAR } else { BUWIZZ2_CHAR }
    }
    fn init(&mut self, _led: Option<u8>) -> Vec<Vec<u8>> {
        // BuWizz 2 : niveau de puissance « normal » (2 sur 4).
        if self.v3 { vec![] } else { vec![vec![0x11, 0x02]] }
    }
    fn output(&mut self, port: &PortInfo, out: Output, _p: ChannelParams) -> Vec<Vec<u8>> {
        if let Some(slot) = self.values.get_mut(port.id as usize) {
            *slot = out.value;
        }
        vec![self.frame()]
    }
    fn stop_all(&mut self, _ports: &[PortInfo]) -> Vec<Vec<u8>> {
        self.values = [0.0; 6];
        vec![self.frame()]
    }
    fn keepalive(&self) -> Option<Duration> {
        Some(Duration::from_millis(500))
    }
}

// ------------------------------------------------------------- Circuit Cubes

/// Circuit Cubes : commandes texte « ±PPPc » sur l'UART BLE.
pub struct CircuitCubes;

impl CircuitCubes {
    fn command(port: u8, v: f32) -> Vec<u8> {
        let letter = (b'a' + port) as char;
        let v = v.clamp(-1.0, 1.0);
        // Les moteurs ne démarrent pas sous ~55 : on décale la plage.
        let power = if v.abs() < 0.01 {
            0
        } else {
            (55.0 + v.abs() * 200.0).round() as u32
        };
        let sign = if v < 0.0 { '-' } else { '+' };
        format!("{sign}{power:03}{letter}").into_bytes()
    }
}

impl Protocol for CircuitCubes {
    fn service(&self) -> Uuid {
        NUS_SERVICE
    }
    fn write_char(&self) -> Uuid {
        NUS_TX
    }
    fn notify_char(&self) -> Option<Uuid> {
        Some(NUS_RX)
    }
    fn write_op(&self) -> bluer::gatt::WriteOp {
        bluer::gatt::WriteOp::Request
    }
    fn init(&mut self, _led: Option<u8>) -> Vec<Vec<u8>> {
        vec![b"b".to_vec()]
    }
    fn output(&mut self, port: &PortInfo, out: Output, _p: ChannelParams) -> Vec<Vec<u8>> {
        vec![Self::command(port.id, out.value)]
    }
    fn stop_all(&mut self, ports: &[PortInfo]) -> Vec<Vec<u8>> {
        ports.iter().map(|p| Self::command(p.id, 0.0)).collect()
    }
    fn notification(&mut self, data: &[u8], status: &mut HubStatus) -> Vec<Vec<u8>> {
        // Réponse à « b » : tension de la batterie en texte (ex. « 3.92 »).
        if let Ok(t) = std::str::from_utf8(data)
            && let Ok(volts) = t.trim().parse::<f32>()
        {
            // 3 piles AAA / batterie Li-ion : 3,3 V vide, 4,2 V pleine.
            status.battery = Some((((volts - 3.3) / 0.9).clamp(0.0, 1.0) * 100.0) as u8);
        }
        vec![]
    }
}

// ------------------------------------------------------------------ WeDo 2.0

/// LEGO WeDo 2.0 Smart Hub (protocole antérieur à LWP3).
pub struct Wedo2;

impl Protocol for Wedo2 {
    fn service(&self) -> Uuid {
        WEDO2_IO_SERVICE
    }
    fn write_char(&self) -> Uuid {
        WEDO2_OUTPUT
    }
    fn notify_char(&self) -> Option<Uuid> {
        None
    }
    fn write_op(&self) -> bluer::gatt::WriteOp {
        bluer::gatt::WriteOp::Request
    }
    fn init(&mut self, led: Option<u8>) -> Vec<Vec<u8>> {
        led.map(|c| self.led(c)).unwrap_or_default()
    }
    fn output(&mut self, port: &PortInfo, out: Output, _p: ChannelParams) -> Vec<Vec<u8>> {
        let v = match out.kind {
            ChannelKind::Light => out.value.clamp(0.0, 1.0),
            _ => out.value,
        };
        vec![vec![port.id, 0x01, 0x01, signed_byte(v, 100.0)]]
    }
    fn stop_all(&mut self, ports: &[PortInfo]) -> Vec<Vec<u8>> {
        ports.iter().map(|p| vec![p.id, 0x01, 0x01, 0x00]).collect()
    }
    fn led(&mut self, color: u8) -> Vec<Vec<u8>> {
        vec![vec![0x06, 0x04, 0x01, color.min(10)]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brick_core::catalog::HubKind;

    fn port(kind: HubKind, name: &str) -> PortInfo {
        *kind.port(name).unwrap()
    }

    fn motor(v: f32) -> Output {
        Output {
            kind: ChannelKind::Motor,
            value: v,
        }
    }

    #[test]
    fn sbrick() {
        let mut p = Sbrick::new();
        let f = p.output(&port(HubKind::Sbrick, "B"), motor(-0.5), ChannelParams::default());
        assert_eq!(f[0], vec![0x01, 0, 0, 0, 1, 1, 128, 2, 0, 0, 3, 0, 0]);
        assert!(p.keepalive().is_some());
    }

    #[test]
    fn buwizz() {
        let mut p = Buwizz::new(HubKind::Buwizz2);
        let f = p.output(&port(HubKind::Buwizz2, "1"), motor(1.0), ChannelParams::default());
        assert_eq!(f[0], vec![0x10, 127, 0, 0, 0, 0]);
        let mut p = Buwizz::new(HubKind::Buwizz3);
        let f = p.output(
            &port(HubKind::Buwizz3, "B"),
            motor(-1.0),
            ChannelParams::default(),
        );
        assert_eq!(f[0], vec![0x30, 0, 0, 0, 0, 0, 0x81, 0, 0]);
    }

    #[test]
    fn circuit_cubes() {
        assert_eq!(CircuitCubes::command(0, 1.0), b"+255a");
        assert_eq!(CircuitCubes::command(2, -0.5), b"-155c");
        assert_eq!(CircuitCubes::command(1, 0.0), b"+000b");
        let mut st = HubStatus {
            name: String::new(),
            kind: HubKind::CircuitCubes,
            address: None,
            state: brick_core::ipc::LinkState::Connected,
            battery: None,
            rssi: None,
            devices: vec![],
            last_error: None,
            firmware: None,
        };
        CircuitCubes.notification(b"3.75", &mut st);
        assert_eq!(st.battery, Some(50));
    }

    #[test]
    fn reconnaissance() {
        let mut m = HashMap::new();
        m.insert(VENGIT_ID, vec![0]);
        assert_eq!(classify(&HashSet::new(), &m, "SBrick"), Some(HubKind::Sbrick));
        assert_eq!(
            classify(&HashSet::new(), &HashMap::new(), "BuWizz3"),
            Some(HubKind::Buwizz3)
        );
        assert_eq!(classify(&HashSet::new(), &HashMap::new(), "Xbox"), None);
    }
}
