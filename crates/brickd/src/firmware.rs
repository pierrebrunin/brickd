//! Mise à jour du firmware des hubs LEGO par leur chargeur d'amorçage.
//!
//! Le chargeur réside dans une zone protégée de la mémoire : une écriture
//! interrompue laisse le hub en mode mise à jour, d'où l'on peut toujours
//! recommencer. Pilote expérimental.

use crate::bt::{self, Bt, LWP3_BOOTLOADER_SERVICE};
use anyhow::{Context, Result, anyhow, bail};
use bluer::gatt::WriteOp;
use bluer::gatt::remote::{Characteristic, CharacteristicWriteRequest};
use bluer::{Address, Device};
use brick_core::catalog::HubKind;
use brick_core::ipc::{BootloaderInfo, FirmwareProgress};
use brick_core::lwp3::{self, boot};
use futures::{Stream, StreamExt};
use std::pin::Pin;
use std::time::Duration;
use uuid::Uuid;

const BOOT_CHAR: Uuid = Uuid::from_u128(0x00001626_1212_efde_1623_785feabcd123);

/// Cherche un hub en mode mise à jour (ou celui indiqué).
pub async fn find(bt: &Bt, address: Option<&str>) -> Result<Address> {
    let wanted = address.map(bt::parse_addr).transpose()?;
    let _guard = bt.discover();
    let mut seen = bt.seen();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let a = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => bail!(
                "{}", tr!("aucun hub en mode mise à jour. Hub éteint, maintenir le bouton jusqu'au clignotement violet", "no hub in update mode. Hub off, hold the button until it blinks purple"
            )),
            a = seen.recv() => match a { Ok(a) => a, Err(_) => continue },
        };
        if wanted.is_some_and(|w| w != a) {
            continue;
        }
        let dev = bt.device(a)?;
        let uuids = dev.uuids().await.ok().flatten().unwrap_or_default();
        if uuids.contains(&LWP3_BOOTLOADER_SERVICE) {
            return Ok(a);
        }
    }
}

struct Session {
    dev: Device,
    ch: Characteristic,
    notes: Pin<Box<dyn Stream<Item = Vec<u8>> + Send + Sync>>,
}

impl Session {
    async fn open(bt: &Bt, addr: Address) -> Result<Session> {
        let dev = bt.device(addr)?;
        if !dev.is_connected().await.unwrap_or(false) {
            tokio::time::timeout(Duration::from_secs(15), dev.connect())
                .await
                .context(tr!("délai de connexion dépassé", "connection timed out"))??;
        }
        for _ in 0..50 {
            if dev.is_services_resolved().await.unwrap_or(false) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let mut found = None;
        for s in dev.services().await? {
            if s.uuid().await? != LWP3_BOOTLOADER_SERVICE {
                continue;
            }
            for c in s.characteristics().await? {
                if c.uuid().await? == BOOT_CHAR {
                    found = Some(c);
                }
            }
        }
        let ch = found.ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(
                    "caractéristique du chargeur introuvable",
                    "bootloader characteristic not found"
                )
            )
        })?;
        let notes = Box::pin(ch.notify().await?);
        Ok(Session { dev, ch, notes })
    }

    async fn send(&self, data: &[u8]) -> Result<()> {
        let req = CharacteristicWriteRequest {
            op_type: WriteOp::Request,
            ..Default::default()
        };
        self.ch.write_ext(data, &req).await?;
        Ok(())
    }

    /// Attend la réponse à une commande.
    async fn reply(&mut self, cmd: u8, timeout: Duration) -> Result<Vec<u8>> {
        let end = tokio::time::Instant::now() + timeout;
        loop {
            let r = tokio::time::timeout_at(end, self.notes.next())
                .await
                .map_err(|_| {
                    anyhow!(
                        "{}",
                        trf!(
                            "pas de réponse du hub à la commande {cmd:#04x}",
                            "no reply from the hub to command {cmd:#04x}"
                        )
                    )
                })?
                .ok_or_else(|| anyhow!("{}", tr!("connexion perdue", "connection lost")))?;
            if r.first() == Some(&cmd) {
                return Ok(r);
            }
        }
    }

    async fn info(&mut self) -> Result<boot::Info> {
        self.send(&[boot::GET_INFO]).await?;
        let r = self.reply(boot::GET_INFO, Duration::from_secs(5)).await?;
        boot::parse_info(&r).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!("réponse GET_INFO illisible", "unreadable GET_INFO reply")
            )
        })
    }
}

pub async fn info(bt: &Bt, address: Option<&str>) -> Result<BootloaderInfo> {
    let addr = find(bt, address).await?;
    let mut s = Session::open(bt, addr).await?;
    let i = s.info().await;
    let _ = s.dev.disconnect().await;
    let i = i?;
    Ok(BootloaderInfo {
        address: bt::fmt_addr(addr),
        version: lwp3::decode_version(i.version),
        flash_start: i.start,
        flash_end: i.end,
        hub_type: i.hub_type,
        hub_label: HubKind::from_lwp3_system_type(i.hub_type).map(|k| k.to_string()),
    })
}

/// Écrit l'image et redémarre le hub. `progress` reçoit l'avancement.
pub async fn flash(
    bt: &Bt,
    address: &str,
    data: &[u8],
    hub_type: u8,
    mut progress: impl FnMut(FirmwareProgress) -> bool,
) -> Result<()> {
    let addr = find(bt, Some(address)).await?;
    let mut s = Session::open(bt, addr).await?;
    let r = run(&mut s, data, hub_type, &mut progress).await;
    if r.is_err() {
        let _ = s.dev.disconnect().await;
    }
    r.map_err(|e| {
        anyhow!(
            "{}",
            trf!(
                "{e:#}. Le hub reste en mode mise à jour : relancer l'écriture",
                "{e:#}. The hub stays in update mode: start the write again"
            )
        )
    })
}

async fn run(
    s: &mut Session,
    data: &[u8],
    hub_type: u8,
    progress: &mut impl FnMut(FirmwareProgress) -> bool,
) -> Result<()> {
    let mut step = |step: &str, p: f32| {
        progress(FirmwareProgress {
            step: step.into(),
            progress: p,
        })
    };
    let info = s.info().await?;
    if info.hub_type != hub_type {
        bail!(
            "{}",
            trf!(
                "le hub est de type {:#04x}, l'image est prévue pour {:#04x} : écriture refusée",
                "the hub is of type {:#04x}, the image is meant for {:#04x}: write refused",
                info.hub_type,
                hub_type
            )
        );
    }
    let capacity = info.end.saturating_sub(info.start) as usize;
    if data.is_empty() || data.len() > capacity {
        bail!(
            "{}",
            trf!(
                "image de {} octets pour une mémoire de {capacity} octets",
                "image of {} bytes for a memory of {capacity} bytes",
                data.len()
            )
        );
    }

    step(tr!("préparation", "preparing"), 0.0);
    s.send(&boot::init_loader(data.len() as u32)).await?;
    let r = s.reply(boot::INIT_LOADER, Duration::from_secs(5)).await?;
    if r.get(1).copied().unwrap_or(1) != 0 {
        bail!(
            "{}",
            trf!(
                "le chargeur refuse l'initialisation (code {:?})",
                "the bootloader refuses initialisation (code {:?})",
                r.get(1)
            )
        );
    }

    step(tr!("effacement", "erasing"), 0.0);
    s.send(&[boot::ERASE_FLASH]).await?;
    let r = s.reply(boot::ERASE_FLASH, Duration::from_secs(30)).await?;
    if r.get(1).copied().unwrap_or(1) != 0 {
        bail!(
            "{}",
            trf!(
                "effacement refusé (code {:?})",
                "erase refused (code {:?})",
                r.get(1)
            )
        );
    }

    let total = data.len();
    let mut last = 0.0;
    for (i, chunk) in data.chunks(boot::CHUNK).enumerate() {
        let offset = i * boot::CHUNK;
        s.send(&boot::program(info.start + offset as u32, chunk)).await?;
        let p = (offset + chunk.len()) as f32 / total as f32;
        if p - last >= 0.01 {
            last = p;
            if !step(tr!("écriture", "writing"), p) {
                bail!("{}", tr!("interrompu", "interrupted"));
            }
        }
    }
    // Après le dernier bloc, le chargeur confirme : somme de contrôle + taille.
    let r = s.reply(boot::PROGRAM_FLASH, Duration::from_secs(10)).await?;
    if r.len() >= 6 {
        let sum = r[1];
        let count = u32::from_le_bytes([r[2], r[3], r[4], r[5]]) as usize;
        if count != total || sum != boot::checksum(data) {
            bail!(
                "{}",
                trf!(
                    "vérification échouée ({count} octets reçus sur {total}, somme {sum:#04x} au lieu de {:#04x})",
                    "verification failed ({count} bytes received out of {total}, checksum {sum:#04x} instead of {:#04x})",
                    boot::checksum(data)
                )
            );
        }
    }
    step(tr!("vérification", "verifying"), 1.0);
    step(tr!("redémarrage", "restarting"), 1.0);
    let _ = s.send(&[boot::START_APP]).await;
    Ok(())
}
