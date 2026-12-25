//! Number formatting for display, in the notation of the current language.

use crate::lang::{self, Language};

/// Formats a byte count like Windows Explorer does: powers of 1024 with the labels KB, MB, GB, TB.
pub fn bytes(value: u64) -> String {
    bytes_in(lang::current(), value)
}

fn bytes_in(language: Language, value: u64) -> String {
    const UNITS: [&str; 5] = ["Byte", "KB", "MB", "GB", "TB"];
    let german = language == Language::German;
    if value < 1024 {
        let unit = if german || value == 1 {
            UNITS[0]
        } else {
            "bytes"
        };
        return format!("{value} {unit}");
    }
    let mut scaled = value as f64;
    let mut unit = 0;
    // 1023.95 would be displayed as "1024,0", so switch to the next unit before that.
    while scaled >= 1023.95 && unit < UNITS.len() - 1 {
        scaled /= 1024.0;
        unit += 1;
    }
    let text = format!("{scaled:.1} {}", UNITS[unit]);
    if german { text.replace('.', ",") } else { text }
}

/// Share of `part` in `total` between 0.0 and 1.0. Returns 0.0 for an empty total.
pub fn ratio(part: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (part as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

/// Formats a whole number with thousands separators.
pub fn number(value: u64) -> String {
    number_in(lang::current(), value)
}

fn number_in(language: Language, value: u64) -> String {
    let separator = match language {
        Language::German => '.',
        Language::English => ',',
    };
    let digits = value.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(separator);
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_groups_thousands() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(1000), "1.000");
        assert_eq!(number(1_234_567), "1.234.567");
    }

    #[test]
    fn bytes_uses_german_decimal_comma_and_explorer_units() {
        assert_eq!(bytes(0), "0 Byte");
        assert_eq!(bytes(1023), "1023 Byte");
        assert_eq!(bytes(1024), "1,0 KB");
        assert_eq!(bytes(1536), "1,5 KB");
        assert_eq!(bytes(5 * 1024 * 1024 * 1024), "5,0 GB");
    }

    #[test]
    fn english_uses_point_and_comma_the_other_way_round() {
        assert_eq!(number_in(Language::English, 1_234_567), "1,234,567");
        assert_eq!(bytes_in(Language::English, 1536), "1.5 KB");
        assert_eq!(bytes_in(Language::English, 0), "0 bytes");
        assert_eq!(bytes_in(Language::English, 1), "1 Byte");
    }

    #[test]
    fn bytes_never_shows_1024_of_a_smaller_unit() {
        assert_eq!(bytes(1024 * 1024 - 1), "1,0 MB");
    }

    #[test]
    fn bytes_handles_the_maximum() {
        assert_eq!(bytes(u64::MAX), "16777216,0 TB");
    }

    #[test]
    fn ratio_is_bounded() {
        assert_eq!(ratio(1, 0), 0.0);
        assert_eq!(ratio(1, 4), 0.25);
        assert_eq!(ratio(5, 4), 1.0);
    }
}
