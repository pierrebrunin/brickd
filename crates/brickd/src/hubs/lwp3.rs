//! Pilote des hubs LEGO LWP3 : City Hub 88009 (référence), Technic Hub,
//! Move Hub, Duplo Train, Spike.

use super::{ChannelParams, Output, Protocol};
use crate::bt::{LWP3_CHAR, LWP3_SERVICE};
use brick_core::catalog::{ChannelKind, HubKind, PortInfo};
use brick_core::ipc::HubStatus;
use brick_core::lwp3::{self, EndState, IoEvent, Message};
use std::collections::BTreeMap;
use uuid::Uuid;

pub struct Lwp3 {
    kind: HubKind,
    attached: BTreeMap<u8, u16>,
}

impl Lwp3 {
    pub fn new(kind: HubKind) -> Lwp3 {
        Lwp3 { kind, attached: BTreeMap::new() }
    }

    fn led_port(&self) -> Option<u8> {
        self.kind.info().led_port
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
        ];
        if let (Some(p), Some(c)) = (self.led_port(), led) {
            f.push(lwp3::led_color(p, c));
        }
        f
    }

    fn output(&mut self, port: &PortInfo, out: Output, p: ChannelParams) -> Vec<Vec<u8>> {
        match out.kind {
            ChannelKind::Motor => vec![lwp3::start_power(port.id, lwp3::power_from_unit(out.value))],
            ChannelKind::Light => {
                vec![lwp3::start_power(port.id, lwp3::power_from_unit(out.value.clamp(0.0, 1.0)))]
            }
            ChannelKind::Servo => {
                let max = if p.max_angle == 0 { 90 } else { p.max_angle } as f32;
                let angle = p.center + (out.value.clamp(-1.0, 1.0) * max).round() as i32;
                vec![lwp3::goto_absolute(port.id, angle, 100, 100, EndState::Hold)]
            }
            ChannelKind::Stepper => vec![],
        }
    }

    fn stop_all(&mut self, ports: &[PortInfo]) -> Vec<Vec<u8>> {
        ports.iter().map(|p| lwp3::start_power(p.id, 0)).collect()
    }

    fn led(&mut self, color: u8) -> Vec<Vec<u8>> {
        self.led_port().map(|p| vec![lwp3::led_color(p, color)]).unwrap_or_default()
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

    fn notification(&mut self, data: &[u8], status: &mut HubStatus) {
        match lwp3::decode(data) {
            Some(Message::AttachedIo { port, event }) => {
                match event {
                    IoEvent::Attached { io_type } => {
                        tracing::debug!("port {port:#04x} : appareil {io_type:#06x} branché");
                        self.attached.insert(port, io_type);
                    }
                    IoEvent::Detached => {
                        self.attached.remove(&port);
                    }
                    IoEvent::AttachedVirtual { .. } => {}
                }
                status.devices = super::port_devices(self.kind, &self.attached);
            }
            Some(Message::HubProperty { property, data }) if property == lwp3::prop::BATTERY_VOLTAGE => {
                status.battery = data.first().copied();
            }
            Some(Message::Error { command, code }) => {
                tracing::debug!("hub : erreur {code:#04x} sur la commande {command:#04x}");
            }
            _ => {}
        }
    }
}
