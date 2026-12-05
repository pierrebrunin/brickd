//! Hubs LEGO sous firmware Pybricks, pilotés par le programme générique
//! `packaging/pybricks/brickd_hub.py` (à téléverser une fois sur le hub).
//! Pilote expérimental.

use super::{ChannelParams, Output, Protocol};
use crate::bt::PYBRICKS_SERVICE;
use brick_core::catalog::{ChannelKind, PortInfo};
use brick_core::ipc::HubStatus;
use std::time::Duration;
use uuid::Uuid;

pub const PYBRICKS_CHAR: Uuid = Uuid::from_u128(0xc5f50002_8280_46da_89f4_6d8051e4aeef);

const START_USER_PROGRAM: u8 = 0x01;
const WRITE_STDIN: u8 = 0x06;
const EVENT_STDOUT: u8 = 0x01;

pub struct Pybricks {
    /// Dernière ligne envoyée par port (renvoyée régulièrement : le
    /// programme du hub arrête tout sans consigne pendant 1 s).
    lines: Vec<Option<String>>,
    stdout: String,
}

impl Pybricks {
    pub fn new() -> Pybricks {
        Pybricks {
            lines: vec![None; 6],
            stdout: String::new(),
        }
    }

    fn stdin(line: &str) -> Vec<u8> {
        let mut v = vec![WRITE_STDIN];
        v.extend_from_slice(line.as_bytes());
        v.push(b'\n');
        v
    }

    fn line(port: &PortInfo, out: Output, p: ChannelParams) -> String {
        let pct = |v: f32| (v.clamp(-1.0, 1.0) * 100.0).round() as i32;
        match out.kind {
            ChannelKind::Light => format!("{} L {}", port.name, pct(out.value.max(0.0))),
            ChannelKind::Servo => {
                let max = if p.max_angle == 0 { 90 } else { p.max_angle } as f32;
                let angle = p.center + (out.value.clamp(-1.0, 1.0) * max).round() as i32;
                format!("{} S {angle}", port.name)
            }
            _ => format!("{} P {}", port.name, pct(out.value)),
        }
    }
}

impl Protocol for Pybricks {
    fn service(&self) -> Uuid {
        PYBRICKS_SERVICE
    }
    fn write_char(&self) -> Uuid {
        PYBRICKS_CHAR
    }
    fn write_op(&self) -> bluer::gatt::WriteOp {
        bluer::gatt::WriteOp::Request
    }
    fn init(&mut self, _led: Option<u8>) -> Vec<Vec<u8>> {
        vec![vec![START_USER_PROGRAM]]
    }
    fn output(&mut self, port: &PortInfo, out: Output, p: ChannelParams) -> Vec<Vec<u8>> {
        let line = Self::line(port, out, p);
        if let Some(slot) = self.lines.get_mut(port.id as usize) {
            *slot = Some(line.clone());
        }
        vec![Self::stdin(&line)]
    }
    fn stop_all(&mut self, _ports: &[PortInfo]) -> Vec<Vec<u8>> {
        self.lines = vec![None; 6];
        vec![Self::stdin("X")]
    }
    fn keepalive(&self) -> Option<Duration> {
        Some(Duration::from_millis(300))
    }
    fn notification(&mut self, data: &[u8], status: &mut HubStatus) -> Vec<Vec<u8>> {
        if data.first() == Some(&EVENT_STDOUT) {
            self.stdout.push_str(&String::from_utf8_lossy(&data[1..]));
            while let Some(i) = self.stdout.find('\n') {
                let line: String = self.stdout.drain(..=i).collect();
                let line = line.trim();
                if let Some(mv) = line.strip_prefix("batt ").and_then(|v| v.parse::<f32>().ok()) {
                    // 6 piles : 6,0 V vides, 9,0 V neuves.
                    status.battery = Some((((mv - 6000.0) / 3000.0).clamp(0.0, 1.0) * 100.0) as u8);
                } else if line.starts_with("ready") {
                    tracing::info!(hub = %status.name, "{}", trf!("programme Pybricks : {line}", "Pybricks program: {line}"));
                }
            }
            if self.stdout.len() > 256 {
                self.stdout.clear();
            }
        }
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brick_core::catalog::HubKind;

    #[test]
    fn lignes() {
        let a = *HubKind::Pybricks.port("A").unwrap();
        let p = ChannelParams {
            max_angle: 45,
            center: 5,
        };
        let m = |kind, value| Output { kind, value };
        assert_eq!(Pybricks::line(&a, m(ChannelKind::Motor, -0.5), p), "A P -50");
        assert_eq!(Pybricks::line(&a, m(ChannelKind::Servo, 1.0), p), "A S 50");
        assert_eq!(Pybricks::line(&a, m(ChannelKind::Light, 0.3), p), "A L 30");
        assert_eq!(Pybricks::stdin("X"), vec![0x06, b'X', b'\n']);
    }
}
