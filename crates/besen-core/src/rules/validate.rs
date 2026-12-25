use super::{Base, Category, EvidenceStatus, Risk, Rule, SCHEMA_VERSION, Scope, Target};
use std::collections::HashSet;

#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    #[error("rule file is not valid: {0}")]
    Syntax(#[from] toml::de::Error),
    #[error("unsupported schema version {0}")]
    Schema(u32),
    #[error("{id}: {problem}")]
    Invalid { id: String, problem: &'static str },
}

fn invalid(id: &str, problem: &'static str) -> RuleError {
    RuleError::Invalid {
        id: id.to_owned(),
        problem,
    }
}

pub(super) fn check_schema(version: u32) -> Result<(), RuleError> {
    if version == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(RuleError::Schema(version))
    }
}

pub(super) fn check_unique_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Result<(), RuleError> {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(invalid(id, "duplicate id"));
        }
    }
    Ok(())
}

pub(super) fn check_rule(rule: &Rule) -> Result<(), RuleError> {
    let fail = |problem| Err(invalid(&rule.id, problem));
    let valid_id = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-';
    if rule.id.is_empty() || !rule.id.chars().all(valid_id) {
        return fail("id may only contain a-z, 0-9, dot and hyphen");
    }
    if rule.version == 0 {
        return fail("version starts at 1");
    }
    if [&rule.name, &rule.description, &rule.effect]
        .iter()
        .flat_map(|text| [&text.de, &text.en])
        .any(|text| text.trim().is_empty())
    {
        return fail("name, description and effect are required");
    }
    if rule.evidence.sources.is_empty() {
        return fail("at least one source is required");
    }
    if rule.enabled_by_default
        && (rule.risk != Risk::Low || rule.evidence.status != EvidenceStatus::Official)
    {
        return fail("only documented rules with low risk may be enabled by default");
    }
    if rule.conditions.min_age_days > 3650 {
        return fail("minimum age is limited to 3650 days");
    }
    // The elevated worker must not start from a folder the user can redirect.
    let for_all_users = match &rule.target {
        Target::Files { base, .. } => matches!(base, Base::Windows | Base::ProgramData),
        Target::Native { .. } => false,
    };
    if rule.scope == Scope::Machine && !for_all_users {
        return fail("a machine rule can only use files below Windows or ProgramData");
    }
    if let Target::Files {
        paths,
        include,
        exclude,
        ..
    } = &rule.target
    {
        if paths.is_empty() {
            return fail("at least one path is required");
        }
        if include.is_empty() {
            return fail("at least one include pattern is required");
        }
        for path in paths {
            check_relative_path(&rule.id, path)?;
        }
        let bad = |p: &String| p.is_empty() || p.contains(['\\', '/', ':']);
        if include.iter().chain(exclude).any(bad) {
            return fail("a pattern matches names only and cannot contain a path");
        }
        let everything = include.iter().any(|p| p.chars().all(|c| c == '*'));
        if everything
            && rule.conditions.min_age_days == 0
            && rule.category != Category::Cache
            && rule.category != Category::Diagnostics
        {
            return fail("matching everything needs a minimum age unless it is a cache");
        }
    }
    Ok(())
}

/// Accepts only plain relative paths such as `Vendor\Cache`.
///
/// # Errors
/// Fails for everything that could leave the base folder or that Windows would reinterpret.
pub fn check_relative_path(id: &str, path: &str) -> Result<(), RuleError> {
    const RESERVED: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];
    let fail = |problem| Err(invalid(id, problem));
    if path.is_empty() {
        return fail("path is empty");
    }
    for segment in path.split('\\') {
        if segment.is_empty() {
            return fail("path is absolute or has an empty segment");
        }
        // Also covers `.` and `..`. Windows silently drops trailing dots and spaces.
        if segment.ends_with(['.', ' ']) || segment.starts_with(' ') {
            return fail("path segment starts or ends with a dot or space");
        }
        if segment
            .chars()
            .any(|c| c.is_control() || r#"/:*?"<>|%"#.contains(c))
        {
            return fail("path contains a forbidden character");
        }
        let stem = segment
            .split('.')
            .next()
            .unwrap_or(segment)
            .trim_end()
            .to_lowercase();
        let numbered = ["com", "lpt"].iter().any(|device| {
            stem.strip_prefix(device).is_some_and(|rest| {
                rest.chars().count() == 1 && !rest.starts_with(char::is_alphabetic)
            })
        });
        if numbered || RESERVED.contains(&stem.as_str()) {
            return fail("path contains a device name");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsops::is_within;
    use proptest::prelude::*;
    use std::path::Path;

    #[test]
    fn plain_relative_paths_are_accepted() {
        for path in [
            "Temp",
            r"Google\Chrome\User Data",
            "Größe",
            ".cache",
            "Common",
            "com10",
        ] {
            assert!(check_relative_path("t", path).is_ok(), "{path}");
        }
    }

    #[test]
    fn escaping_and_ambiguous_paths_are_rejected() {
        for path in [
            "",
            r"\",
            r"\Windows",
            r"\\server\share",
            r"\\?\C:\x",
            r"C:\x",
            "C:x",
            "..",
            r"a\..\b",
            r"a\.\b",
            r"a\",
            r"a\\b",
            "a/b",
            "a:stream",
            "Config.Msi::$INDEX_ALLOCATION",
            "%TEMP%",
            "a*",
            "a?",
            "a.",
            "a ",
            " a",
            r"a \b",
            "nul",
            "NUL.txt",
            r"x\CON",
            "com1",
            "LPT9.log",
            "COM¹",
            "a\0b",
            "a\nb",
        ] {
            assert!(check_relative_path("t", path).is_err(), "{path:?}");
        }
    }

    proptest! {
        #[test]
        fn accepted_paths_never_leave_the_base(path in r"[a-zA-Z.: \\/%~?*]{1,24}") {
            if check_relative_path("t", &path).is_ok() {
                let base = Path::new(r"Q:\base");
                let joined = base.join(&path);
                prop_assert!(is_within(&joined, base));
                // Windows' own normalization must not change the result either.
                let normalized = std::path::absolute(&joined).unwrap();
                prop_assert_eq!(normalized, joined);
            }
        }
    }
}
