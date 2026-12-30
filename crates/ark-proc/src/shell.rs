//! The person's shell and its environment. An app started from the Dock or a service manager
//! does not read the person's shell setup, so the PATH it has misses version managers (nvm,
//! rustup) and Homebrew. The login shell is asked once for its environment, as editors do.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::RwLock;

/// What the environment is read through; the output before it is the shell's own noise.
const MARK: &str = "__ARK_ENV__";
/// The longest a shell setup may take to answer.
const READ_TIME: Duration = Duration::from_secs(10);

/// A shell and the environment commands run with.
pub struct Shell {
    program: PathBuf,
    /// Read from the login shell; `None` until first asked, or after [`Shell::refresh`].
    env: RwLock<Option<Vec<(OsString, OsString)>>>,
    /// Never asked: this environment is used as given (tests, an app's own).
    fixed: bool,
}

impl Shell {
    /// The person's shell (`$SHELL`, else `/bin/sh`), its environment read on first use.
    pub fn person() -> Shell {
        let program = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| PathBuf::from("/bin/sh"));
        Shell {
            program,
            env: RwLock::new(None),
            fixed: false,
        }
    }

    /// `program` with `env` as it is, never read from a login shell.
    pub fn fixed(program: impl Into<PathBuf>, env: Vec<(OsString, OsString)>) -> Shell {
        Shell {
            program: program.into(),
            env: RwLock::new(Some(env)),
            fixed: true,
        }
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    /// The environment commands run with.
    pub async fn env(&self) -> Vec<(OsString, OsString)> {
        if let Some(env) = self.env.read().await.as_ref() {
            return env.clone();
        }
        let mut slot = self.env.write().await;
        if let Some(env) = slot.as_ref() {
            return env.clone();
        }
        let env = match read_login_env(&self.program).await {
            Some(env) => env,
            None => {
                tracing::warn!(
                    "could not read the environment of {}; processes get ARK's own",
                    self.program.display()
                );
                std::env::vars_os().collect()
            }
        };
        // Commands run with the person's environment, never the runtime's own credentials.
        let env = ark_os::process::without_runtime_credentials(env);
        *slot = Some(env.clone());
        env
    }

    /// Read the environment again on next use (after an install changed the shell setup).
    pub async fn refresh(&self) {
        if !self.fixed {
            *self.env.write().await = None;
        }
    }

    /// Where `program` is in `env`'s PATH, if anywhere. A path (`./run.sh`) is taken as is.
    pub fn find(program: &str, env: &[(OsString, OsString)], cwd: &Path) -> Option<PathBuf> {
        if program.contains('/') {
            let p = cwd.join(program);
            return p.exists().then_some(p);
        }
        let path = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v)?;
        std::env::split_paths(path)
            .map(|d| d.join(program))
            .find(|p| is_executable(p))
    }
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// `$SHELL -i -l -c 'env -0'`, with no terminal and a time limit. `None` when it fails.
async fn read_login_env(shell: &Path) -> Option<Vec<(OsString, OsString)>> {
    let script = format!("printf '\\n{MARK}\\n'; /usr/bin/env -0");
    let mut command = tokio::process::Command::new(shell);
    ark_os::process::scrub_runtime_credentials(command.as_std_mut());
    let out = command
        .args(["-i", "-l", "-c", &script])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(READ_TIME, out).await.ok()?.ok()?;
    parse_env(&out.stdout)
}

/// The variables after the mark, `NAME=value` separated by NUL bytes.
fn parse_env(out: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    let mark = format!("\n{MARK}\n");
    let at = out.windows(mark.len()).position(|w| w == mark.as_bytes())?;
    let body = &out[at + mark.len()..];
    let env: Vec<(OsString, OsString)> = body
        .split(|b| *b == 0)
        .filter_map(|kv| {
            let eq = kv.iter().position(|b| *b == b'=')?;
            let (k, v) = (&kv[..eq], &kv[eq + 1..]);
            // A shell's own bookkeeping, not the person's environment.
            if k.is_empty() || k == b"_" || k == b"SHLVL" || k == b"OLDPWD" || k == b"PWD" {
                return None;
            }
            Some((bytes_os(k), bytes_os(v)))
        })
        .collect();
    env.iter().any(|(k, _)| k == "PATH").then_some(env)
}

#[cfg(unix)]
fn bytes_os(b: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(b).to_os_string()
}

#[cfg(not(unix))]
fn bytes_os(b: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(b).into_owned())
}

/// The program a command line starts, when it can be told without running it: the first word
/// after `NAME=value` settings. `None` for a shell word (`cd`, `export`, `(`), which the shell
/// itself runs, and after a setting only the shell can read (`tmp=$(mktemp x)`, `A="b c"`).
pub fn program_of(command: &str) -> Option<String> {
    const SHELL_WORDS: &[&str] = &[
        "cd", "export", "source", ".", "exec", "env", "set", "unset", "eval", "if", "for", "while",
        "case", "until", "{", "[[", "!", "time", "nohup", "sudo", "trap", "ulimit", "umask",
        "alias", "setopt", "unsetopt", "shopt", "declare", "typeset", "local", "function", "wait",
        "command", "builtin", "pushd", "popd", ":", "exit", "return", "break", "shift", "read",
        "type", "hash", "autoload", "emulate",
    ];
    let is_setting = |w: &&str| w.contains('=') && !w.starts_with(['=', '-']);
    let mut words = command
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(str::split_whitespace)
        .skip_while(|w| is_setting(w) && !w.contains(['$', '`', '"', '\'', '\\', ';', '&', '|']));
    let word = words.next().filter(|w| !is_setting(w))?;
    // `ffmpeg<in`: the program ends where a redirection begins. `2>log npm`: none is told yet.
    let word = word
        .split(['<', '>'])
        .next()
        .filter(|w| w.parse::<u8>().is_err())?;
    let word = word.trim_matches(|c| c == '"' || c == '\'');
    if word.is_empty()
        || SHELL_WORDS.contains(&word)
        || word.contains(['$', '`', ';', '&', '|', '(', ')'])
    {
        return None;
    }
    Some(word.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_starts_after_the_mark() {
        let out = b"noise from a prompt theme\n__ARK_ENV__\nPATH=/a:/b\0HOME=/h\0_=/usr/bin/env\0";
        let env = parse_env(out).unwrap();
        assert_eq!(
            env,
            vec![
                ("PATH".into(), "/a:/b".into()),
                ("HOME".into(), "/h".into())
            ]
        );
        assert!(parse_env(b"no mark here").is_none());
    }

    #[test]
    fn the_program_is_the_first_word_after_settings() {
        assert_eq!(program_of("npm run dev").as_deref(), Some("npm"));
        assert_eq!(
            program_of("PORT=3001 NODE_ENV=dev pnpm dev").as_deref(),
            Some("pnpm")
        );
        assert_eq!(
            program_of("./bin/server --port 3").as_deref(),
            Some("./bin/server")
        );
        assert_eq!(program_of("# tests\nnpm test").as_deref(), Some("npm"));
        assert_eq!(program_of("ffmpeg<in.mov").as_deref(), Some("ffmpeg"));
        assert_eq!(program_of("cd web && npm run dev"), None);
        assert_eq!(program_of("$HOME/bin/x"), None);
        for the_shell_decides in [
            "tmp=$(mktemp /tmp/audit.XXXXXX.db) && sqlite3 a.db",
            "NAME=\"two words\" npm run dev",
            "NAME='two words' npm run dev",
            "A=1; npm run dev",
            "A=1",
            "(cd web && npm run dev)",
            "setopt no_nomatch; ls",
            "until curl -s localhost; do sleep 1; done",
            "exit 1",
            "2>/dev/null ls",
            ">log npm test",
        ] {
            assert_eq!(program_of(the_shell_decides), None, "{the_shell_decides}");
        }
        assert_eq!(program_of("   "), None);
    }

    static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Tests that change this process's environment take this lock.
    fn lock() -> std::sync::MutexGuard<'static, ()> {
        ENV.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn credentials_in_this_process() {
        std::env::set_var("ARK_SECRETS_KEY", "secret");
        std::env::set_var("ARK_ACCOUNT_TOKEN", "token");
        std::env::set_var("ARK_ENDPOINTS", "router=http://x");
        std::env::set_var("ROUTER_API_KEY", "key");
        std::env::set_var("ARK_TEST_OWN", "mine");
    }

    fn names(env: &[(OsString, OsString)]) -> Vec<String> {
        env.iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect()
    }

    fn person_shell(program: &str) -> Shell {
        Shell {
            program: PathBuf::from(program),
            env: RwLock::new(None),
            fixed: false,
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_login_environment_has_no_runtime_credentials() {
        let _env = lock();
        credentials_in_this_process();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let env = names(&person_shell("/bin/sh").env().await);
                assert!(env.contains(&"ARK_TEST_OWN".to_string()));
                for held in ["ARK_SECRETS_KEY", "ARK_ACCOUNT_TOKEN", "ROUTER_API_KEY"] {
                    assert!(!env.contains(&held.to_string()), "{held} reached a command");
                }
            });
    }

    #[test]
    fn the_fallback_environment_has_no_runtime_credentials() {
        let _env = lock();
        credentials_in_this_process();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let env = names(&person_shell("/no/such/shell").env().await);
                assert!(env.contains(&"ARK_TEST_OWN".to_string()));
                for held in ["ARK_SECRETS_KEY", "ARK_ACCOUNT_TOKEN", "ROUTER_API_KEY"] {
                    assert!(!env.contains(&held.to_string()), "{held} reached a command");
                }
            });
    }
}
