//! Requêtes sur les créations, profils et séquences.

use super::{json, ok, params};
use crate::daemon::Daemon;
use crate::sync::LockExt;
use anyhow::{Context, Result, anyhow, bail};
use brick_core::config;
use brick_core::ipc::{self};
use serde_json::Value;
use std::sync::Arc;

pub(super) fn creation_save(d: &Arc<Daemon>, s: ipc::SaveCreation) -> Result<Value> {
    if !config::valid_name(&s.name) {
        bail!(
            "{}",
            trf!(
                "nom de création invalide : « {} » (lettres, chiffres, - et _)",
                "invalid creation name: “{}” (letters, digits, - and _)",
                s.name
            )
        );
    }
    let c = config::parse_creation(&s.toml)
        .map_err(|e| anyhow!("{}", trf!("TOML invalide : {e}", "invalid TOML: {e}")))?;
    if c.name != s.name {
        bail!(
            "{}",
            trf!(
                "le champ `name` ({}) ne correspond pas au fichier ({})",
                "the `name` field ({}) does not match the file ({})",
                c.name,
                s.name
            )
        );
    }
    let issues = c.validate();
    if let Some(e) = issues.iter().find(|i| i.error) {
        bail!("{}", e.message);
    }
    config::write_atomic(&config::paths::creation_file(&s.name), &s.toml)
        .context(tr!("écriture de la création", "writing the creation"))?;
    let active = d.core.locked().creation.clone();
    if s.reload && active.as_deref() == Some(s.name.as_str()) {
        d.reload();
    }
    json(issues)
}

pub(super) fn reload(d: &Arc<Daemon>) -> Result<Value> {
    d.reload();
    json(d.status())
}

pub(super) fn use_creation(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let u: ipc::UseCreation = params(p)?;
    d.use_creation(u.name)?;
    json(d.status())
}

pub(super) fn delete(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let n: ipc::Named = params(p)?;
    if !config::valid_name(&n.name) {
        bail!("{}", tr!("nom invalide", "invalid name"));
    }
    let active = d.core.locked().creation.clone();
    if active.as_deref() == Some(n.name.as_str()) {
        d.use_creation(None)?;
    }
    std::fs::remove_file(config::paths::creation_file(&n.name)).with_context(|| {
        trf!(
            "suppression de la création « {} »",
            "deleting creation “{}”",
            n.name
        )
    })?;
    ok()
}

pub(super) fn use_profile(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let n: ipc::Named = params(p)?;
    d.set_profile(&n.name)?;
    ok()
}

pub(super) fn run_sequence(d: &Arc<Daemon>, p: Value) -> Result<Value> {
    let n: ipc::Named = params(p)?;
    d.run_sequence(&n.name)?;
    ok()
}

pub(super) fn stop_sequences(d: &Arc<Daemon>) -> Result<Value> {
    if let Some(e) = d.core.locked().ctl.engine.as_mut() {
        e.stop_sequences(None);
    }
    ok()
}

pub(super) fn stop_all(d: &Arc<Daemon>) -> Result<Value> {
    d.stop_all();
    ok()
}
