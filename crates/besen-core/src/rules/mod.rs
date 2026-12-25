//! Built-in cleaning rules. Rules are data: they cannot express commands, absolute paths or
//! environment variables.

mod pattern;
mod validate;

pub use pattern::matches;
pub use validate::{RuleError, check_relative_path};

use crate::{browser::BrowserDef, lang::Text, paths::KnownFolders};
use serde::Deserialize;
use std::path::Path;

pub const SCHEMA_VERSION: u32 = 1;

const RULE_FILES: [&str; 2] = [
    include_str!("../../../../rules/windows/user.toml"),
    include_str!("../../../../rules/windows/machine.toml"),
];
const BROWSER_FILE: &str = include_str!("../../../../rules/browsers/browsers.toml");

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub version: u32,
    pub category: Category,
    pub scope: Scope,
    pub name: Text,
    pub description: Text,
    /// What the user loses or has to expect.
    pub effect: Text,
    pub risk: Risk,
    pub enabled_by_default: bool,
    pub target: Target,
    #[serde(default)]
    pub conditions: Conditions,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Temp,
    RecycleBin,
    Diagnostics,
    Cache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    User,
    /// Needs administrator rights.
    Machine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Files {
        base: Base,
        paths: Vec<String>,
        include: Vec<String>,
        #[serde(default)]
        exclude: Vec<String>,
        unit: Unit,
    },
    Native {
        action: NativeAction,
    },
}

/// Known folders that rules may start from. Environment variables are not supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Base {
    LocalAppData,
    RoamingAppData,
    ProgramData,
    Windows,
}

impl Base {
    pub fn resolve(self, folders: &KnownFolders) -> &Path {
        match self {
            Self::LocalAppData => &folders.local_app_data,
            Self::RoamingAppData => &folders.roaming_app_data,
            Self::ProgramData => &folders.program_data,
            Self::Windows => &folders.windows,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    /// Every matching file directly in the folder counts on its own. Subfolders are ignored.
    File,
    /// A direct child counts only as a whole, including everything below it.
    TopLevelEntry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeAction {
    RecycleBin,
    ThumbnailCache,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conditions {
    #[serde(default)]
    pub min_age_days: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub status: EvidenceStatus,
    pub sources: Vec<String>,
    pub verified_on: toml::value::Datetime,
    #[serde(default)]
    pub verified_builds: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    /// Documented by the vendor.
    Official,
    /// Seen on a real system.
    Observed,
    /// Derived, but not confirmed on a real system yet.
    Unverified,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    schema_version: u32,
    rule: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BrowserFile {
    schema_version: u32,
    browser: Vec<BrowserDef>,
}

/// All validated rules of this version.
#[derive(Debug, Clone)]
pub struct RuleSet {
    pub rules: Vec<Rule>,
    pub browsers: Vec<BrowserDef>,
}

impl RuleSet {
    /// # Errors
    /// Fails if a built-in rule is invalid. A test makes sure that this never ships.
    pub fn built_in() -> Result<Self, RuleError> {
        let mut rules = Vec::new();
        for text in RULE_FILES {
            rules.extend(parse_rules(text)?);
        }
        validate::check_unique_ids(rules.iter().map(|rule| rule.id.as_str()))?;
        Ok(Self {
            rules,
            browsers: parse_browsers(BROWSER_FILE)?,
        })
    }
}

fn parse_rules(text: &str) -> Result<Vec<Rule>, RuleError> {
    let file: RuleFile = toml::from_str(text)?;
    validate::check_schema(file.schema_version)?;
    for rule in &file.rule {
        validate::check_rule(rule)?;
    }
    Ok(file.rule)
}

fn parse_browsers(text: &str) -> Result<Vec<BrowserDef>, RuleError> {
    let file: BrowserFile = toml::from_str(text)?;
    validate::check_schema(file.schema_version)?;
    validate::check_unique_ids(file.browser.iter().map(|browser| browser.id.as_str()))?;
    for browser in &file.browser {
        check_relative_path(&browser.id, &browser.user_data)?;
    }
    Ok(file.browser)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsops::protect::Protection;

    const VALID: &str = r#"
schema_version = 1
[[rule]]
id = "test.rule"
version = 1
category = "cache"
scope = "user"
name = { de = "Test", en = "Test" }
description = { de = "d", en = "d" }
effect = { de = "e", en = "x" }
risk = "low"
enabled_by_default = true
target = { kind = "files", base = "LocalAppData", paths = ['A\B'], include = ["*"], unit = "file" }
evidence = { status = "official", sources = ["https://example.org"], verified_on = 2026-12-25 }
"#;

    fn error(from: &str, to: &str) -> String {
        assert!(VALID.contains(from), "{from}");
        parse_rules(&VALID.replacen(from, to, 1))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn built_in_rules_are_valid_and_stay_outside_protected_places() {
        let set = RuleSet::built_in().unwrap();
        assert_eq!((set.rules.len(), set.browsers.len()), (9, 7));
        let folders = KnownFolders::below(Path::new(r"Q:\"));
        let protection = Protection::new(&folders);
        for rule in &set.rules {
            if let Target::Files { base, paths, .. } = &rule.target {
                for path in paths {
                    let root = base.resolve(&folders).join(path);
                    assert!(protection.allows_root(&root), "{}: {path}", rule.id);
                }
                let machine = matches!(base, Base::ProgramData | Base::Windows);
                assert_eq!(rule.scope == Scope::Machine, machine, "{}", rule.id);
            }
        }
    }

    #[test]
    fn a_valid_rule_is_accepted() {
        assert_eq!(parse_rules(VALID).unwrap()[0].id, "test.rule");
    }

    #[test]
    fn unknown_or_dangerous_content_is_rejected() {
        assert!(error("version = 1\n[[", "version = 2\n[[").contains("schema"));
        assert!(error("name =", "command = \"del\"\nname =").contains("command"));
        assert!(error("kind = \"files\"", "kind = \"shell\"").contains("shell"));
        assert!(error("unit = \"file\"", "unit = \"file\", run = \"x\"").contains("run"));
        assert!(error("\"LocalAppData\"", "\"%TEMP%\"").contains("%TEMP%"));
        assert!(error("en = \"x\"", "en = \" \"").contains("effect"));
        assert!(error("sources = [\"https://example.org\"]", "sources = []").contains("source"));
        assert!(error("test.rule", "Test Rule").contains("id"));
        assert!(error("['A\\B']", "[]").contains("path"));
        assert!(error("[\"*\"]", "[]").contains("include"));
        assert!(error("[\"*\"]", "['a\\*']").contains("pattern"));
    }

    #[test]
    fn machine_rules_cannot_start_in_folders_of_the_user() {
        let user_folder = error("\"user\"", "\"machine\"");
        assert!(user_folder.contains("machine rule"), "{user_folder}");
        let machine = VALID.replacen("\"user\"", "\"machine\"", 1);
        assert!(parse_rules(&machine.replacen("LocalAppData", "ProgramData", 1)).is_ok());
    }

    #[test]
    fn defaults_must_be_harmless_and_documented() {
        assert!(error("risk = \"low\"", "risk = \"medium\"").contains("default"));
        assert!(error("\"official\"", "\"observed\"").contains("default"));
        // Everything in a folder without a minimum age is only acceptable for caches.
        assert!(error("\"cache\"", "\"temp\"").contains("age"));
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        assert!(validate::check_unique_ids(["a", "b", "a"].into_iter()).is_err());
    }
}
