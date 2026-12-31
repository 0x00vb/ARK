//! Commands written for one time. A saved rule for a command is its exact text, so a lasting yes
//! to one of these would never match again.

/// Whether `command` was written for this one time: more than one line, a heredoc, several
/// commands joined, or a script handed to an interpreter.
pub(crate) fn is_one_off_command(command: &str) -> bool {
    let command = command.trim();
    command.contains('\n') || words(command).is_none_or(|words| runs_inline_script(&words))
}

/// The words of one simple command, as a shell reads its quotes. `None` when something joins
/// commands (`&&`, `||`, `;`, `|`, `&`) or opens a heredoc.
fn words(command: &str) -> Option<Vec<String>> {
    let mut words = vec![String::new()];
    let mut chars = command.chars().peekable();
    let (mut quote, mut before) = (None, ' ');
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        let word = words.last_mut().expect("starts with one word");
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (None | Some('"'), '\\') => word.extend([Some(c), chars.next()].into_iter().flatten()),
            (Some(_), _) => word.push(c),
            (None, '\'' | '"') => quote = Some(c),
            (None, ';' | '|') if next.is_some() => return None,
            // `2>&1` and `&>log` redirect; they join nothing.
            (None, '&') if next.is_some_and(|n| n != '>') && !matches!(before, '>' | '<') => {
                return None
            }
            (None, '<') if next == Some('<') => return None,
            (None, c) if c.is_whitespace() => words.push(String::new()),
            (None, _) => word.push(c),
        }
        before = c;
    }
    words.retain(|w| !w.is_empty());
    Some(words)
}

/// Whether an interpreter is handed its program on the command line (`python3 -c "…"`).
fn runs_inline_script(words: &[String]) -> bool {
    words.iter().enumerate().any(|(i, word)| {
        let name = word
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(word)
            .to_lowercase();
        let name = name.trim_end_matches(".exe");
        let flags: &[&str] = match name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') {
            "python" | "sh" | "bash" | "zsh" => &["c"],
            "node" | "bun" => &["e", "p", "--eval", "--print"],
            "ruby" | "osascript" => &["e"],
            "perl" => &["e", "E"],
            "powershell" | "pwsh" => &["c", "-command", "-Command", "-EncodedCommand"],
            "cmd" => &["/c", "/C"],
            _ => return false,
        };
        words[i + 1..]
            .iter()
            .take_while(|w| w.starts_with('-') || (name == "cmd" && w.starts_with('/')))
            .any(|w| {
                flags.iter().any(|flag| {
                    // A letter may close a group of short flags: `-lc`, `-pe`.
                    w == flag || (flag.len() == 1 && !w.starts_with("--") && w.ends_with(flag))
                })
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_one_off_when_its_saved_rule_would_never_match_again() {
        for (command, one_off) in [
            ("npm run dev", false),
            ("npm run typecheck", false),
            ("npx tsc --noEmit", false),
            ("npx drizzle-kit generate --name experiences", false),
            ("cargo test -j 4 -p ark-runtime -- --nocapture", false),
            ("python3 -I scripts/make_cover.py art.png cover.png", false),
            ("python3 -m pytest -c ci.ini", false),
            (
                "node --test crates/ark-ui/tests/web/approval-card.test.mjs",
                false,
            ),
            ("ruby -Ilib test/all.rb", false),
            ("bash --norc scripts/check.sh", false),
            ("git -c core.pager=cat log --oneline -3", false),
            ("grep -c 'a|b' notes.txt", false),
            ("git commit -m \"fix; tidy && ship\"", false),
            ("cargo build 2>&1", false),
            ("cargo build &> build.log", false),
            ("find . -name x -exec rm {} \\;", false),
            ("npm install && npm run dev", true),
            ("df -h ~; git status --short", true),
            ("git log --oneline | head -20", true),
            ("cargo test || true", true),
            ("npm run dev & sleep 5", true),
            ("cat <<'EOF' > notes.txt", true),
            ("echo one\necho two", true),
            ("python3 -c \"import docx; print('ok')\"", true),
            (".venv/bin/python3.12 -I -c 'print(1)'", true),
            (
                "osascript -e 'tell application \"Notes\" to activate' -e 'delay 1'",
                true,
            ),
            ("/bin/zsh -lc 'ls'", true),
            ("node -e 'process.exit(0)'", true),
            ("perl -pe 's/a/b/' file", true),
            ("powershell -NoProfile -Command Get-Date", true),
            ("cmd /c dir", true),
        ] {
            assert_eq!(is_one_off_command(command), one_off, "{command}");
        }
    }
}
