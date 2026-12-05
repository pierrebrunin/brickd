//! Connexions ouvertes par le démon : hubs de la création active,
//! télécommandes LEGO, et hubs ouverts par les assistants (« sondes »).

use crate::bt;
use crate::hubs::{ChannelParams, HubHandle, HubSpec};
use crate::input::InputMsg;
use anyhow::{Result, anyhow};
use bluer::Address;
use brick_core::catalog::{HubKind, led_color_index};
use brick_core::config::{self, ControllerType, Creation, Issue};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Démarre la tâche d'un hub (BlueZ en service, hub simulé en test).
pub type Spawner = Arc<dyn Fn(HubSpec) -> Result<HubHandle> + Send + Sync>;

/// Durée de vie d'une sonde sans utilisation.
const PROBE_IDLE: Duration = Duration::from_secs(120);

pub struct Links {
    spawn: Spawner,
    pub hubs: BTreeMap<String, Arc<HubHandle>>,
    /// Télécommandes LEGO (alias → connexion).
    pub remotes: BTreeMap<String, Arc<HubHandle>>,
    /// Connexions ouvertes par les assistants (hubs hors création).
    pub probes: HashMap<Address, (Arc<HubHandle>, Instant)>,
}

impl Links {
    pub fn new(spawn: Spawner) -> Links {
        Links {
            spawn,
            hubs: BTreeMap::new(),
            remotes: BTreeMap::new(),
            probes: HashMap::new(),
        }
    }

    /// Plus de création : hubs et télécommandes sont libérés (leurs moteurs
    /// s'arrêtent avant la déconnexion).
    pub fn clear(&mut self) {
        self.hubs.clear();
        self.remotes.clear();
    }

    /// Aligne les connexions sur la création. Les connexions dont la
    /// configuration n'a pas changé sont gardées. Renvoie les problèmes.
    pub fn sync(&mut self, creation: &Creation, input_tx: &mpsc::Sender<InputMsg>) -> Vec<Issue> {
        let mut issues = vec![];
        let mut hubs = BTreeMap::new();
        for (hname, h) in &creation.hubs {
            let spec = match hub_spec(hname, h) {
                Ok(s) => s,
                Err(e) => {
                    issues.push(Issue {
                        error: true,
                        message: format!("{e:#}"),
                    });
                    continue;
                }
            };
            if let Some(old) = self.hubs.get(hname)
                && same_spec(&old.spec, &spec)
            {
                hubs.insert(hname.clone(), old.clone());
                continue;
            }
            // Un assistant a peut-être déjà une connexion vers ce hub.
            self.probes.remove(&spec.address);
            match (self.spawn)(spec) {
                Ok(hh) => {
                    hubs.insert(hname.clone(), Arc::new(hh));
                }
                Err(e) => issues.push(Issue {
                    error: true,
                    message: trf!("hub « {hname} » : {e:#}", "hub “{hname}”: {e:#}"),
                }),
            }
        }
        self.hubs = hubs;

        let mut remotes = BTreeMap::new();
        for (alias, cc) in &creation.controllers {
            if cc.kind != ControllerType::LegoRemote {
                continue;
            }
            let Some(addr) = cc.mac.as_deref().and_then(|m| bt::parse_addr(m).ok()) else {
                continue;
            };
            if let Some(old) = self.remotes.get(alias)
                && old.spec.address == addr
            {
                remotes.insert(alias.clone(), old.clone());
                continue;
            }
            self.probes.remove(&addr);
            let spec = HubSpec {
                name: alias.clone(),
                kind: HubKind::LegoRemote,
                address: addr,
                led: None,
                channels: Default::default(),
                inputs: Some(input_tx.clone()),
            };
            match (self.spawn)(spec) {
                Ok(h) => {
                    remotes.insert(alias.clone(), Arc::new(h));
                }
                Err(e) => issues.push(Issue {
                    error: true,
                    message: trf!("télécommande « {alias} » : {e:#}", "remote “{alias}”: {e:#}"),
                }),
            }
        }
        self.remotes = remotes;
        issues
    }

    /// Connexion vers un hub pour un assistant : celle de la création si le
    /// hub en fait partie, sinon une sonde.
    pub fn probe(&mut self, address: Address, kind: HubKind) -> Result<Arc<HubHandle>> {
        if let Some(h) = self.find(address) {
            return Ok(h);
        }
        if let Some((h, used)) = self.probes.get_mut(&address) {
            *used = Instant::now();
            return Ok(h.clone());
        }
        let spec = HubSpec {
            name: format!("assistant-{}", bt::fmt_addr(address)),
            kind,
            address,
            led: None,
            channels: Default::default(),
            inputs: None,
        };
        let h = Arc::new((self.spawn)(spec)?);
        self.probes.insert(address, (h.clone(), Instant::now()));
        Ok(h)
    }

    pub fn release_probe(&mut self, address: Address) {
        self.probes.remove(&address);
    }

    /// Libère les sondes inutilisées depuis longtemps.
    pub fn expire_probes(&mut self) {
        self.probes.retain(|_, (_, used)| used.elapsed() < PROBE_IDLE);
    }

    /// Hub ou télécommande de la création à cette adresse.
    pub fn find(&self, address: Address) -> Option<Arc<HubHandle>> {
        self.hubs
            .values()
            .chain(self.remotes.values())
            .find(|h| h.spec.address == address)
            .cloned()
    }

    /// Hubs dont il faut arrêter les moteurs à l'arrêt du démon.
    pub fn motor_hubs(&self) -> Vec<Arc<HubHandle>> {
        self.hubs
            .values()
            .cloned()
            .chain(self.probes.values().map(|(h, _)| h.clone()))
            .collect()
    }
}

pub fn hub_spec(name: &str, h: &config::HubConfig) -> Result<HubSpec> {
    let address = bt::parse_addr(h.address.as_deref().ok_or_else(|| {
        anyhow!(
            "{}",
            trf!(
                "hub « {name} » : adresse manquante",
                "hub “{name}”: address missing"
            )
        )
    })?)?;
    let channels = h
        .channels
        .iter()
        .map(|(p, c)| {
            (
                p.to_uppercase(),
                (
                    c.kind,
                    ChannelParams {
                        max_angle: c.max_angle.unwrap_or(90),
                        center: c.center.unwrap_or(0),
                    },
                ),
            )
        })
        .collect();
    Ok(HubSpec {
        name: name.to_string(),
        kind: h.kind,
        address,
        led: h.led.as_deref().and_then(led_color_index),
        channels,
        inputs: None,
    })
}

fn same_spec(a: &HubSpec, b: &HubSpec) -> bool {
    a.name == b.name
        && a.kind == b.kind
        && a.address == b.address
        && a.led == b.led
        && a.channels.len() == b.channels.len()
        && a.channels
            .iter()
            .zip(&b.channels)
            .all(|((pa, (ka, ca)), (pb, (kb, cb)))| {
                pa == pb && ka == kb && ca.max_angle == cb.max_angle && ca.center == cb.center
            })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hubs::transport::sim::Sim;
    use std::sync::Mutex;

    /// Hubs simulés créés : (nom, hub).
    type Made = Arc<Mutex<Vec<(String, Sim)>>>;

    /// Fabrique de hubs simulés, qui garde trace de chacun.
    fn spawner() -> (Spawner, Made) {
        let made: Made = Default::default();
        let m = made.clone();
        let spawn: Spawner = Arc::new(move |spec: HubSpec| {
            let sim = Sim::default();
            m.lock().unwrap().push((spec.name.clone(), sim.clone()));
            HubHandle::spawn_with(Box::new(sim), spec)
        });
        (spawn, made)
    }

    fn creation(led: &str) -> Creation {
        config::parse_creation(&format!(
            r#"
name = "t"
[hubs.loco]
type = "lego-city"
address = "90:84:2B:00:00:01"
led = "{led}"
[hubs.loco.channels]
A = {{ kind = "motor" }}
"#
        ))
        .unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn rechargement_garde_les_connexions_inchangees() {
        let (spawn, made) = spawner();
        let (tx, _rx) = mpsc::channel(8);
        let mut l = Links::new(spawn);
        assert!(l.sync(&creation("blue"), &tx).is_empty());
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(l.hubs["loco"].is_connected());
        assert!(l.sync(&creation("blue"), &tx).is_empty());
        assert_eq!(made.lock().unwrap().len(), 1, "connexion gardée");
        // Configuration changée : nouvelle connexion, l'ancienne est libérée.
        l.sync(&creation("red"), &tx);
        assert_eq!(made.lock().unwrap().len(), 2);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let first = made.lock().unwrap()[0].1.clone();
        assert_eq!(first.disconnects(), 1, "ancienne connexion fermée proprement");
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(first.connects(), 1, "l'ancienne connexion ne revient pas");
    }

    #[tokio::test(start_paused = true)]
    async fn sonde_reprise_par_la_creation() {
        let (spawn, made) = spawner();
        let (tx, _rx) = mpsc::channel(8);
        let mut l = Links::new(spawn);
        let addr = bt::parse_addr("90:84:2B:00:00:01").unwrap();
        let p = l.probe(addr, HubKind::LegoCity).unwrap();
        // Même adresse : la sonde est réutilisée.
        assert!(Arc::ptr_eq(&p, &l.probe(addr, HubKind::LegoCity).unwrap()));
        drop(p);
        l.sync(&creation("blue"), &tx);
        assert!(l.probes.is_empty(), "la création prend le relais");
        // Les assistants utilisent alors la connexion de la création.
        let h = l.probe(addr, HubKind::LegoCity).unwrap();
        assert!(Arc::ptr_eq(&h, &l.hubs["loco"]));
        assert_eq!(made.lock().unwrap().len(), 2);
    }
}
