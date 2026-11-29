//! Translations and locale-aware formatting.
//!
//! The English text is the key: `tr("Connect")`. A missing translation shows the English
//! text, so a new string never blocks a build. Placeholders use `{name}`:
//! `trf("Connecting to {host} …", &[("host", host)])`.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod de;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use jiff::Timestamp;
use jiff::tz::TimeZone;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::De, Lang::En];

    /// Name of the language in that language.
    pub fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::De => "Deutsch",
        }
    }

    /// Pick from `LC_ALL`, `LC_MESSAGES` or `LANG`; English when nothing matches.
    pub fn from_env() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(v) = std::env::var(var)
                && !v.is_empty()
            {
                return if v.to_ascii_lowercase().starts_with("de") {
                    Self::De
                } else {
                    Self::En
                };
            }
        }
        Self::En
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::De,
        _ => Lang::En,
    }
}

fn german() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| de::TABLE.iter().copied().collect())
}

/// Translate a fixed string.
pub fn tr(key: &'static str) -> &'static str {
    match lang() {
        Lang::En => key,
        Lang::De => german().get(key).copied().unwrap_or(key),
    }
}

/// Translate and fill `{name}` placeholders.
pub fn trf(key: &'static str, args: &[(&str, &str)]) -> String {
    let mut s = tr(key).to_string();
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// Whether `key` has a German translation (for the i18n report and tests).
pub fn has_german(key: &str) -> bool {
    german().contains_key(key)
}

/// `1,5 MB` / `1.5 MB` (binary units, as file managers show them).
pub fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    let s = if v >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    };
    let s = if lang() == Lang::De { s.replace('.', ",") } else { s };
    format!("{s} {}", UNITS[i])
}

/// Local time, `28.11.2026 09:41` / `2026-11-28 09:41`.
pub fn fmt_datetime(t: &Timestamp) -> String {
    let local = TimeZone::system().to_datetime(*t);
    match lang() {
        Lang::De => local.strftime("%d.%m.%Y %H:%M").to_string(),
        Lang::En => local.strftime("%Y-%m-%d %H:%M").to_string(),
    }
}

/// Local time of day, `09:41:07` (log lines).
pub fn fmt_time(t: &Timestamp) -> String {
    TimeZone::system().to_datetime(*t).strftime("%H:%M:%S").to_string()
}

/// `12 s` / `3 min 4 s`.
pub fn fmt_duration(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 60 {
        format!("{} min {} s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_translation_falls_back_to_english() {
        set_lang(Lang::De);
        assert_eq!(tr("this key does not exist"), "this key does not exist");
        set_lang(Lang::En);
    }

    #[test]
    fn german_table_has_no_duplicate_keys() {
        let mut seen = std::collections::HashSet::new();
        for (k, _) in de::TABLE {
            assert!(seen.insert(*k), "duplicate key {k:?}");
        }
    }

    #[test]
    fn placeholders_survive_translation() {
        for (k, v) in de::TABLE {
            for part in k.split('{').skip(1) {
                if let Some((name, _)) = part.split_once('}') {
                    assert!(v.contains(&format!("{{{name}}}")), "{k:?} loses {{{name}}}");
                }
            }
        }
    }
}
