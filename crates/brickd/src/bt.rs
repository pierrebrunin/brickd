//! Accès à BlueZ : adaptateur, découverte partagée, classification des appareils.

use anyhow::{Context, Result};
use bluer::{Adapter, AdapterEvent, Address, Device, DiscoveryFilter, DiscoveryTransport, Session};
use brick_core::catalog::HubKind;
use brick_core::lwp3;
use futures::StreamExt;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Service du chargeur d'amorçage des hubs LEGO (mise à jour du firmware).
pub const LWP3_BOOTLOADER_SERVICE: Uuid = Uuid::from_u128(0x00001625_1212_efde_1623_785feabcd123);
pub const LWP3_SERVICE: Uuid = Uuid::from_u128(0x00001623_1212_efde_1623_785feabcd123);
pub const LWP3_CHAR: Uuid = Uuid::from_u128(0x00001624_1212_efde_1623_785feabcd123);
pub const PYBRICKS_SERVICE: Uuid = Uuid::from_u128(0xc5f50001_8280_46da_89f4_6d8051e4aeef);

#[derive(Clone)]
pub struct Bt {
    pub session: Session,
    pub adapter: Adapter,
    discovery: Arc<Mutex<Discovery>>,
    events: broadcast::Sender<Address>,
}

#[derive(Default)]
struct Discovery {
    users: usize,
    task: Option<JoinHandle<()>>,
}

/// Maintient la découverte BLE active tant qu'il existe au moins un garde.
pub struct DiscoveryGuard {
    bt: Bt,
}

impl Drop for DiscoveryGuard {
    fn drop(&mut self) {
        let mut d = self.bt.discovery.lock().unwrap();
        d.users = d.users.saturating_sub(1);
        if d.users == 0
            && let Some(t) = d.task.take()
        {
            t.abort();
            tracing::debug!(
                "{}",
                tr!("découverte Bluetooth arrêtée", "Bluetooth discovery stopped")
            );
        }
    }
}

impl Bt {
    pub async fn new(adapter_name: Option<&str>) -> Result<Bt> {
        let session = Session::new().await.context(tr!(
            "connexion à BlueZ impossible (bluetooth.service est-il démarré ?)",
            "cannot connect to BlueZ (is bluetooth.service running?)"
        ))?;
        let adapter = match adapter_name {
            Some(n) => session.adapter(n)?,
            None => session
                .default_adapter()
                .await
                .context(tr!("aucun adaptateur Bluetooth", "no Bluetooth adapter"))?,
        };
        if !adapter.is_powered().await.unwrap_or(false) {
            tracing::info!(
                "{}",
                trf!(
                    "allumage de l'adaptateur {}",
                    "powering on adapter {}",
                    adapter.name()
                )
            );
            adapter.set_powered(true).await.context(tr!(
                "impossible d'allumer l'adaptateur Bluetooth",
                "cannot power on the Bluetooth adapter"
            ))?;
        }
        adapter
            .set_discovery_filter(DiscoveryFilter {
                transport: DiscoveryTransport::Auto,
                duplicate_data: true,
                ..Default::default()
            })
            .await
            .ok();
        let (events, _) = broadcast::channel(256);
        Ok(Bt {
            session,
            adapter,
            discovery: Arc::new(Mutex::new(Discovery::default())),
            events,
        })
    }

    /// Démarre (ou partage) la découverte BLE.
    pub fn discover(&self) -> DiscoveryGuard {
        let mut d = self.discovery.lock().unwrap();
        d.users += 1;
        if d.task.as_ref().is_none_or(|t| t.is_finished()) {
            let adapter = self.adapter.clone();
            let tx = self.events.clone();
            d.task = Some(tokio::spawn(async move {
                loop {
                    match adapter.discover_devices_with_changes().await {
                        Ok(stream) => {
                            tracing::debug!(
                                "{}",
                                tr!("découverte Bluetooth démarrée", "Bluetooth discovery started")
                            );
                            let mut stream = std::pin::pin!(stream);
                            while let Some(ev) = stream.next().await {
                                if let AdapterEvent::DeviceAdded(addr) = ev {
                                    let _ = tx.send(addr);
                                }
                            }
                        }
                        Err(e) => tracing::warn!(
                            "{}",
                            trf!(
                                "découverte Bluetooth impossible : {e}",
                                "Bluetooth discovery failed: {e}"
                            )
                        ),
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
            }));
        }
        DiscoveryGuard { bt: self.clone() }
    }

    /// Adresses des appareils vus (ou mis à jour) pendant la découverte.
    pub fn seen(&self) -> broadcast::Receiver<Address> {
        self.events.subscribe()
    }

    pub fn device(&self, addr: Address) -> Result<Device> {
        Ok(self.adapter.device(addr)?)
    }
}

pub fn parse_addr(s: &str) -> Result<Address> {
    s.parse().map_err(|_| {
        anyhow::anyhow!(
            "{}",
            trf!(
                "adresse Bluetooth invalide : {s}",
                "invalid Bluetooth address: {s}"
            )
        )
    })
}

pub fn fmt_addr(a: Address) -> String {
    a.to_string().to_uppercase()
}

/// Ce que brickd sait d'un appareil vu en BLE.
#[derive(Debug, Clone)]
pub struct Classified {
    pub kind: Option<HubKind>,
    pub bootloader: bool,
}

/// Reconnaît un hub à partir de ses annonces.
pub async fn classify_hub(dev: &Device) -> Option<Classified> {
    let uuids = dev.uuids().await.ok().flatten().unwrap_or_default();
    let mdata = dev.manufacturer_data().await.ok().flatten().unwrap_or_default();
    let name = dev.name().await.ok().flatten().unwrap_or_default();

    if uuids.contains(&LWP3_BOOTLOADER_SERVICE) {
        return Some(Classified {
            kind: None,
            bootloader: true,
        });
    }
    // Un hub sous Pybricks peut garder les données fabricant LEGO.
    if uuids.contains(&PYBRICKS_SERVICE) {
        return Some(Classified {
            kind: Some(HubKind::Pybricks),
            bootloader: false,
        });
    }
    if let Some(data) = mdata.get(&lwp3::MANUFACTURER_ID)
        && let Some(adv) = lwp3::parse_manufacturer_data(data)
        && let Some(kind) = HubKind::from_lwp3_system_type(adv.system_type)
    {
        return Some(Classified {
            kind: Some(kind),
            bootloader: false,
        });
    }
    if uuids.contains(&LWP3_SERVICE) {
        return Some(Classified {
            kind: None,
            bootloader: false,
        });
    }
    if let Some(kind) = crate::hubs::classify_other(&uuids, &mdata, &name) {
        return Some(Classified {
            kind: Some(kind),
            bootloader: false,
        });
    }
    None
}

/// L'appareil BlueZ est-il une manette de jeu ?
pub async fn is_gamepad(dev: &Device) -> bool {
    if dev.icon().await.ok().flatten().as_deref() == Some("input-gaming") {
        return true;
    }
    // Apparence BLE 0x03C4 = manette, 0x03C3 = joystick.
    if matches!(dev.appearance().await.ok().flatten(), Some(0x03C4 | 0x03C3)) {
        return true;
    }
    // Classe BR/EDR : périphérique (0x05) / manette (sous-classe 0x02).
    if let Ok(Some(class)) = dev.class().await
        && (class >> 8) & 0x1F == 0x05
        && (class >> 2) & 0x0F == 0x02
    {
        return true;
    }
    false
}
