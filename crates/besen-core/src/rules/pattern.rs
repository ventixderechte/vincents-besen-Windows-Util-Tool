use std::ffi::OsStr;

/// Matches a file name against a pattern with `*` (any text) and `?` (one character), ignoring
/// case. Only ever returns to the last `*`, so patterns cannot cause exponential run times.
pub fn matches(pattern: &str, name: &OsStr) -> bool {
    let fold = |text: &str| -> Vec<char> { text.chars().flat_map(char::to_lowercase).collect() };
    let (pattern, name) = (fold(pattern), fold(&name.to_string_lossy()));
    let (mut p, mut n) = (0, 0);
    // Position after the last `*` and the name position it was tried with.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p + 1, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((after, tried)) => {
                    star = Some((after, tried + 1));
                    p = after;
                    n = tried + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn supports_star_and_question_mark() {
        let m = |p: &str, n: &str| matches(p, n.as_ref());
        assert!(m("*", ""));
        assert!(m("*.dmp", "Programm.exe.1234.DMP"));
        assert!(!m("*.dmp", "a.dmp.txt"));
        assert!(m("a?c", "abc"));
        assert!(!m("a?c", "ac"));
        assert!(m("*a*b*", "xxaYYbzz"));
        assert!(!m("", "a"));
        assert!(m("MÜLL*", "müll.tmp"));
    }

    proptest! {
        #[test]
        fn literal_names_match_themselves(name in "[a-zA-Z0-9äöü ._-]{0,30}") {
            prop_assert!(matches(&name, name.as_ref()));
            let prefix = format!("{name}*");
            let longer = format!("{name}x");
            prop_assert!(matches(&prefix, longer.as_ref()));
            prop_assert!(!matches(&name, longer.as_ref()));
        }
    }
}
