//! Liaison avec un hub : attendre qu'il soit visible, s'y connecter,
//! envoyer des trames, recevoir notifications et déconnexion.
//!
//! [`Bluez`] est la liaison réelle (GATT via BlueZ) ; [`sim::Sim`] un hub
//! simulé pour les tests de la boucle de connexion.

use crate::bt::Bt;
use anyhow::{Context, Result, bail};
use bluer::gatt::WriteOp;
use bluer::gatt::remote::{Characteristic, CharacteristicWriteRequest};
use bluer::{Address, DeviceEvent, DeviceProperty};
use futures::future::BoxFuture;
use futures::{Stream, StreamExt};
use std::pin::Pin;
use std::time::Duration;
use uuid::Uuid;

/// Où écrire et lire sur le hub.
#[derive(Debug, Clone, Copy)]
pub struct Endpoint {
    pub service: Uuid,
    pub write: Uuid,
    pub notify: Option<Uuid>,
    pub op: WriteOp,
}

pub enum ConnEvent {
    Notification(Vec<u8>),
    Rssi(i16),
    /// Liaison perdue.
    Closed,
}

/// Côté envoi d'une connexion.
pub trait ConnTx: Send + Sync {
    fn send<'a>(&'a self, frame: &'a [u8]) -> BoxFuture<'a, Result<()>>;
    fn disconnect(&self) -> BoxFuture<'_, ()>;
}

/// Côté réception d'une connexion.
pub trait ConnRx: Send {
    fn next_event(&mut self) -> BoxFuture<'_, ConnEvent>;
}

pub struct Connection {
    pub tx: Box<dyn ConnTx>,
    pub rx: Box<dyn ConnRx>,
}

pub trait Transport: Send {
    /// Attend que le hub soit visible (allumé, à portée) ; renvoie son RSSI.
    fn wait_present(&mut self) -> BoxFuture<'_, Result<Option<i16>>>;
    fn connect(&mut self, ep: Endpoint) -> BoxFuture<'_, Result<Connection>>;
}

// ---------------------------------------------------------------- BlueZ

pub struct Bluez {
    bt: Bt,
    address: Address,
}

impl Bluez {
    pub fn new(bt: Bt, address: Address) -> Bluez {
        Bluez { bt, address }
    }

    async fn present(&mut self) -> Result<Option<i16>> {
        let dev = self.bt.device(self.address)?;
        if dev.is_connected().await.unwrap_or(false) {
            return Ok(None);
        }
        let _guard = self.bt.discover();
        let mut seen = self.bt.seen();
        loop {
            if let Ok(a) = seen.recv().await
                && a == self.address
            {
                let d = self.bt.device(a)?;
                if let Ok(Some(rssi)) = d.rssi().await {
                    return Ok(Some(rssi));
                }
            }
        }
    }

    async fn open(&mut self, ep: Endpoint) -> Result<Connection> {
        let dev = self.bt.device(self.address)?;
        if !dev.is_connected().await.unwrap_or(false) {
            tokio::time::timeout(Duration::from_secs(15), dev.connect())
                .await
                .context(tr!("délai de connexion dépassé", "connection timed out"))?
                .context(tr!("connexion refusée", "connection refused"))?;
        }
        let events = Box::pin(dev.events().await?);

        // Attente de la découverte des services GATT.
        let mut tries = 0;
        let (write, notify) = loop {
            if dev.is_services_resolved().await.unwrap_or(false)
                && let Some(found) = find_chars(&dev, &ep).await?
            {
                break found;
            }
            tries += 1;
            if tries > 50 {
                let _ = dev.disconnect().await;
                bail!(
                    "{}",
                    trf!("service {} introuvable", "service {} not found", ep.service)
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let notifications: Option<Pin<Box<dyn Stream<Item = Vec<u8>> + Send>>> = match &notify {
            Some(c) => Some(Box::pin(c.notify().await.context(tr!(
                "abonnement aux notifications",
                "subscribing to notifications"
            ))?)),
            None => None,
        };
        Ok(Connection {
            tx: Box::new(BluezTx {
                dev: dev.clone(),
                write,
                op: ep.op,
            }),
            rx: Box::new(BluezRx {
                notifications,
                events,
            }),
        })
    }
}

impl Transport for Bluez {
    fn wait_present(&mut self) -> BoxFuture<'_, Result<Option<i16>>> {
        Box::pin(self.present())
    }

    fn connect(&mut self, ep: Endpoint) -> BoxFuture<'_, Result<Connection>> {
        Box::pin(self.open(ep))
    }
}

async fn find_chars(
    dev: &bluer::Device,
    ep: &Endpoint,
) -> Result<Option<(Characteristic, Option<Characteristic>)>> {
    for s in dev.services().await? {
        if s.uuid().await? != ep.service {
            continue;
        }
        let mut w = None;
        let mut n = None;
        for c in s.characteristics().await? {
            let u = c.uuid().await?;
            if u == ep.write {
                w = Some(c.clone());
            }
            if Some(u) == ep.notify {
                n = Some(c);
            }
        }
        if let Some(w) = w {
            return Ok(Some((w, n)));
        }
    }
    Ok(None)
}

struct BluezTx {
    dev: bluer::Device,
    write: Characteristic,
    op: WriteOp,
}

impl ConnTx for BluezTx {
    fn send<'a>(&'a self, frame: &'a [u8]) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let req = CharacteristicWriteRequest {
                op_type: self.op,
                ..Default::default()
            };
            self.write.write_ext(frame, &req).await?;
            Ok(())
        })
    }

    fn disconnect(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.dev.disconnect().await;
        })
    }
}

struct BluezRx {
    notifications: Option<Pin<Box<dyn Stream<Item = Vec<u8>> + Send>>>,
    events: Pin<Box<dyn Stream<Item = DeviceEvent> + Send>>,
}

impl ConnRx for BluezRx {
    fn next_event(&mut self) -> BoxFuture<'_, ConnEvent> {
        Box::pin(async move {
            loop {
                tokio::select! {
                    n = async {
                        match self.notifications.as_mut() {
                            Some(s) => s.next().await,
                            None => futures::future::pending().await,
                        }
                    } => {
                        return match n {
                            Some(d) => ConnEvent::Notification(d),
                            None => {
                                tracing::debug!("{}", tr!("fin du flux de notifications", "end of the notification stream"));
                                ConnEvent::Closed
                            }
                        };
                    }
                    ev = self.events.next() => match ev {
                        Some(DeviceEvent::PropertyChanged(DeviceProperty::Connected(false))) => {
                            tracing::debug!("{}", tr!("BlueZ signale la déconnexion", "BlueZ reports the disconnection"));
                            return ConnEvent::Closed;
                        }
                        Some(DeviceEvent::PropertyChanged(DeviceProperty::Rssi(r))) => return ConnEvent::Rssi(r),
                        Some(_) => {}
                        None => {
                            tracing::debug!("{}", tr!("fin du flux d'événements BlueZ", "end of the BlueZ event stream"));
                            return ConnEvent::Closed;
                        }
                    }
                }
            }
        })
    }
}

// ---------------------------------------------------------------- simulé

#[cfg(test)]
pub mod sim {
    //! Hub simulé : on choisit quand il est visible, on coupe la liaison à
    //! volonté et on relit les trames reçues.

    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::sync::{mpsc, watch};

    #[derive(Default)]
    struct State {
        frames: Vec<Vec<u8>>,
        link: Option<mpsc::UnboundedSender<ConnEvent>>,
        connects: usize,
        disconnects: usize,
    }

    #[derive(Clone)]
    pub struct Sim {
        state: Arc<Mutex<State>>,
        present: watch::Sender<bool>,
    }

    impl Default for Sim {
        fn default() -> Self {
            Sim {
                state: Default::default(),
                present: watch::channel(true).0,
            }
        }
    }

    impl Sim {
        /// Trames reçues par le hub depuis le début.
        pub fn frames(&self) -> Vec<Vec<u8>> {
            self.state.lock().unwrap().frames.clone()
        }
        pub fn clear(&self) {
            self.state.lock().unwrap().frames.clear();
        }
        pub fn connects(&self) -> usize {
            self.state.lock().unwrap().connects
        }
        pub fn disconnects(&self) -> usize {
            self.state.lock().unwrap().disconnects
        }
        /// Le hub s'éteint ou sort de portée (`false`), ou revient.
        pub fn set_present(&self, p: bool) {
            self.present.send_replace(p);
            if !p {
                self.drop_link();
            }
        }
        /// La liaison tombe.
        pub fn drop_link(&self) {
            if let Some(l) = self.state.lock().unwrap().link.take() {
                let _ = l.send(ConnEvent::Closed);
            }
        }
        /// Le hub envoie une notification.
        #[allow(dead_code)]
        pub fn notify(&self, data: &[u8]) {
            if let Some(l) = &self.state.lock().unwrap().link {
                let _ = l.send(ConnEvent::Notification(data.to_vec()));
            }
        }
    }

    impl Transport for Sim {
        fn wait_present(&mut self) -> BoxFuture<'_, Result<Option<i16>>> {
            Box::pin(async move {
                let mut rx = self.present.subscribe();
                let _ = rx.wait_for(|p| *p).await;
                Ok(Some(-60))
            })
        }

        fn connect(&mut self, _ep: Endpoint) -> BoxFuture<'_, Result<Connection>> {
            Box::pin(async move {
                if !*self.present.borrow() {
                    bail!("hub absent");
                }
                let (tx, rx) = mpsc::unbounded_channel();
                let mut st = self.state.lock().unwrap();
                st.link = Some(tx);
                st.connects += 1;
                Ok(Connection {
                    tx: Box::new(SimTx {
                        state: self.state.clone(),
                    }),
                    rx: Box::new(SimRx { rx }),
                })
            })
        }
    }

    struct SimTx {
        state: Arc<Mutex<State>>,
    }

    impl ConnTx for SimTx {
        fn send<'a>(&'a self, frame: &'a [u8]) -> BoxFuture<'a, Result<()>> {
            Box::pin(async move {
                let mut st = self.state.lock().unwrap();
                if st.link.is_none() {
                    bail!("Not connected");
                }
                st.frames.push(frame.to_vec());
                Ok(())
            })
        }

        fn disconnect(&self) -> BoxFuture<'_, ()> {
            Box::pin(async move {
                let mut st = self.state.lock().unwrap();
                st.disconnects += 1;
                st.link = None;
            })
        }
    }

    struct SimRx {
        rx: mpsc::UnboundedReceiver<ConnEvent>,
    }

    impl ConnRx for SimRx {
        fn next_event(&mut self) -> BoxFuture<'_, ConnEvent> {
            Box::pin(async move { self.rx.recv().await.unwrap_or(ConnEvent::Closed) })
        }
    }
}
