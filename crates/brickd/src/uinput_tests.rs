//! Tests de bout en bout avec des manettes virtuelles (uinput) : chaque
//! manette de `brick_core::gamepads` est créée dans le noyau, puis passe
//! par le vrai chemin du démon (détection dans /dev/input, lecture,
//! normalisation, mapping, consignes d'un hub simulé, débranchement).
//!
//! Il faut pouvoir écrire dans /dev/uinput et lire les /dev/input/event*
//! créés. Sinon les tests sont sautés, sauf si `BRICKD_REQUIRE_UINPUT=1`
//! (CI) : ils échouent alors.

use crate::control::{Control, HubLink};
use crate::input::{InputMsg, Inputs};
use crate::sync::LockExt;
use brick_core::engine::Engine;
use brick_core::gamepads::{self, Dpad, Fixture, Phys, Stick, Triggers};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventType, InputEvent, InputId, KeyCode, UinputAbsSetup,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

fn uinput_usable() -> bool {
    let ok = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/uinput")
        .is_ok();
    if !ok {
        skip("/dev/uinput inaccessible");
    }
    ok
}

/// Saute le test (ou échoue si la CI exige uinput).
fn skip(why: &str) {
    if std::env::var_os("BRICKD_REQUIRE_UINPUT").is_some() {
        panic!("uinput requis : {why}");
    }
    eprintln!("test uinput sauté : {why}");
}

/// Manette virtuelle, avec le nom donné (pour la retrouver).
fn create(f: &Fixture, name: &str) -> (VirtualDevice, PathBuf) {
    let mut keys = AttributeSet::<KeyCode>::new();
    for k in &f.desc.keys {
        keys.insert(KeyCode(*k));
    }
    let triggers: Vec<u16> = match f.triggers {
        Triggers::Analog { lt, rt, .. } => vec![lt, rt],
        Triggers::Digital { .. } => vec![],
    };
    let mut b = VirtualDevice::builder()
        .unwrap()
        .name(name)
        .input_id(InputId::new(BusType(f.bus), f.desc.vendor, f.desc.product, 1))
        .with_keys(&keys)
        .unwrap();
    for (code, r) in &f.desc.abs {
        let rest = if triggers.contains(code) {
            r.min
        } else {
            (r.min + r.max + 1) / 2
        };
        let info = AbsInfo::new(rest, r.min, r.max, 0, r.flat, 0);
        b = b
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode(*code), info))
            .unwrap();
    }
    let mut dev = b.build().unwrap();
    // Le nœud /dev/input apparaît après udev.
    for _ in 0..50 {
        if let Some(Ok(p)) = dev.enumerate_dev_nodes_blocking().unwrap().next() {
            return (dev, p);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{} : pas de nœud /dev/input", f.name);
}

fn key(dev: &mut VirtualDevice, code: u16, v: i32) {
    dev.emit(&[InputEvent::new(EventType::KEY.0, code, v)]).unwrap();
}

fn abs(dev: &mut VirtualDevice, code: u16, v: i32) {
    dev.emit(&[InputEvent::new(EventType::ABSOLUTE.0, code, v)])
        .unwrap();
}

/// Messages d'entrée d'un seul périphérique.
struct Watch {
    rx: mpsc::Receiver<InputMsg>,
    path: String,
}

impl Watch {
    /// Attend un message qui vérifie `pred` (les autres sont ignorés).
    async fn expect(&mut self, what: &str, pred: impl Fn(&InputMsg) -> bool) {
        let end = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let m = tokio::time::timeout_at(end, self.rx.recv())
                .await
                .unwrap_or_else(|_| panic!("{} : jamais vu « {what} »", self.path))
                .expect("canal fermé");
            let mine = match &m {
                InputMsg::Added(d) => d.path == self.path,
                InputMsg::Event { path, .. } | InputMsg::Removed { path } => *path == self.path,
            };
            if mine && pred(&m) {
                return;
            }
        }
    }

    async fn event(&mut self, control: &str, value: f32) {
        let what = format!("{control} = {value}");
        self.expect(&what, |m| {
            matches!(m, InputMsg::Event { control: c, value: v, .. } if c == control && (*v - value).abs() < 0.01)
        })
        .await;
    }
}

/// Démarre la surveillance de /dev/input et attend la manette `path`.
/// `None` : le nœud n'est pas lisible (droits).
async fn watch(path: &PathBuf) -> Option<Watch> {
    let (tx, rx) = mpsc::channel(1024);
    let _inputs = Inputs::start(tx, false);
    let mut w = Watch {
        rx,
        path: path.to_string_lossy().to_string(),
    };
    let added = tokio::time::timeout(
        Duration::from_secs(4),
        w.expect("apparition", |m| matches!(m, InputMsg::Added(_))),
    )
    .await;
    if added.is_err() {
        if std::fs::File::open(path).is_err() {
            skip(&format!("{} illisible", path.display()));
            return None;
        }
        panic!("{} : manette non détectée", path.display());
    }
    Some(w)
}

async fn check_stick(dev: &mut VirtualDevice, w: &mut Watch, s: Stick, x: &str, y: &str) {
    abs(dev, s.y, s.up);
    w.event(y, 1.0).await;
    abs(dev, s.y, s.rest);
    w.event(y, 0.0).await;
    abs(dev, s.x, s.right);
    w.event(x, 1.0).await;
    abs(dev, s.x, s.rest);
    w.event(x, 0.0).await;
}

/// Chaque manette de la table, de la création au débranchement.
#[tokio::test(flavor = "multi_thread")]
async fn chaque_manette_virtuelle() {
    if !uinput_usable() {
        return;
    }
    for f in gamepads::all() {
        let (mut dev, path) = create(&f, &format!("brickd-test {}", f.name));
        let Some(mut w) = watch(&path).await else {
            return;
        };
        for (phys, code) in &f.buttons {
            key(&mut dev, *code, 1);
            w.event(phys.expected(), 1.0).await;
            key(&mut dev, *code, 0);
            w.event(phys.expected(), 0.0).await;
        }
        check_stick(&mut dev, &mut w, f.left, "LS_X", "LS_Y").await;
        check_stick(&mut dev, &mut w, f.right, "RS_X", "RS_Y").await;
        match f.triggers {
            Triggers::Analog { rt, full, .. } => {
                abs(&mut dev, rt, full);
                w.event("RT", 1.0).await;
            }
            Triggers::Digital { rt, .. } if f.template_ready => {
                key(&mut dev, rt, 1);
                w.event("RT", 1.0).await;
            }
            Triggers::Digital { .. } => {}
        }
        match f.dpad {
            Dpad::Hat => abs(&mut dev, brick_core::controls::code::ABS_HAT0Y, -1),
            Dpad::Buttons => key(&mut dev, brick_core::controls::code::BTN_DPAD_UP, 1),
        }
        w.event("DPad_Up", 1.0).await;
        drop(dev);
        w.expect("débranchement", |m| matches!(m, InputMsg::Removed { .. }))
            .await;
    }
}

/// Hub simulé : dernières consignes reçues.
#[derive(Default)]
struct FakeHub {
    targets: Mutex<BTreeMap<String, f32>>,
}

impl HubLink for FakeHub {
    fn set_targets(&self, t: BTreeMap<String, f32>) {
        *self.targets.locked() = t;
    }
    fn is_connected(&self) -> bool {
        true
    }
}

/// Manette → mapping → hub, puis débranchement : le train s'arrête.
#[tokio::test(flavor = "multi_thread")]
async fn chaine_complete_jusqu_au_hub() {
    if !uinput_usable() {
        return;
    }
    let wanted = ["Xbox 360 filaire", "DualSense", "Nintendo Switch Pro"];
    for f in gamepads::all().into_iter().filter(|f| wanted.contains(&f.name)) {
        let name = format!("brickd-test chaîne {}", f.name);
        let creation = brick_core::config::parse_creation(&format!(
            r#"
name = "t"
[hubs.loco]
type = "lego-city"
address = "90:84:2B:00:00:01"
[hubs.loco.channels]
A = {{ kind = "motor" }}
B = {{ kind = "light" }}
[controllers.pad1]
name = "{name}"
[profiles.p]
default = true
[[profiles.p.bindings]]
input = "pad1:RT"
target = "loco:A"
mode = "axis"
range = "positive"
[[profiles.p.bindings]]
input = "pad1:A"
target = "loco:B"
mode = "toggle"
"#
        ))
        .unwrap();
        let mut ctl = Control::default();
        ctl.set_engine(Some(Engine::new(creation, None, None)));
        let hub = Arc::new(FakeHub::default());
        let hubs = BTreeMap::from([("loco".to_string(), hub.clone())]);

        let (mut dev, path) = create(&f, &name);
        let (tx, mut rx) = mpsc::channel(1024);
        let _inputs = Inputs::start(tx, false);
        let p = path.to_string_lossy().to_string();
        let port = |n: &str| hub.targets.locked().get(n).copied().unwrap_or(0.0);

        // Fait suivre les messages de notre manette au pilotage.
        let mut pump = async |ctl: &mut Control, until: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if let Ok(Some(m)) = tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
                    match m {
                        InputMsg::Added(d) if d.path == p => {
                            ctl.device_added(d);
                        }
                        InputMsg::Event { path, control, value } if path == p => {
                            ctl.input(&path, &control, value, Instant::now());
                        }
                        InputMsg::Removed { path } if path == p => {
                            ctl.device_removed(&path);
                        }
                        _ => {}
                    }
                }
                ctl.tick(Instant::now(), &hubs);
                if until() {
                    return true;
                }
            }
            false
        };

        if !pump(&mut ctl, &|| false).await && ctl.devices.is_empty() && std::fs::File::open(&path).is_err() {
            skip(&format!("{} illisible", path.display()));
            return;
        }
        assert_eq!(
            ctl.devices.get(&p).map(|(_, a)| a.as_str()),
            Some("pad1"),
            "{} : manette non reconnue par son nom",
            f.name
        );
        // Gâchette droite à fond : le train avance.
        match f.triggers {
            Triggers::Analog { rt, full, .. } => abs(&mut dev, rt, full),
            Triggers::Digital { rt, .. } => key(&mut dev, rt, 1),
        }
        assert!(
            pump(&mut ctl, &|| port("A") > 0.9).await,
            "{} : le train n'avance pas",
            f.name
        );
        // Bouton du bas : les lumières s'allument.
        let a = f.buttons.iter().find(|(ph, _)| *ph == Phys::Bottom).unwrap().1;
        key(&mut dev, a, 1);
        key(&mut dev, a, 0);
        assert!(
            pump(&mut ctl, &|| port("B") > 0.0).await,
            "{} : lumières éteintes",
            f.name
        );
        // Manette débranchée, gâchette encore enfoncée : tout s'arrête.
        drop(dev);
        assert!(
            pump(&mut ctl, &|| port("A") == 0.0).await,
            "{} : le train continue après le débranchement",
            f.name
        );
    }
}
