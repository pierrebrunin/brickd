//! Modification des fichiers de création en préservant commentaires et ordre.
//!
//! Les fichiers sont lus directement, mais toujours enregistrés par le démon
//! (`creation.save`) qui valide le contenu et possède les droits d'écriture.

use crate::client;
use anyhow::{Context, Result, anyhow, bail};
use brick_core::config::{self, Binding, ControllerConfig, Creation, HubConfig, Issue, paths};
use brick_core::ipc::{SaveCreation, method};
use serde::Serialize;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

pub struct Doc {
    pub name: String,
    pub doc: DocumentMut,
}

fn to_table<T: Serialize>(v: &T) -> Result<Table> {
    let d = toml_edit::ser::to_document(v).context(tr!("conversion TOML", "TOML conversion"))?;
    Ok(d.as_table().clone())
}

impl Doc {
    pub fn load(name: &str) -> Result<Doc> {
        let path = paths::creation_file(name);
        let text = std::fs::read_to_string(&path)
            .with_context(|| trf!("lecture de {}", "reading {}", path.display()))?;
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|e| anyhow!("{} : {e}", path.display()))?;
        Ok(Doc {
            name: name.to_string(),
            doc,
        })
    }

    pub fn new(name: &str, description: &str) -> Doc {
        let mut doc = DocumentMut::new();
        doc["name"] = value(name);
        if !description.is_empty() {
            doc["description"] = value(description);
        }
        Doc {
            name: name.to_string(),
            doc,
        }
    }

    pub fn exists(name: &str) -> bool {
        paths::creation_file(name).exists()
    }

    pub fn creation(&self) -> Result<Creation> {
        config::parse_creation(&self.doc.to_string()).map_err(|e| anyhow!("{e}"))
    }

    /// Enregistre via le démon (validation comprise). Renvoie les avertissements.
    pub fn save(&self) -> Result<Vec<Issue>> {
        client::call(
            method::CREATION_SAVE,
            SaveCreation {
                name: self.name.clone(),
                toml: self.doc.to_string(),
                reload: true,
            },
        )
    }

    fn section(&mut self, key: &str) -> &mut Table {
        let item = self.doc.entry(key).or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        });
        if !item.is_table() {
            *item = Item::Table(Table::new());
        }
        item.as_table_mut().unwrap()
    }

    pub fn set_hub(&mut self, name: &str, hub: &HubConfig) -> Result<()> {
        let mut t = to_table(hub)?;
        // Canaux en tables en ligne : `A = { kind = "motor" }`.
        let mut ch = Table::new();
        for (port, c) in &hub.channels {
            let inline = to_table(c)?.into_inline_table();
            ch.insert(port, value(inline));
        }
        t.remove("channels");
        t.insert("channels", Item::Table(ch));
        self.section("hubs").insert(name, Item::Table(t));
        Ok(())
    }

    pub fn remove_hub(&mut self, name: &str) -> bool {
        self.section("hubs").remove(name).is_some()
    }

    pub fn set_controller(&mut self, alias: &str, c: &ControllerConfig) -> Result<()> {
        let t = to_table(c)?;
        self.section("controllers").insert(alias, Item::Table(t));
        Ok(())
    }

    pub fn remove_controller(&mut self, alias: &str) -> bool {
        self.section("controllers").remove(alias).is_some()
    }

    /// Crée le profil s'il n'existe pas.
    pub fn ensure_profile(&mut self, name: &str, default: bool) {
        let profiles = self.section("profiles");
        if !profiles.contains_key(name) {
            let mut t = Table::new();
            if default {
                t.insert("default", value(true));
            }
            profiles.insert(name, Item::Table(t));
        }
    }

    pub fn set_profile_field(&mut self, profile: &str, key: &str, v: Option<Item>) -> Result<()> {
        let p = self
            .section("profiles")
            .get_mut(profile)
            .and_then(Item::as_table_mut)
            .ok_or_else(|| {
                anyhow!(
                    "{}",
                    trf!(
                        "profil « {profile} » introuvable",
                        "profile “{profile}” not found"
                    )
                )
            })?;
        match v {
            Some(v) => {
                p.insert(key, v);
            }
            None => {
                p.remove(key);
            }
        }
        Ok(())
    }

    pub fn remove_profile(&mut self, name: &str) -> bool {
        self.section("profiles").remove(name).is_some()
    }

    fn bindings(&mut self, profile: &str) -> Result<&mut ArrayOfTables> {
        self.ensure_profile(profile, false);
        let p = self.section("profiles")[profile].as_table_mut().ok_or_else(|| {
            anyhow!(
                "{}",
                trf!(
                    "profil « {profile} » illisible",
                    "profile “{profile}” is unreadable"
                )
            )
        })?;
        let item = p
            .entry("bindings")
            .or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
        item.as_array_of_tables_mut().ok_or_else(|| {
            anyhow!(
                "{}",
                trf!(
                    "`bindings` du profil « {profile} » doit être une liste [[…]]",
                    "`bindings` of profile “{profile}” must be a list [[…]]"
                )
            )
        })
    }

    pub fn add_binding(&mut self, profile: &str, b: &Binding) -> Result<()> {
        let t = to_table(b)?;
        self.bindings(profile)?.push(t);
        Ok(())
    }

    /// Supprime l'association n° `idx` (à partir de 0) du profil.
    pub fn remove_binding(&mut self, profile: &str, idx: usize) -> Result<()> {
        let arr = self.bindings(profile)?;
        if idx >= arr.len() {
            bail!(
                "{}",
                trf!(
                    "le profil « {profile} » n'a pas d'association n° {}",
                    "profile “{profile}” has no binding #{}",
                    idx + 1
                )
            );
        }
        arr.remove(idx);
        Ok(())
    }

    /// Supprime toutes les associations propres au profil.
    pub fn clear_bindings(&mut self, profile: &str) -> Result<()> {
        self.bindings(profile)?.clear();
        Ok(())
    }

    /// Échange deux commandes dans les associations du profil.
    pub fn swap_inputs(&mut self, profile: &str, a: &str, b: &str) -> Result<()> {
        for t in self.bindings(profile)?.iter_mut() {
            let cur = t.get("input").and_then(Item::as_str).map(str::to_owned);
            if cur.as_deref() == Some(a) {
                t["input"] = value(b);
            } else if cur.as_deref() == Some(b) {
                t["input"] = value(a);
            }
        }
        Ok(())
    }

    /// Texte complet, pour annuler une modification.
    pub fn snapshot(&self) -> String {
        self.doc.to_string()
    }

    pub fn restore(&mut self, text: &str) -> Result<()> {
        self.doc = text.parse().map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    /// Supprime les associations du profil qui utilisent exactement cette entrée.
    pub fn remove_bindings_with_input(&mut self, profile: &str, input: &str) -> Result<usize> {
        let arr = self.bindings(profile)?;
        let before = arr.len();
        arr.retain(|t| t.get("input").and_then(Item::as_str) != Some(input));
        Ok(before - arr.len())
    }

    pub fn set_channel_field(
        &mut self,
        hub: &str,
        port: &str,
        key: &str,
        v: Option<toml_edit::Value>,
    ) -> Result<()> {
        let h = self
            .section("hubs")
            .get_mut(hub)
            .and_then(Item::as_table_mut)
            .ok_or_else(|| anyhow!("{}", trf!("hub « {hub} » introuvable", "hub “{hub}” not found")))?;
        let ch = h.entry("channels").or_insert(Item::Table(Table::new()));
        let ch = ch
            .as_table_like_mut()
            .ok_or_else(|| anyhow!("{}", tr!("`channels` illisible", "`channels` is unreadable")))?;
        let entry = ch.entry(port).or_insert(value(toml_edit::InlineTable::new()));
        let t = entry.as_table_like_mut().ok_or_else(|| {
            anyhow!(
                "{}",
                trf!("canal {port} illisible", "channel {port} is unreadable")
            )
        })?;
        match v {
            Some(v) => {
                t.insert(key, Item::Value(v));
            }
            None => {
                t.remove(key);
            }
        }
        Ok(())
    }

    pub fn set_profile_switch(&mut self, next: &str, prev: &str) {
        let t = self.section("profile_switch");
        t.set_implicit(false);
        t.insert("next", value(next));
        t.insert("prev", value(prev));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brick_core::catalog::{ChannelKind, HubKind};
    use brick_core::config::{ChannelConfig, Mode, Targets};

    #[test]
    fn construction_complete() {
        let mut d = Doc::new("train", "Train City");
        let mut hub = HubConfig {
            kind: HubKind::LegoCity,
            address: Some("90:84:2B:12:34:56".into()),
            channel: None,
            led: Some("blue".into()),
            channels: Default::default(),
        };
        hub.channels.insert(
            "A".into(),
            ChannelConfig {
                kind: ChannelKind::Motor,
                ..Default::default()
            },
        );
        hub.channels.insert(
            "B".into(),
            ChannelConfig {
                kind: ChannelKind::Light,
                ..Default::default()
            },
        );
        d.set_hub("loco", &hub).unwrap();
        d.set_controller(
            "pad1",
            &ControllerConfig {
                mac: Some("44:16:22:FE:D8:D4".into()),
                name: Some("Xbox".into()),
                ..Default::default()
            },
        )
        .unwrap();
        d.ensure_profile("conduite", true);
        d.add_binding(
            "conduite",
            &Binding {
                input: "pad1:RB".into(),
                target: Targets::One("loco:A".into()),
                mode: Some(Mode::TrainStep),
                step: Some(1.0),
                steps: Some(5),
                ..Default::default()
            },
        )
        .unwrap();
        d.set_profile_switch("pad1:Guide+DPad_Right", "pad1:Guide+DPad_Left");
        let text = d.doc.to_string();
        assert!(text.contains("A = { kind = \"motor\" }"), "{text}");
        assert!(text.contains("[[profiles.conduite.bindings]]"), "{text}");
        let c = d.creation().unwrap();
        assert!(
            c.validate().iter().all(|i| !i.error),
            "{:?}\n{text}",
            c.validate()
        );
        assert_eq!(c.resolved_bindings("conduite").unwrap().len(), 1);

        d.set_channel_field("loco", "A", "invert", Some(true.into()))
            .unwrap();
        assert!(d.creation().unwrap().hubs["loco"].channels["A"].invert);
        assert_eq!(d.remove_bindings_with_input("conduite", "pad1:RB").unwrap(), 1);
        assert!(d.creation().unwrap().profiles.contains_key("conduite"));
    }

    #[test]
    fn commentaires_preserves() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/train.toml"))
            .unwrap();
        let mut d = Doc {
            name: "train".into(),
            doc: text.parse().unwrap(),
        };
        d.remove_binding("conduite", 0).unwrap();
        let out = d.doc.to_string();
        assert!(out.contains("# Lumières : A allume ou éteint"));
        assert_eq!(d.creation().unwrap().profiles["conduite"].bindings.len(), 8);
    }
}
