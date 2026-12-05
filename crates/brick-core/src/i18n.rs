//! Langue des messages : français ou anglais.
//!
//! Les textes sont écrits côte à côte dans le code :
//! `tr!("français", "english")` donne un `&'static str`,
//! `tr!("connecté à {hub}", "connected to {hub}", …)` une `String` (mêmes
//! règles que `format!`, y compris la capture des variables).
//!
//! Langue choisie au premier usage : `BRICKD_LANG` (`fr` / `en`), puis
//! `LC_ALL`, `LC_MESSAGES`, `LANG`, puis la locale du système
//! (`/etc/locale.conf`, `/etc/default/locale`, utile pour le service qui
//! démarre sans variables de langue). Anglais par défaut.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

impl Lang {
    /// Langue d'après un nom de locale (`fr_FR.UTF-8`, `fr`, `en_US`…).
    pub fn from_locale(s: &str) -> Option<Lang> {
        let s = s.trim().trim_matches('"');
        if s.is_empty() {
            return None;
        }
        if s.starts_with("fr") {
            Some(Lang::Fr)
        } else {
            Some(Lang::En)
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Fr => "fr",
            Lang::En => "en",
        }
    }
}

const UNSET: u8 = 0;
const FR: u8 = 1;
const EN: u8 = 2;
static LANG: AtomicU8 = AtomicU8::new(UNSET);

thread_local! {
    static THREAD: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// Langue imposée au seul thread courant (tests).
pub fn set_thread(l: Option<Lang>) {
    THREAD.with(|t| t.set(l));
}

/// Langue courante (détectée au premier appel).
pub fn lang() -> Lang {
    if let Some(l) = THREAD.with(|t| t.get()) {
        return l;
    }
    match LANG.load(Ordering::Relaxed) {
        FR => Lang::Fr,
        EN => Lang::En,
        _ => {
            let l = detect();
            set(l);
            l
        }
    }
}

/// Impose la langue (option `language` de brickd.toml, tests).
pub fn set(l: Lang) {
    LANG.store(if l == Lang::Fr { FR } else { EN }, Ordering::Relaxed);
}

pub fn is_fr() -> bool {
    lang() == Lang::Fr
}

/// Choix d'un texte fixe.
pub fn pick(fr: &'static str, en: &'static str) -> &'static str {
    if is_fr() { fr } else { en }
}

pub fn detect() -> Lang {
    if let Some(l) = std::env::var("BRICKD_LANG")
        .ok()
        .and_then(|v| Lang::from_locale(&v))
    {
        return l;
    }
    for v in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(l) = std::env::var(v).ok().and_then(|v| Lang::from_locale(&v)) {
            // « C » / « POSIX » : pas de préférence exprimée, on continue.
            if !matches!(
                std::env::var(v).as_deref(),
                Ok("C" | "POSIX" | "C.UTF-8" | "C.utf8")
            ) {
                return l;
            }
        }
    }
    for f in ["/etc/locale.conf", "/etc/default/locale"] {
        if let Ok(text) = std::fs::read_to_string(f)
            && let Some(l) = from_locale_file(&text)
        {
            return l;
        }
    }
    Lang::En
}

fn from_locale_file(text: &str) -> Option<Lang> {
    let mut found = None;
    for line in text.lines() {
        let Some((k, v)) = line.trim().split_once('=') else {
            continue;
        };
        match k.trim() {
            "LC_ALL" | "LC_MESSAGES" => return Lang::from_locale(v),
            "LANG" => found = Lang::from_locale(v),
            _ => {}
        }
    }
    found
}

/// Texte selon la langue : `tr!("fr", "en")` → `&'static str` ;
/// avec des arguments ou des variables capturées, `tr!(…, …, args)` →
/// `String`.
#[macro_export]
macro_rules! tr {
    ($fr:literal, $en:literal $(,)?) => {
        $crate::i18n::pick($fr, $en)
    };
    ($fr:literal, $en:literal, $($args:tt)+) => {
        if $crate::i18n::is_fr() { format!($fr, $($args)+) } else { format!($en, $($args)+) }
    };
}

/// Comme `tr!` mais toujours une `String`, avec capture des variables
/// (`trf!("hub {name}", "hub {name}")`).
#[macro_export]
macro_rules! trf {
    ($fr:literal, $en:literal $(, $($args:tt)+)?) => {
        if $crate::i18n::is_fr() { format!($fr $(, $($args)+)?) } else { format!($en $(, $($args)+)?) }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales() {
        assert_eq!(Lang::from_locale("fr_FR.UTF-8"), Some(Lang::Fr));
        assert_eq!(Lang::from_locale("en_GB.UTF-8"), Some(Lang::En));
        assert_eq!(Lang::from_locale(""), None);
        assert_eq!(from_locale_file("LANG=\"fr_FR.UTF-8\"\n"), Some(Lang::Fr));
        assert_eq!(from_locale_file("# x\nLANG=de_DE.UTF-8\n"), Some(Lang::En));
        assert_eq!(
            from_locale_file("LANG=en_US.UTF-8\nLC_MESSAGES=fr_FR.UTF-8\n"),
            Some(Lang::Fr)
        );
    }

    #[test]
    fn macros() {
        let hub = "loco";
        set_thread(Some(Lang::Fr));
        assert_eq!(tr!("bonjour", "hello"), "bonjour");
        assert_eq!(trf!("hub {hub}", "the {hub} hub"), "hub loco");
        assert_eq!(tr!("{} %", "{}%", 5), "5 %");
        set_thread(Some(Lang::En));
        assert_eq!(trf!("hub {hub}", "the {hub} hub"), "the loco hub");
        assert_eq!(tr!("{} %", "{}%", 5), "5%");
    }
}
