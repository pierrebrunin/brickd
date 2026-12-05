//! Mode apprentissage : on agit sur la manette au lieu de taper des noms.

use crate::client::{self, Background};
use anyhow::Result;
use brick_core::controls::{self, ControlKind};
use brick_core::ipc::{InputEvent, WatchInputs, method};
use std::time::{Duration, Instant};

pub struct Learner {
    bg: Background<InputEvent>,
}

/// Commande détectée.
#[derive(Debug, Clone)]
pub struct Learned {
    /// Alias de la manette (ou `_<n>` si elle n'est pas déclarée).
    pub controller: String,
    /// Adresse Bluetooth ou chemin du périphérique.
    pub device: String,
    pub control: String,
    /// Valeur extrême observée (signe = sens de l'axe).
    pub value: f32,
}

const AXIS_THRESHOLD: f32 = 0.6;

/// Repère un appui complet (actionné puis relâché) dans un flux d'événements.
#[derive(Default)]
pub struct Detector {
    found: Option<Learned>,
}

impl Detector {
    pub fn feed(&mut self, ev: InputEvent) -> Option<Learned> {
        match &mut self.found {
            None => {
                // Au repos, sticks et gâchettes valent 0 une fois normalisés.
                let active = match controls::kind(&ev.control) {
                    ControlKind::Button => ev.value > 0.5,
                    _ => ev.value.abs() > AXIS_THRESHOLD,
                };
                if active {
                    self.found = Some(Learned {
                        controller: ev.controller,
                        device: ev.device,
                        control: ev.control,
                        value: ev.value,
                    });
                }
                None
            }
            Some(f) => {
                if ev.controller == f.controller && ev.control == f.control {
                    if ev.value.abs() > f.value.abs() {
                        f.value = ev.value;
                    }
                    let released = match controls::kind(&f.control) {
                        ControlKind::Button => ev.value < 0.5,
                        _ => ev.value.abs() < 0.3,
                    };
                    if released {
                        return self.found.take();
                    }
                }
                None
            }
        }
    }
}

impl Learner {
    /// `exclusive` : suspend le pilotage des moteurs pendant l'apprentissage.
    pub fn start(exclusive: bool) -> Result<Learner> {
        Ok(Learner {
            bg: client::background(method::INPUT_WATCH, WatchInputs { exclusive })?,
        })
    }

    fn drain(&self) {
        while self.bg.rx.try_recv().is_ok() {}
    }

    /// Attend qu'une commande soit actionnée, puis relâchée.
    /// `only` : manette imposée (alias).
    pub fn wait(&self, timeout: Duration, only: Option<&str>) -> Option<Learned> {
        self.drain();
        let end = Instant::now() + timeout;
        let mut d = Detector::default();
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return d.found;
            }
            let Ok(ev) = self.bg.rx.recv_timeout(left.min(Duration::from_millis(200))) else {
                if let Some(f) = &d.found {
                    // Relâchement non vu (événement perdu) : on garde la détection.
                    if Instant::now() + Duration::from_millis(1500) > end {
                        return Some(f.clone());
                    }
                }
                continue;
            };
            if only.is_some_and(|o| o != ev.controller) {
                continue;
            }
            if let Some(l) = d.feed(ev) {
                return Some(l);
            }
        }
    }

    /// Événements reçus depuis le dernier appel, sans attendre au-delà de
    /// `timeout`.
    pub fn poll(&self, d: &mut Detector, timeout: Duration) -> Option<Learned> {
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.bg.rx.recv_timeout(left) {
                Ok(ev) => {
                    if let Some(l) = d.feed(ev) {
                        return Some(l);
                    }
                }
                Err(_) => return None,
            }
            if left.is_zero() {
                return None;
            }
        }
    }

    /// Oublie les événements en attente.
    pub fn flush(&self) {
        self.drain();
    }

    /// Comme [`wait`](Self::wait), avec message et nouvel essai.
    pub fn ask(&self, prompt: &str, only: Option<&str>) -> Result<Learned> {
        loop {
            println!("  {prompt}");
            if let Some(l) = self.wait(Duration::from_secs(20), only) {
                println!(
                    "{}",
                    trf!(
                        "    → {} détecté{}",
                        "    → {} detected{}",
                        controls::label(&l.control),
                        if l.controller.starts_with('_') {
                            String::new()
                        } else {
                            format!(" ({})", l.controller)
                        }
                    )
                );
                return Ok(l);
            }
            if !crate::ui::confirm(
                tr!("Rien détecté. Réessayer ?", "Nothing detected. Try again?"),
                true,
            )? {
                anyhow::bail!("{}", tr!("aucune commande détectée", "no control detected"));
            }
        }
    }
}
