//! Pilote des hubs LEGO LWP3 : City Hub 88009 (référence), Technic Hub,
//! Move Hub, Duplo Train, Spike, et télécommande 88010.

use super::{ChannelParams, HubSpec, Output, Protocol};
use crate::bt::{LWP3_CHAR, LWP3_SERVICE};
use brick_core::catalog::{self, ChannelKind, HubKind, PortInfo};
use brick_core::ipc::HubStatus;
use brick_core::lwp3::{self, EndState, IoEvent, Message, RemoteKey};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

/// Mode « position absolue » des moteurs angulaires.
const MODE_APOS: u8 = 3;
/// Mode « touches » de la télécommande.
const MODE_RCKEY: u8 = 0;

pub struct Lwp3 {
    kind: HubKind,
    attached: BTreeMap<u8, u16>,
    /// Ports configurés en servo : paramètres.
    servos: HashMap<u8, ChannelParams>,
    /// Ports en attente de leur position absolue (calibration).
    pending_apos: HashSet<u8>,
    /// Télécommande : dernière touche par côté (0 = gauche, 1 = droite).
    remote: [RemoteKey; 2],
    inputs: Vec<(String, f32)>,
}

impl Lwp3 {
    pub fn new(spec: &HubSpec) -> Lwp3 {
        let servos = spec
            .channels
            .iter()
            .filter(|(_, (k, _))| *k == ChannelKind::Servo)
            .filter_map(|(p, (_, params))| Some((spec.kind.port(p)?.id, *params)))
            .collect();
        Lwp3 {
            kind: spec.kind,
            attached: BTreeMap::new(),
            servos,
            pending_apos: HashSet::new(),
            remote: [RemoteKey::Released; 2],
            inputs: vec![],
        }
    }

    fn led_port(&self) -> Option<u8> {
        self.kind.info().led_port
    }

    fn remote_key(&mut self, side: usize, key: RemoteKey) {
        let prefix = if side == 0 { "L" } else { "R" };
        let name = |k: RemoteKey| match k {
            RemoteKey::Plus => Some("Plus"),
            RemoteKey::Minus => Some("Minus"),
            RemoteKey::Stop => Some("Stop"),
            RemoteKey::Released => None,
        };
        let prev = self.remote[side];
        if prev == key {
            return;
        }
        if let Some(n) = name(prev) {
            self.inputs.push((format!("{prefix}_{n}"), 0.0));
        }
        if let Some(n) = name(key) {
            self.inputs.push((format!("{prefix}_{n}"), 1.0));
        }
        self.remote[side] = key;
    }
}

impl Protocol for Lwp3 {
    fn service(&self) -> Uuid {
        LWP3_SERVICE
    }

    fn write_char(&self) -> Uuid {
        LWP3_CHAR
    }

    fn init(&mut self, led: Option<u8>) -> Vec<Vec<u8>> {
        let mut f = vec![
            lwp3::property_enable_updates(lwp3::prop::BATTERY_VOLTAGE),
            lwp3::property_request(lwp3::prop::BATTERY_VOLTAGE),
            lwp3::property_request(lwp3::prop::FW_VERSION),
        ];
        if self.kind == HubKind::LegoRemote {
            f.push(lwp3::input_format_setup(0, MODE_RCKEY, 1, true));
            f.push(lwp3::input_format_setup(1, MODE_RCKEY, 1, true));
            f.push(lwp3::property_enable_updates(lwp3::prop::BUTTON));
        }
        if let Some(p) = self.led_port() {
            // LED de la couleur choisie (vert par défaut pour la télécommande :
            // « connectée à brickd »).
            let c = led.or((self.kind == HubKind::LegoRemote).then_some(6));
            if let Some(c) = c {
                f.push(lwp3::led_color(p, c));
            }
        }
        f
    }

    fn output(&mut self, port: &PortInfo, out: Output, p: ChannelParams) -> Vec<Vec<u8>> {
        match out.kind {
            ChannelKind::Motor => vec![lwp3::start_power(port.id, lwp3::power_from_unit(out.value))],
            ChannelKind::Light => {
                vec![lwp3::start_power(
                    port.id,
                    lwp3::power_from_unit(out.value.clamp(0.0, 1.0)),
                )]
            }
            ChannelKind::Servo => vec![servo_frame(port.id, out.value, p)],
            ChannelKind::Stepper => vec![],
        }
    }

    fn stop_all(&mut self, ports: &[PortInfo]) -> Vec<Vec<u8>> {
        ports.iter().map(|p| lwp3::start_power(p.id, 0)).collect()
    }

    fn led(&mut self, color: u8) -> Vec<Vec<u8>> {
        self.led_port()
            .map(|p| vec![lwp3::led_color(p, color)])
            .unwrap_or_default()
    }

    fn rename(&mut self, name: &str) -> Option<Vec<Vec<u8>>> {
        Some(vec![lwp3::set_advertising_name(name)])
    }

    fn switch_off(&mut self) -> Option<Vec<Vec<u8>>> {
        Some(vec![lwp3::switch_off()])
    }

    fn step(&mut self, port: &PortInfo, degrees: i32) -> Vec<Vec<u8>> {
        let speed = if degrees < 0 { -60 } else { 60 };
        vec![lwp3::start_speed_for_degrees(
            port.id,
            degrees.unsigned_abs(),
            speed,
            100,
            EndState::Brake,
        )]
    }

    fn notification(&mut self, data: &[u8], status: &mut HubStatus) -> Vec<Vec<u8>> {
        let mut out = vec![];
        match lwp3::decode(data) {
            Some(Message::AttachedIo { port, event }) => {
                match event {
                    IoEvent::Attached { io_type } => {
                        tracing::debug!(
                            "{}",
                            trf!(
                                "port {port:#04x} : appareil {io_type:#06x} branché",
                                "port {port:#04x}: device {io_type:#06x} attached"
                            )
                        );
                        self.attached.insert(port, io_type);
                        // Servo à position absolue : on lit la position pour
                        // aligner le zéro de l'encodeur sur le repère du moteur.
                        if self.servos.contains_key(&port) && catalog::lwp3_io_has_absolute_position(io_type)
                        {
                            self.pending_apos.insert(port);
                            out.push(lwp3::input_format_setup(port, MODE_APOS, 1, true));
                        }
                    }
                    IoEvent::Detached => {
                        self.attached.remove(&port);
                        self.pending_apos.remove(&port);
                    }
                    IoEvent::AttachedVirtual { .. } => {}
                }
                if !self.kind.is_controller() {
                    status.devices = super::port_devices(self.kind, &self.attached);
                }
            }
            Some(Message::PortValue { port, data }) => {
                if self.pending_apos.remove(&port) && data.len() >= 2 {
                    let apos = i16::from_le_bytes([data[0], data[1]]) as i32;
                    tracing::debug!(
                        "{}",
                        trf!(
                            "port {port:#04x} : position absolue {apos}°",
                            "port {port:#04x}: absolute position {apos}°"
                        )
                    );
                    out.push(lwp3::input_format_setup(port, MODE_APOS, 1, false));
                    out.push(lwp3::preset_encoder(port, apos));
                    if let Some(p) = self.servos.get(&port) {
                        out.push(servo_frame(port, 0.0, *p));
                    }
                } else if self.kind == HubKind::LegoRemote
                    && port <= 1
                    && let Some(v) = data.first()
                {
                    self.remote_key(port as usize, lwp3::decode_remote_key(*v));
                }
            }
            Some(Message::HubProperty { property, data }) => match property {
                lwp3::prop::BATTERY_VOLTAGE => status.battery = data.first().copied(),
                lwp3::prop::FW_VERSION if data.len() >= 4 => {
                    let v = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                    status.firmware = Some(lwp3::decode_version(v));
                }
                lwp3::prop::BUTTON if self.kind == HubKind::LegoRemote => {
                    let pressed = data.first().is_some_and(|b| *b != 0);
                    self.inputs
                        .push(("Green".into(), if pressed { 1.0 } else { 0.0 }));
                }
                _ => {}
            },
            Some(Message::Error { command, code }) => {
                tracing::debug!(
                    "{}",
                    trf!(
                        "hub : erreur {code:#04x} sur la commande {command:#04x}",
                        "hub: error {code:#04x} on command {command:#04x}"
                    )
                );
            }
            _ => {}
        }
        out
    }

    fn take_inputs(&mut self) -> Vec<(String, f32)> {
        std::mem::take(&mut self.inputs)
    }
}

fn servo_frame(port: u8, value: f32, p: ChannelParams) -> Vec<u8> {
    let max = if p.max_angle == 0 { 90 } else { p.max_angle } as f32;
    let angle = p.center + (value.clamp(-1.0, 1.0) * max).round() as i32;
    lwp3::goto_absolute(port, angle, 100, 100, EndState::Hold)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bluer::Address;

    fn spec(kind: HubKind, channels: &[(&str, ChannelKind)]) -> HubSpec {
        HubSpec {
            name: "t".into(),
            kind,
            address: Address::any(),
            led: None,
            channels: channels
                .iter()
                .map(|(p, k)| {
                    (
                        p.to_string(),
                        (
                            *k,
                            ChannelParams {
                                max_angle: 90,
                                center: 10,
                            },
                        ),
                    )
                })
                .collect(),
            inputs: None,
        }
    }

    fn status() -> HubStatus {
        HubStatus {
            name: "t".into(),
            kind: HubKind::LegoTechnic,
            address: None,
            state: brick_core::ipc::LinkState::Connected,
            battery: None,
            rssi: None,
            devices: vec![],
            last_error: None,
            firmware: None,
        }
    }

    #[test]
    fn calibration_servo() {
        let mut p = Lwp3::new(&spec(HubKind::LegoTechnic, &[("D", ChannelKind::Servo)]));
        let mut st = status();
        // Moteur angulaire L gris (0x4C) branché sur D.
        let f = p.notification(
            &[0x0F, 0, 0x04, 0x03, 0x01, 0x4C, 0x00, 0, 0, 0, 0, 0, 0, 0, 0],
            &mut st,
        );
        assert_eq!(f, vec![lwp3::input_format_setup(3, MODE_APOS, 1, true)]);
        assert_eq!(st.devices[0].port, "D");
        // Position absolue reçue : -42°.
        let v = (-42i16).to_le_bytes();
        let f = p.notification(&[0x06, 0, 0x45, 0x03, v[0], v[1]], &mut st);
        assert_eq!(f[1], lwp3::preset_encoder(3, -42));
        assert_eq!(f[2], lwp3::goto_absolute(3, 10, 100, 100, EndState::Hold));
        // Les valeurs suivantes ne relancent pas la calibration.
        assert!(
            p.notification(&[0x06, 0, 0x45, 0x03, v[0], v[1]], &mut st)
                .is_empty()
        );
    }

    #[test]
    fn moteur_simple_sans_calibration() {
        brick_core::i18n::set_thread(Some(brick_core::i18n::Lang::Fr));
        let mut p = Lwp3::new(&spec(HubKind::LegoCity, &[("A", ChannelKind::Motor)]));
        let mut st = status();
        let f = p.notification(
            &[0x0F, 0, 0x04, 0x00, 0x01, 0x02, 0x00, 0, 0, 0, 0, 0, 0, 0, 0],
            &mut st,
        );
        assert!(f.is_empty());
        assert_eq!(st.devices[0].label, "moteur de train 88011");
    }

    #[test]
    fn telecommande() {
        let mut p = Lwp3::new(&spec(HubKind::LegoRemote, &[]));
        let mut st = status();
        assert!(
            p.init(None)
                .contains(&lwp3::input_format_setup(0, MODE_RCKEY, 1, true))
        );
        p.notification(&[0x05, 0, 0x45, 0x00, 0x01], &mut st);
        assert_eq!(p.take_inputs(), vec![("L_Plus".to_string(), 1.0)]);
        p.notification(&[0x05, 0, 0x45, 0x00, 0xFF], &mut st);
        assert_eq!(
            p.take_inputs(),
            vec![("L_Plus".to_string(), 0.0), ("L_Minus".to_string(), 1.0)]
        );
        p.notification(&[0x05, 0, 0x45, 0x01, 0x7F], &mut st);
        assert_eq!(p.take_inputs(), vec![("R_Stop".to_string(), 1.0)]);
        p.notification(&[0x06, 0, 0x01, 0x02, 0x06, 0x01], &mut st);
        assert_eq!(p.take_inputs(), vec![("Green".to_string(), 1.0)]);
        assert!(st.devices.is_empty());
    }
}
