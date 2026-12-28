//! Cutting text to a length for display, and comparing it in a search.

/// Collapse whitespace and clip to `max` characters, ending in `…` when cut.
pub fn clip(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!(
            "{}…",
            flat.chars().take(max.saturating_sub(1)).collect::<String>()
        )
    }
}

/// `s` as it is when it fits in `max` characters, else its first `max` characters and `…`.
pub fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

/// `s` as a search compares it: lower case, without accents, however they are written.
pub fn plain(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' => 'o',
            'ù'..='ü' => 'u',
            'ý' | 'ÿ' => 'y',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_flattens_and_fits_in_max() {
        assert_eq!(clip("a  b\nc", 10), "a b c");
        assert_eq!(clip("abcdefghij", 5), "abcd…");
    }

    #[test]
    fn plain_compares_words_with_and_without_accents() {
        assert_eq!(plain("Ampliaci\u{f3}n \u{d1}and\u{fa}"), "ampliacion nandu");
        assert_eq!(plain("Ampliacio\u{301}n"), "ampliacion");
        assert_eq!(
            plain("\u{41f}\u{41b}\u{410}\u{41d}"),
            "\u{43f}\u{43b}\u{430}\u{43d}"
        );
    }

    #[test]
    fn cut_keeps_max_characters_then_an_ellipsis() {
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(cut("abcdef", 3), "abc…");
        assert_eq!(cut("ééé", 2), "éé…");
    }
}
