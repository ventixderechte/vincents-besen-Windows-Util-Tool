//! German and English texts. Both stand side by side in the code, so none can be forgotten.

use crate::win::sysinfo;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// What the user chose in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Like Windows: German if Windows is German, otherwise English.
    #[default]
    System,
    German,
    English,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    German,
    English,
}

/// Set once at the start and never changed afterwards, so all texts on screen match.
static LANGUAGE: OnceLock<Language> = OnceLock::new();

/// Decides the language of this process. Later calls change nothing.
pub fn init(choice: Choice) {
    LANGUAGE.get_or_init(|| resolve(choice, sysinfo::ui_language().as_deref()));
}

/// German unless [`init`] decided otherwise, so tests do not depend on the computer.
pub fn current() -> Language {
    LANGUAGE.get().copied().unwrap_or(Language::German)
}

fn resolve(choice: Choice, windows: Option<&str>) -> Language {
    match choice {
        Choice::German => Language::German,
        Choice::English => Language::English,
        Choice::System => match windows.and_then(|name| name.split('-').next()) {
            Some(name) if name.eq_ignore_ascii_case("de") => Language::German,
            _ => Language::English,
        },
    }
}

/// The text in the current language.
pub fn t<'a>(german: &'a str, english: &'a str) -> &'a str {
    match current() {
        Language::German => german,
        Language::English => english,
    }
}

/// Like `format!`, but with a German and an English pattern for the same arguments.
#[macro_export]
macro_rules! tr {
    ($german:literal, $english:literal $(, $argument:expr)* $(,)?) => {
        match $crate::lang::current() {
            $crate::lang::Language::German => format!($german $(, $argument)*),
            $crate::lang::Language::English => format!($english $(, $argument)*),
        }
    };
}

/// A text of a rule file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub de: String,
    pub en: String,
}

impl Text {
    pub fn get(&self) -> &str {
        t(&self.de, &self.en)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_windows_unless_the_user_decides() {
        use {Choice::*, Language as L};
        assert_eq!(resolve(System, Some("de-AT")), L::German);
        assert_eq!(resolve(System, Some("en-US")), L::English);
        assert_eq!(resolve(System, Some("den-CA")), L::English);
        assert_eq!(resolve(System, None), L::English);
        assert_eq!(resolve(German, Some("en-US")), L::German);
        assert_eq!(resolve(English, Some("de-DE")), L::English);
    }
}
