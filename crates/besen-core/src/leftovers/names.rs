//! Decides whether a folder may belong to an installed program. When in doubt, it does.

use std::collections::BTreeSet;

/// Appear in the names of many programs and say nothing about a single one.
const GENERIC: [&str; 26] = [
    "application",
    "client",
    "common",
    "company",
    "corporation",
    "data",
    "desktop",
    "files",
    "game",
    "games",
    "gmbh",
    "limited",
    "local",
    "microsoft",
    "program",
    "programs",
    "roaming",
    "setup",
    "software",
    "studio",
    "studios",
    "system",
    "tools",
    "update",
    "users",
    "windows",
];
/// Shorter names match by accident.
const MIN_WORD: usize = 4;
const MIN_NAME: usize = 3;

#[derive(Debug, Default)]
pub(super) struct Names {
    whole: BTreeSet<String>,
    words: BTreeSet<String>,
}

impl Names {
    pub fn add(&mut self, name: &str) {
        // Folders are given as paths, and each part may be the name in question.
        for part in name.split(['\\', '/']) {
            let whole = compact(part);
            if whole.chars().count() >= MIN_NAME && !GENERIC.contains(&whole.as_str()) {
                self.whole.insert(whole);
            }
            self.words.extend(words(part));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.whole.is_empty()
    }

    pub fn may_include(&self, folder: &str) -> bool {
        let name = compact(folder);
        if name.chars().count() < MIN_NAME {
            return true;
        }
        let parts = words(folder);
        self.whole.iter().any(|known| {
            known.contains(&name) || name.contains(known) || parts.iter().any(|p| known.contains(p))
        }) || self.words.iter().any(|word| name.contains(word))
    }
}

fn compact(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric())
        .map(compact)
        .filter(|word| word.chars().count() >= MIN_WORD && !GENERIC.contains(&word.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_names_belong_together() {
        let mut names = Names::default();
        for name in [
            "Visual Studio Code",
            "JetBrains s.r.o.",
            r"C:\Program Files\Mozilla Firefox",
            "Microsoft Corporation",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0",
            "VLC media player",
            "Some Game Launcher",
        ] {
            names.add(name);
        }
        for folder in [
            "Code",
            "JetBrains",
            "Mozilla",
            "Spotify",
            "vlc",
            "firefox-updates",
            "ab",
            "VisualStudio",
        ] {
            assert!(names.may_include(folder), "{folder}");
        }
        for folder in [
            "OldGame",
            "Old Game",
            "Acme Software",
            "Müllers Programm",
            "Paint.NET",
        ] {
            assert!(!names.may_include(folder), "{folder}");
        }
    }

    #[test]
    fn nothing_known_is_recognized() {
        assert!(Names::default().is_empty());
    }
}
