//! Manettes vues par le noyau (/dev/input/event*) : détection à chaud,
//! lecture des événements, traduction en noms normalisés, vibration.

use crate::sync::LockExt;
use brick_core::controls::{AbsRange, DeviceDesc, Layout};
use evdev::{Device, EventSummary, FFEffectData, FFEffectKind, FFReplay, FFTrigger};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct GamepadDev {
    pub path: String,
    pub name: String,
    /// Adresse Bluetooth en majuscules (manettes Bluetooth).
    pub mac: Option<String>,
    pub vendor: u16,
    pub product: u16,
    pub usb: bool,
}

#[derive(Debug)]
pub enum InputMsg {
    Added(GamepadDev),
    Event {
        path: String,
        control: String,
        value: f32,
    },
    Removed {
        path: String,
    },
}

enum DevCmd {
    Rumble(Duration),
}

/// Chemin → (description, canal de commandes de la tâche de lecture).
type Registry = Arc<Mutex<HashMap<String, (GamepadDev, mpsc::Sender<DevCmd>)>>>;

#[derive(Clone)]
pub struct Inputs {
    devices: Registry,
}

const BUS_USB: u16 = 0x03;

/// L'identifiant `uniq` d'evdev ressemble-t-il à une adresse Bluetooth ?
fn mac_from_uniq(u: &str) -> Option<String> {
    let u = u.trim().to_uppercase();
    brick_core::config::valid_mac(&u).then_some(u)
}

fn describe(dev: &Device) -> DeviceDesc {
    let id = dev.input_id();
    let keys = dev
        .supported_keys()
        .map(|k| k.iter().map(|c| c.0).collect())
        .unwrap_or_default();
    let abs = dev
        .get_absinfo()
        .map(|it| {
            it.map(|(code, info)| {
                (
                    code.0,
                    AbsRange {
                        min: info.minimum(),
                        max: info.maximum(),
                        flat: info.flat(),
                    },
                )
            })
            .collect()
        })
        .unwrap_or_default();
    DeviceDesc {
        vendor: id.vendor(),
        product: id.product(),
        keys,
        abs,
    }
}

impl Inputs {
    /// Lance la surveillance de /dev/input.
    /// `keyboards` : accepter aussi les claviers.
    pub fn start(tx: mpsc::Sender<InputMsg>, keyboards: bool) -> Inputs {
        let inputs = Inputs {
            devices: Arc::new(Mutex::new(HashMap::new())),
        };
        let me = inputs.clone();
        tokio::spawn(async move {
            let mut ignored: HashSet<PathBuf> = HashSet::new();
            let mut denied_logged = false;
            loop {
                let present: HashSet<PathBuf> = std::fs::read_dir("/dev/input")
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("event"))
                    })
                    .collect();
                ignored.retain(|p| present.contains(p));
                for p in &present {
                    let key = p.to_string_lossy().to_string();
                    if ignored.contains(p) || me.devices.locked().contains_key(&key) {
                        continue;
                    }
                    match me.open(p, tx.clone(), keyboards) {
                        Ok(true) => {}
                        Ok(false) => {
                            ignored.insert(p.clone());
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                            if !denied_logged {
                                tracing::warn!(
                                    "{}",
                                    trf!(
                                        "accès refusé à {} : ajouter l'utilisateur au groupe `input`",
                                        "access denied to {}: add the user to the `input` group",
                                        p.display()
                                    )
                                );
                                denied_logged = true;
                            }
                            ignored.insert(p.clone());
                        }
                        Err(e) => {
                            tracing::debug!("{} : {e}", p.display());
                            ignored.insert(p.clone());
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
        inputs
    }

    /// Ouvre un périphérique ; `Ok(false)` si ce n'est pas une manette.
    fn open(&self, path: &Path, tx: mpsc::Sender<InputMsg>, keyboards: bool) -> std::io::Result<bool> {
        let dev = Device::open(path)?;
        let desc = describe(&dev);
        if !desc.is_gamepad() && !(keyboards && desc.is_keyboard()) {
            return Ok(false);
        }
        let layout = Layout::for_device(&desc);
        let key = path.to_string_lossy().to_string();
        let info = GamepadDev {
            path: key.clone(),
            name: dev.name().unwrap_or(tr!("manette", "controller")).to_string(),
            mac: dev.unique_name().and_then(mac_from_uniq),
            vendor: desc.vendor,
            product: desc.product,
            usb: dev.input_id().bus_type().0 == BUS_USB,
        };
        tracing::info!(
            "{}",
            trf!(
                "manette détectée : {} ({}) {}",
                "controller detected: {} ({}) {}",
                info.name,
                info.mac.as_deref().unwrap_or("USB"),
                key
            )
        );
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        self.devices
            .lock()
            .unwrap()
            .insert(key.clone(), (info.clone(), cmd_tx));
        let stream = dev.into_event_stream()?;
        let devices = self.devices.clone();
        tokio::spawn(async move {
            let _ = tx.send(InputMsg::Added(info)).await;
            read_loop(stream, layout, &key, &tx, cmd_rx).await;
            devices.locked().remove(&key);
            tracing::info!("{}", trf!("manette retirée : {key}", "controller removed: {key}"));
            let _ = tx.send(InputMsg::Removed { path: key }).await;
        });
        Ok(true)
    }

    pub fn list(&self) -> Vec<GamepadDev> {
        let mut v: Vec<GamepadDev> = self
            .devices
            .lock()
            .unwrap()
            .values()
            .map(|(d, _)| d.clone())
            .collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        v
    }

    /// Fait vibrer un périphérique (chemin /dev/input).
    pub async fn rumble(&self, path: &str, d: Duration) -> bool {
        let tx = self.devices.locked().get(path).map(|(_, tx)| tx.clone());
        match tx {
            Some(tx) => tx.send(DevCmd::Rumble(d)).await.is_ok(),
            None => false,
        }
    }
}

async fn read_loop(
    mut stream: evdev::EventStream,
    layout: Layout,
    path: &str,
    tx: &mpsc::Sender<InputMsg>,
    mut cmds: mpsc::Receiver<DevCmd>,
) {
    // Conservé tant que la vibration joue (le détruire l'annule).
    let mut _effect = None;
    loop {
        tokio::select! {
            ev = stream.next_event() => {
                let Ok(ev) = ev else { return };
                let out = match ev.destructure() {
                    EventSummary::Key(_, code, v) => layout.key(code.0, v).into_iter().collect(),
                    EventSummary::AbsoluteAxis(_, code, v) => layout.abs(code.0, v),
                    _ => vec![],
                };
                for n in out {
                    let msg = InputMsg::Event { path: path.to_string(), control: n.control, value: n.value };
                    if tx.send(msg).await.is_err() {
                        return;
                    }
                }
            }
            c = cmds.recv() => match c {
                Some(DevCmd::Rumble(d)) => {
                    let data = FFEffectData {
                        direction: 0,
                        trigger: FFTrigger::default(),
                        replay: FFReplay { length: d.as_millis().min(u16::MAX as u128) as u16, delay: 0 },
                        kind: FFEffectKind::Rumble { strong_magnitude: 0xA000, weak_magnitude: 0xA000 },
                    };
                    match stream.device_mut().upload_ff_effect(data) {
                        Ok(mut e) => {
                            if let Err(err) = e.play(1) {
                                tracing::debug!("{}", trf!("vibration : {err}", "rumble: {err}"));
                            }
                            _effect = Some(e);
                        }
                        Err(err) => tracing::debug!("{}", trf!("vibration non disponible : {err}", "rumble not available: {err}")),
                    }
                }
                None => return,
            }
        }
    }
}
