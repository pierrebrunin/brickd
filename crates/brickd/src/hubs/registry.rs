//! Registre des pilotes de hubs. Ajouter un modèle, c'est : sa fiche dans
//! `brick_core::catalog::HUBS` (nom, ports, niveau de support) et, ici, le
//! pilote qui le reconnaît dans les annonces Bluetooth et le pilote.
//!
//! L'ordre compte : le premier pilote qui reconnaît une annonce l'emporte
//! (un hub sous Pybricks peut garder les données fabricant LEGO).

use super::{HubSpec, Protocol, lwp3, pybricks, thirdparty};
use crate::bt::PYBRICKS_SERVICE;
use brick_core::catalog::HubKind;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Ce qu'un appareil annonce en Bluetooth.
#[derive(Debug, Default, Clone)]
pub struct Advert {
    pub uuids: HashSet<Uuid>,
    pub mdata: HashMap<u16, Vec<u8>>,
    pub name: String,
}

pub struct Driver {
    pub name: &'static str,
    /// Modèles pilotés.
    pub handles: fn(HubKind) -> bool,
    /// Reconnaît le modèle dans une annonce.
    pub identify: fn(&Advert) -> Option<HubKind>,
    pub create: fn(&HubSpec) -> Box<dyn Protocol>,
}

pub const DRIVERS: &[Driver] = &[
    Driver {
        name: "pybricks",
        handles: |k| k == HubKind::Pybricks,
        identify: |a| a.uuids.contains(&PYBRICKS_SERVICE).then_some(HubKind::Pybricks),
        create: |_| Box::new(pybricks::Pybricks::new()),
    },
    Driver {
        name: "lwp3",
        handles: HubKind::is_lwp3,
        identify: |a| {
            let data = a.mdata.get(&brick_core::lwp3::MANUFACTURER_ID)?;
            let adv = brick_core::lwp3::parse_manufacturer_data(data)?;
            HubKind::from_lwp3_system_type(adv.system_type)
        },
        create: |s| Box::new(lwp3::Lwp3::new(s)),
    },
    Driver {
        name: "sbrick",
        handles: |k| matches!(k, HubKind::Sbrick | HubKind::SbrickPlus),
        identify: thirdparty::identify_sbrick,
        create: |_| Box::new(thirdparty::Sbrick::new()),
    },
    Driver {
        name: "buwizz",
        handles: |k| matches!(k, HubKind::Buwizz2 | HubKind::Buwizz3),
        identify: thirdparty::identify_buwizz,
        create: |s| Box::new(thirdparty::Buwizz::new(s.kind)),
    },
    Driver {
        name: "circuit-cubes",
        handles: |k| k == HubKind::CircuitCubes,
        identify: thirdparty::identify_circuit_cubes,
        create: |_| Box::new(thirdparty::CircuitCubes),
    },
    Driver {
        name: "wedo2",
        handles: |k| k == HubKind::LegoWedo2,
        identify: thirdparty::identify_wedo2,
        create: |_| Box::new(thirdparty::Wedo2),
    },
];

pub fn driver_for(kind: HubKind) -> Option<&'static Driver> {
    DRIVERS.iter().find(|d| (d.handles)(kind))
}

/// Modèle reconnu dans une annonce.
pub fn identify(a: &Advert) -> Option<HubKind> {
    DRIVERS.iter().find_map(|d| (d.identify)(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    use brick_core::catalog::{HUBS, SupportLevel};

    /// Chaque modèle annoncé comme pris en charge a exactement un pilote ;
    /// les modèles seulement envisagés n'en ont pas.
    #[test]
    fn catalogue_et_pilotes_coherents() {
        for h in HUBS {
            let n = DRIVERS.iter().filter(|d| (d.handles)(h.kind)).count();
            match h.support {
                SupportLevel::Planned => assert_eq!(n, 0, "{:?} envisagé mais piloté", h.kind),
                _ => assert_eq!(n, 1, "{:?} : {n} pilote(s)", h.kind),
            }
        }
    }

    fn advert(uuids: &[Uuid], mdata: &[(u16, &[u8])], name: &str) -> Advert {
        Advert {
            uuids: uuids.iter().copied().collect(),
            mdata: mdata.iter().map(|(k, v)| (*k, v.to_vec())).collect(),
            name: name.into(),
        }
    }

    #[test]
    fn reconnaissance() {
        // City Hub : données fabricant LEGO, type système 0x41.
        let city: &[u8] = &[0x00, 0x41, 0x00, 0x00, 0x00, 0x00];
        assert_eq!(
            identify(&advert(&[], &[(0x0397, city)], "Smart Hub")),
            Some(HubKind::LegoCity)
        );
        // Sous Pybricks, même avec les données LEGO : Pybricks l'emporte.
        assert_eq!(
            identify(&advert(&[PYBRICKS_SERVICE], &[(0x0397, city)], "Pybricks Hub")),
            Some(HubKind::Pybricks)
        );
        assert_eq!(
            identify(&advert(&[], &[(thirdparty::VENGIT_ID, &[0])], "SBrick Plus")),
            Some(HubKind::SbrickPlus)
        );
        assert_eq!(identify(&advert(&[], &[], "BuWizz3")), Some(HubKind::Buwizz3));
        assert_eq!(identify(&advert(&[], &[], "Xbox Wireless Controller")), None);
    }
}
