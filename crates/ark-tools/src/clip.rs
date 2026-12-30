//! Cutting a long command output to what an agent is shown. Lines stay whole and no
//! character is split; a line too long to keep whole is cut by characters.

/// How many of `lines` fit in `max` characters.
fn fitting<'a>(lines: impl Iterator<Item = &'a &'a str>, max: usize) -> usize {
    let mut used = 0;
    lines
        .take_while(|l| {
            used += l.chars().count();
            used <= max
        })
        .count()
}

/// The byte where the last `n` characters of `text` begin.
fn last_chars(text: &str, n: usize) -> usize {
    match n.checked_sub(1) {
        Some(n) => text.char_indices().rev().nth(n).map_or(0, |(i, _)| i),
        None => text.len(),
    }
}

/// The start and the end of `text` in about `max` characters (3/8 and 5/8), with one line
/// between them saying what is missing: a listing is read from its top, an error is at its end.
pub fn ends(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let (head, tail) = (max * 3 / 8, max - max * 3 / 8);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let first = fitting(lines.iter(), head);
    let last = fitting(lines[first..].iter().rev(), tail);
    if first > 0 && last > 0 {
        let end = lines.len() - last;
        return format!(
            "{}[{} lines not shown (lines {} to {}): run it again printing only those, e.g. `| sed -n '{},{}p'`]\n{}",
            lines[..first].concat(),
            end - first,
            first + 1,
            end,
            first + 1,
            end,
            lines[end..].concat()
        );
    }
    let cut = text.char_indices().nth(head).map_or(text.len(), |(i, _)| i);
    format!(
        "{}\n[{} characters not shown]\n{}",
        &text[..cut],
        count - max,
        &text[last_chars(text, tail)..]
    )
}

/// The last lines of `text` that fit in `max` characters.
pub fn tail(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    match fitting(lines.iter().rev(), max) {
        0 => text[last_chars(text, max)..].to_string(),
        n => lines[lines.len() - n..].concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ascii_text_is_cut_between_lines_or_characters() {
        let lines = "año ñandú €\n".repeat(100);
        let out = ends(&lines, 100);
        assert!(out
            .lines()
            .all(|l| l == "año ñandú €" || l.starts_with('[')));
        assert!(out.contains("lines not shown (lines 4 to 95)"), "{out}");
        assert_eq!(tail(&lines, 30), "año ñandú €\n".repeat(2));
        let one = "€".repeat(500);
        let out = ends(&one, 80);
        assert!(out.starts_with(&"€".repeat(30)) && out.ends_with(&"€".repeat(50)));
        assert!(out.contains("[420 characters not shown]"), "{out}");
        assert_eq!(tail(&one, 7), "€".repeat(7));
        assert_eq!(ends("corto ñ", 80), "corto ñ");
    }
}
