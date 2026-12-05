//! Client du socket de contrôle de brickd.

use anyhow::{Context, Result, anyhow, bail};
use brick_core::config::paths;
use brick_core::ipc::{Reply, Request};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::thread;

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next: u64,
}

pub fn connect() -> Result<Client> {
    let path = paths::socket();
    let s = UnixStream::connect(&path).map_err(|e| {
        let hint = match e.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
                tr!("le démon brickd ne tourne pas. Le démarrer : `sudo systemctl start brickd` (ou `brickctl service install` s'il n'est pas installé)", "the brickd daemon is not running. Start it: `sudo systemctl start brickd` (or `brickctl service install` if it is not installed)")
            }
            std::io::ErrorKind::PermissionDenied => {
                tr!("accès refusé : ajouter votre utilisateur au groupe `brickd` (`sudo usermod -aG brickd $USER`, puis se reconnecter)", "access denied: add your user to the `brickd` group (`sudo usermod -aG brickd $USER`, then log in again)")
            }
            _ => "",
        };
        anyhow!("{}", trf!("connexion à {} impossible : {e}\n→ {hint}", "cannot connect to {}: {e}\n→ {hint}", path.display()))
    })?;
    Ok(Client {
        reader: BufReader::new(s.try_clone()?),
        writer: s,
        next: 1,
    })
}

impl Client {
    fn send(&mut self, method: &str, params: Value) -> Result<u64> {
        let id = self.next;
        self.next += 1;
        let mut line = serde_json::to_vec(&Request {
            id,
            method: method.into(),
            params,
        })?;
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .context(tr!("envoi au démon", "sending to the daemon"))?;
        Ok(id)
    }

    fn read(&mut self) -> Result<Reply> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            bail!(
                "{}",
                tr!(
                    "le démon a fermé la connexion",
                    "the daemon closed the connection"
                )
            );
        }
        Ok(serde_json::from_str(&line)?)
    }

    /// Appel simple.
    pub fn call<P: Serialize, R: DeserializeOwned>(&mut self, method: &str, params: P) -> Result<R> {
        self.stream(method, params, |_: Value| true)
    }

    /// Appel à flux : `on_event` reçoit chaque événement ; renvoyer `false`
    /// pour arrêter (la connexion est alors inutilisable).
    pub fn stream<P: Serialize, E: DeserializeOwned, R: DeserializeOwned>(
        &mut self,
        method: &str,
        params: P,
        mut on_event: impl FnMut(E) -> bool,
    ) -> Result<R> {
        let id = self.send(method, serde_json::to_value(params)?)?;
        loop {
            let r = self.read()?;
            if r.id != id {
                continue;
            }
            if let Some(e) = r.error {
                bail!("{e}");
            }
            if let Some(ev) = r.event {
                if !on_event(serde_json::from_value(ev)?) {
                    let _ = self.writer.shutdown(std::net::Shutdown::Both);
                    bail!("interrompu");
                }
                continue;
            }
            return Ok(serde_json::from_value(r.result.unwrap_or(Value::Null))?);
        }
    }
}

/// Raccourci : nouvelle connexion + appel.
pub fn call<P: Serialize, R: DeserializeOwned>(method: &str, params: P) -> Result<R> {
    connect()?.call(method, params)
}

/// Flux lu dans un fil séparé : les événements arrivent dans un canal.
/// Le flux s'arrête quand l'objet est détruit.
pub struct Background<E> {
    pub rx: mpsc::Receiver<E>,
    stop: UnixStream,
}

impl<E> Drop for Background<E> {
    fn drop(&mut self) {
        let _ = self.stop.shutdown(std::net::Shutdown::Both);
    }
}

pub fn background<P: Serialize, E: DeserializeOwned + Send + 'static>(
    method: &str,
    params: P,
) -> Result<Background<E>> {
    let mut c = connect()?;
    let stop = c.writer.try_clone()?;
    let (tx, rx) = mpsc::channel();
    let method = method.to_string();
    let params = serde_json::to_value(params)?;
    thread::spawn(move || {
        let _: Result<Value> = c.stream(&method, params, |e: E| tx.send(e).is_ok());
    });
    Ok(Background { rx, stop })
}
