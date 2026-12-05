//! Affichage et questions interactives.

use anyhow::Result;
use inquire::validator::Validation;
use inquire::{Confirm, MultiSelect, Select, Text};
use std::fmt::Display;
use std::sync::atomic::{AtomicBool, Ordering};

static COLOR: AtomicBool = AtomicBool::new(true);

/// Désactive les couleurs (sortie redirigée, NO_COLOR).
pub fn set_color(on: bool) {
    COLOR.store(on, Ordering::Relaxed);
}

/// Mise en forme ANSI, ignorée quand les couleurs sont désactivées.
pub trait Paint: Display {
    fn paint(&self, code: &str) -> String {
        if COLOR.load(Ordering::Relaxed) {
            format!("\x1b[{code}m{self}\x1b[0m")
        } else {
            self.to_string()
        }
    }
    fn green(&self) -> String {
        self.paint("32")
    }
    fn yellow(&self) -> String {
        self.paint("33")
    }
    fn red(&self) -> String {
        self.paint("31")
    }
    fn cyan(&self) -> String {
        self.paint("36")
    }
    fn dark_grey(&self) -> String {
        self.paint("90")
    }
    fn bold(&self) -> String {
        self.paint("1")
    }
}

impl<T: Display + ?Sized> Paint for T {}

pub fn ok(msg: impl Display) {
    println!("{} {msg}", "✔".green());
}

pub fn warn(msg: impl Display) {
    println!("{} {msg}", "!".yellow());
}

pub fn fail(msg: impl Display) {
    println!("{} {msg}", "✘".red());
}

pub fn info(msg: impl Display) {
    println!("{} {msg}", "→".cyan());
}

pub fn title(msg: impl Display) {
    println!("\n{}", msg.to_string().bold());
}

pub fn dim(msg: impl Display) -> String {
    msg.to_string().dark_grey().to_string()
}

pub fn pick<T: Display>(msg: &str, options: Vec<T>) -> Result<T> {
    Ok(Select::new(msg, options).with_page_size(12).prompt()?)
}

pub fn pick_index<T: Display>(msg: &str, options: Vec<T>, start: usize) -> Result<usize> {
    let n = options.len();
    Ok(Select::new(msg, options)
        .with_page_size(12)
        .with_starting_cursor(start.min(n.saturating_sub(1)))
        .raw_prompt()?
        .index)
}

pub fn pick_many<T: Display>(msg: &str, options: Vec<T>, default: &[usize]) -> Result<Vec<usize>> {
    Ok(MultiSelect::new(msg, options)
        .with_default(default)
        .with_help_message(tr!(
            "espace : cocher/décocher, entrée : valider",
            "space: check/uncheck, enter: confirm"
        ))
        .raw_prompt()?
        .into_iter()
        .map(|o| o.index)
        .collect())
}

pub fn confirm(msg: &str, default: bool) -> Result<bool> {
    Ok(Confirm::new(msg).with_default(default).prompt()?)
}

pub fn text(msg: &str, default: &str) -> Result<String> {
    let mut t = Text::new(msg);
    if !default.is_empty() {
        t = t.with_default(default);
    }
    Ok(t.prompt()?.trim().to_string())
}

/// Nom d'élément (lettres, chiffres, - et _), différent de ceux existants.
pub fn name(msg: &str, default: &str, taken: &[String]) -> Result<String> {
    let taken: Vec<String> = taken.to_vec();
    let mut t = Text::new(msg).with_validator(move |s: &str| {
        let s = s.trim();
        if !brick_core::config::valid_name(s) {
            Ok(Validation::Invalid(
                tr!(
                    "lettres, chiffres, - et _ uniquement (40 au plus)",
                    "letters, digits, - and _ only (40 at most)"
                )
                .into(),
            ))
        } else if taken.iter().any(|t| t == s) {
            Ok(Validation::Invalid(
                tr!("ce nom est déjà utilisé", "this name is already in use").into(),
            ))
        } else {
            Ok(Validation::Valid)
        }
    });
    if !default.is_empty() {
        t = t.with_default(default);
    }
    Ok(t.prompt()?.trim().to_string())
}

/// Pourcentage 0..=100 (ou -100..=100 si `signed`).
pub fn percent(msg: &str, default: f32, signed: bool) -> Result<f32> {
    let lo = if signed { -100.0 } else { 0.0 };
    let v = inquire::CustomType::<f32>::new(msg)
        .with_default(default)
        .with_error_message(tr!("nombre attendu", "number expected"))
        .with_validator(move |v: &f32| {
            if (lo..=100.0).contains(v) {
                Ok(Validation::Valid)
            } else {
                Ok(Validation::Invalid(
                    trf!("entre {lo} et 100", "between {lo} and 100").into(),
                ))
            }
        })
        .prompt()?;
    Ok(v)
}

pub fn number<T>(msg: &str, default: T) -> Result<T>
where
    T: Clone + Display + std::str::FromStr + 'static,
{
    Ok(inquire::CustomType::<T>::new(msg)
        .with_default(default)
        .with_error_message(tr!("nombre attendu", "number expected"))
        .prompt()?)
}

/// Barre horizontale pour une valeur -1..1.
pub fn bar(v: f32, width: usize) -> String {
    let half = width / 2;
    let n = ((v.abs().min(1.0)) * half as f32).round() as usize;
    let mut s = String::with_capacity(width + 2);
    if v < 0.0 {
        s.push_str(&" ".repeat(half - n));
        s.push_str(&"█".repeat(n));
        s.push('│');
        s.push_str(&" ".repeat(half));
    } else {
        s.push_str(&" ".repeat(half));
        s.push('│');
        s.push_str(&"█".repeat(n));
        s.push_str(&" ".repeat(half - n));
    }
    s
}

/// Indicateur de signal pour un RSSI.
pub fn signal(rssi: Option<i16>) -> &'static str {
    match rssi {
        Some(r) if r >= -60 => "▂▄▆█",
        Some(r) if r >= -70 => "▂▄▆_",
        Some(r) if r >= -80 => "▂▄__",
        Some(_) => "▂___",
        None => "____",
    }
}

/// Erreur d'annulation (Échap / Ctrl-C) dans un assistant.
pub fn is_cancel(e: &anyhow::Error) -> bool {
    matches!(
        e.downcast_ref::<inquire::InquireError>(),
        Some(inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted)
    )
}

/// Attend la touche Entrée.
pub fn wait_enter(msg: &str) {
    println!("{}", dim(msg));
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
}
