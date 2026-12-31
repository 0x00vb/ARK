//! The steps that set up a computer: connect, look, install, start, pair. And remove.
//!
//! On the computer, for a program named `<name>` by the app's [`ServeContract`]:
//!
//! | Path | Holds |
//! |---|---|
//! | `~/.local/share/<name>/<name>` | the program (0755, in a 0700 folder), in `builds/<sha256>`; `<name>` and `<name>.good` are links |
//! | `~/.local/state/<name>/sock/serve.sock` | the socket it serves on, in a 0700 folder |
//! | `~/.local/state/<name>/serve.log`, `serve.pid` | without `systemd --user`: its output and process |
//! | `~/.config/systemd/user/<name>.service` | with `systemd --user`: the service |
//!
//! `$XDG_RUNTIME_DIR` is not used: it goes away when the person's last session ends.
//!
//! Linux and macOS. The scripts try the GNU tool first, then the BSD one: `sha256sum` or
//! `shasum`, `/proc` or `ps`, `stat -c` or `stat -f`. A Mac has no `systemd`, so it serves in
//! the background with a pid file.

use std::path::PathBuf;

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

use crate::config::KnownHost;
use crate::ssh::{secs, Input, Session, SOCKET_MAX};
use crate::{Failure, Kind, Secret, Step};

/// How the app's program serves, makes tokens and says its version. ARK does not know
/// which program it installs.
pub trait ServeContract: Send + Sync {
    /// The program's file and folder name there: `~/.local/share/<name>/<name>`. Letters,
    /// digits, `.`, `_`, `-`, starting with a letter or digit.
    fn name(&self) -> &str;

    /// Arguments that serve on the Unix socket `socket` and accept the saved tokens. The
    /// program makes the socket mode 0600 and answers HTTP on it, with 2xx on `GET /health`
    /// without a token.
    fn serve_args(&self, socket: &str) -> Vec<String>;

    /// Arguments that make a token named `token` and print it on standard output.
    fn token_args(&self, token: &str) -> Vec<String>;

    /// Arguments that revoke the token named `token`.
    fn revoke_args(&self, token: &str) -> Vec<String>;

    /// Arguments that print the program's version.
    fn version_args(&self) -> Vec<String>;

    /// Environment for every run of the program there.
    fn env(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// The program's store, relative to the home folder, for [`remove`] to delete when asked.
    fn store(&self) -> Option<String> {
        None
    }

    /// The version in the version command's output. Default: its first line.
    fn version_of(&self, stdout: &str) -> Option<String> {
        stdout
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_string)
    }

    /// The token in the token command's output. Default: its last line.
    fn token_of(&self, stdout: &str) -> Option<String> {
        stdout
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .map(str::to_string)
    }
}

/// The build to install: a local file, the SHA-256 it must have (hex), and its version.
#[derive(Clone, Debug)]
pub struct Build {
    pub path: PathBuf,
    pub sha256: String,
    /// What its version command prints after install; empty: any, as long as it runs there.
    pub version: String,
}

/// What [`setup`] does.
#[derive(Clone, Copy, Debug)]
pub struct Plan<'a> {
    pub build: &'a Build,
    /// Make a token with this name (named after the computer). None when the app already
    /// holds one: a setup again then only checks.
    pub token: Option<&'a str>,
}

/// What the computer is, from the Look step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Facts {
    pub home: String,
    pub user: String,
    /// `uname -sm`, as it says it: `Linux x86_64`.
    pub system: String,
    /// `linux` or `macos`; else the kernel name as it says it.
    pub os: String,
    /// `x86_64` or `aarch64`; else the machine as it says it.
    pub arch: String,
    /// `glibc 2.36`, `musl`, or None when it could not tell.
    pub libc: Option<String>,
    /// Free space in the home folder, in KiB.
    pub free_kib: Option<u64>,
    /// The program is there.
    pub installed: bool,
    /// Its version, as [`ServeContract::version_of`] reads it.
    pub version: Option<String>,
    /// Its SHA-256, when `sha256sum` or `shasum` is there.
    pub sha256: Option<String>,
    /// `systemctl --user` answers.
    pub systemd: bool,
    /// The person's services keep running after they log out. None: unknown.
    pub linger: Option<bool>,
    /// `sshd` lets Unix sockets be forwarded. None: unknown (`sshd -T` needs root on most
    /// systems); the tunnel finds out.
    pub forwarding: Option<bool>,
    /// A Mac with the person logged in at its screen (`launchctl print gui/<uid>` answers): the
    /// program can run in that login session and use its apps.
    pub gui: bool,
}

/// The service, after the Start step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Started {
    /// The socket it serves on there.
    pub socket: String,
    /// Run by `systemd --user`; else started in the background with a pid file.
    pub systemd: bool,
    /// It keeps running after the person logs out. False: the window shows "Stops when you
    /// log out of vps".
    pub linger: bool,
    /// A terminal command that turns lingering on with `sudo`, when the person may run it.
    pub linger_terminal: Option<Vec<String>>,
    /// It was started or restarted by this step.
    pub restarted: bool,
    /// It runs in the login session of the person at that Mac's screen (a launchd agent), so
    /// it can use that Mac's apps once they allow it there. False: started from SSH, no screen.
    pub screen: bool,
}

/// What [`setup`] found and did.
#[derive(Debug)]
pub struct Setup {
    pub host: KnownHost,
    pub facts: Facts,
    /// The build was sent by this setup.
    pub installed: bool,
    pub started: Started,
    /// The new token, when the plan asked for one.
    pub token: Option<Secret>,
}

/// Set up the computer: connect, look, install, start, and pair when asked. `progress` hears
/// each step as it begins. Run again on a set-up computer, it changes nothing and only checks.
pub async fn setup(
    session: &Session,
    contract: &dyn ServeContract,
    plan: Plan<'_>,
    mut progress: impl FnMut(Step) + Send,
) -> Result<Setup, Failure> {
    progress(Step::Connect);
    let host = session.connect().await?;
    progress(Step::Look);
    let facts = session.look(contract).await?;
    progress(Step::Install);
    let installed = session.install(contract, &facts, plan.build).await?;
    progress(Step::Start);
    // An install has already restarted it.
    let mut started = session.start(contract, &facts, false).await?;
    started.restarted |= installed;
    let token = match plan.token {
        Some(name) => {
            progress(Step::Pair);
            Some(session.pair(contract, name).await?)
        }
        None => None,
    };
    Ok(Setup {
        host,
        facts,
        installed,
        started,
        token,
    })
}

/// Sets `$serve_word` for `script` and the ones it runs: the first word the program serves with.
fn with_verb(contract: &dyn ServeContract, script: &str) -> String {
    let verb = contract
        .serve_args("")
        .into_iter()
        .next()
        .unwrap_or_default();
    format!(
        "export serve_word='{}'\n{script}",
        verb.replace('\'', r"'\''")
    )
}

/// Whether process `$1` is the program: `$b` as the command itself (after its
/// interpreter when it is a script), then its word `$serve_word`, with the socket among its words.
macro_rules! alive {
    () => {
        r#"alive() { kill -0 "$1" 2>/dev/null || return 1; c=$({ tr '\0' ' ' < "/proc/$1/cmdline" || LC_ALL=en_US.UTF-8 ps -o command= -p "$1"; } 2>/dev/null); case $c in "$b $serve_word"*"$sock"*|"${c%% *} $b $serve_word"*"$sock"*) ;; *) return 1;; esac; }"#
    };
}

/// The lock that setting up, starting and removing share: a folder of process ids in `$q`. Each
/// adds its own, then leaves with `result=busy` if another one is alive.
macro_rules! lock {
    () => {
        r#"say() { echo "result=$1"; exit 0; }
trap 'rm -f "$q/$$"; rmdir "$q" 2>/dev/null || :' EXIT
mkdir -p "$q" && ( : > "$q/$$" ) 2>/dev/null || say busy
for o in "$q"/*; do
  o=${o##*/}
  [ "$o" = "$$" ] && continue
  if kill -0 "$o" 2>/dev/null && [ -z "$(find "$q/$o" -mmin +20 2>/dev/null)" ]; then say busy; fi
  rm -f "$q/$o"
done"#
    };
}

const REMOVE: &str = concat!(
    "q=${11}\n",
    lock!(),
    "\n",
    alive!(),
    "\nu=$1; f=$2; pf=$3; b=$4; s=$5; st=$6; d=$7; store=$8; ag=$9; lb=${10}; sock=$s
if [ -f \"$ag\" ]; then
  launchctl bootout \"gui/$(id -u)/$lb\" >/dev/null 2>&1
  rm -f \"$ag\"
fi
if command -v systemctl >/dev/null 2>&1 && [ -f \"$f\" ]; then
  systemctl --user disable --now \"$u\" >/dev/null 2>&1
  rm -f \"$f\"
  systemctl --user daemon-reload >/dev/null 2>&1
fi
if [ -f \"$pf\" ]; then
  o=$(cat \"$pf\")
  if [ -n \"$o\" ] && alive \"$o\"; then kill \"$o\"; fi
fi
rm -rf \"$s\"
rm -f \"$pf\" \"$st/serve.log\" \"$b\" \"$b.good\" \"$b.run\" \"$b.previous\"
rm -rf \"$q\" \"$d/builds\"; rm -f \"$d/.${b##*/}.link\" \"$d/.${b##*/}.new.\"*
rmdir \"$st\" \"$d\" 2>/dev/null
if [ -n \"$store\" ]; then rm -rf -- \"$store\"; fi
exit 0"
);

/// Take the program off the computer: revoke the token named `token`, stop and disable the
/// service, delete the program and its socket folder, and the store only when
/// `delete_store`. A failed revoke stops here, so the person can try again.
pub async fn remove(
    session: &Session,
    contract: &dyn ServeContract,
    token: Option<&str>,
    delete_store: bool,
) -> Result<(), Failure> {
    let step = Step::Remove;
    let name = checked_name(contract, step)?;
    let home = session.home(step).await?.to_string();
    let p = Paths::new(&home, &name);
    if let Some(token) = token {
        let mut words = vec![p.bin.clone()];
        words.extend(program(contract, &p, contract.revoke_args(token)));
        let ran = session
            .script(
                step,
                "[ -x \"$1\" ] || exit 0; shift; exec \"$@\"",
                &words,
                Input::None,
                secs(60),
            )
            .await?;
        if !ran.ok() {
            return Err(Failure::new(
                step,
                Kind::Failed,
                format!(
                    "Could not revoke the token on {}: {}",
                    session.name(),
                    ran.last_line()
                ),
            ));
        }
    }
    let store = match (delete_store, contract.store()) {
        (true, Some(s)) => Some(checked_store(&s, step)?),
        _ => None,
    };
    let store = store.map(|s| format!("{home}/{s}")).unwrap_or_default();
    let lock = format!("{}/.{name}.lock", p.dir);
    let ran = session
        .script(
            step,
            &with_verb(contract, REMOVE),
            &[
                &p.unit_name,
                &p.unit,
                &p.pid,
                &p.bin,
                &p.sock_dir,
                &p.state,
                &p.dir,
                &store,
                &p.agent,
                &p.label,
                &lock,
            ],
            Input::None,
            secs(60),
        )
        .await?;
    if !ran.ok() {
        return Err(Failure::new(
            step,
            Kind::Failed,
            format!(
                "Could not remove from {}: {}",
                session.name(),
                ran.last_line()
            ),
        ));
    }
    if ran.stdout.lines().any(|l| l.trim() == "result=busy") {
        let words = format!("{} is being set up; try again in a minute", session.name());
        return Err(Failure::new(step, Kind::Failed, words));
    }
    Ok(())
}

/// Where things go on the computer for `name`.
struct Paths {
    dir: String,
    bin: String,
    state: String,
    sock_dir: String,
    socket: String,
    pid: String,
    log: String,
    unit_dir: String,
    unit: String,
    unit_name: String,
    home: String,
    agent_dir: String,
    agent: String,
    label: String,
}

impl Paths {
    fn new(home: &str, name: &str) -> Paths {
        let home = home.trim_end_matches('/');
        let dir = format!("{home}/.local/share/{name}");
        let state = format!("{home}/.local/state/{name}");
        let sock_dir = format!("{state}/sock");
        let unit_dir = format!("{home}/.config/systemd/user");
        Paths {
            bin: format!("{dir}/{name}"),
            socket: format!("{sock_dir}/serve.sock"),
            pid: format!("{state}/serve.pid"),
            log: format!("{state}/serve.log"),
            unit: format!("{unit_dir}/{name}.service"),
            unit_name: format!("{name}.service"),
            home: home.to_string(),
            agent_dir: format!("{home}/Library/LaunchAgents"),
            agent: format!("{home}/Library/LaunchAgents/{}.plist", label(name)),
            label: label(name),
            dir,
            state,
            sock_dir,
            unit_dir,
        }
    }
}

fn valid_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn checked_name(contract: &dyn ServeContract, step: Step) -> Result<String, Failure> {
    let name = contract.name();
    if !valid_name(name) {
        return Err(Failure::new(
            step,
            Kind::Failed,
            format!("`{name}` cannot be a program's name there"),
        ));
    }
    for (k, v) in contract.env() {
        let key_ok = k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !key_ok || v.contains(['\n', '\r', '\0']) {
            return Err(Failure::new(
                step,
                Kind::Failed,
                format!("`{k}` cannot be set in the program's environment"),
            ));
        }
    }
    Ok(name.to_string())
}

fn checked_store(store: &str, step: Step) -> Result<String, Failure> {
    let s = store.trim_matches('/');
    let ok = !store.starts_with('/')
        && !s.is_empty()
        && s.split('/').all(|c| !c.is_empty() && c != "." && c != "..");
    if !ok {
        return Err(Failure::new(
            step,
            Kind::Failed,
            format!("`{store}` cannot be deleted as the program's store"),
        ));
    }
    Ok(s.to_string())
}

/// `env K=V ... <bin> args...`, or `<bin> args...` without environment.
fn program(contract: &dyn ServeContract, p: &Paths, args: Vec<String>) -> Vec<String> {
    let env = contract.env();
    let mut words = Vec::new();
    if !env.is_empty() {
        words.push("env".to_string());
        words.extend(env.into_iter().map(|(k, v)| format!("{k}={v}")));
    }
    words.push(p.bin.clone());
    words.extend(args);
    words
}

/// One systemd unit word: double quotes, with `\`, `"`, `$` and `%` escaped.
fn unit_quote(word: &str) -> String {
    let mut out = String::from("\"");
    for c in word.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("$$"),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn unit_text(contract: &dyn ServeContract, p: &Paths) -> String {
    let mut exec = vec![p.bin.clone()];
    exec.extend(contract.serve_args(&p.socket));
    let mut text =
        format!(
        "# Written by the app that set this computer up. Removing the app's computer removes it.\n\
         [Unit]\nDescription={} on a Unix socket\n\n[Service]\nExecStart={}\n",
        contract.name(),
        exec.iter().map(|w| unit_quote(w)).collect::<Vec<_>>().join(" ")
    );
    for (k, v) in contract.env() {
        text.push_str(&format!(
            "Environment={}\n",
            unit_quote(&format!("{k}={v}"))
        ));
    }
    text.push_str("Restart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=default.target\n");
    text
}

/// The launchd label of the program named `name` on a Mac.
fn label(name: &str) -> String {
    format!("dev.aiark.{name}")
}

/// A launchd agent that serves in the login session of the person at the Mac's screen: it can
/// reach the window server, so the Computer there can see and use apps. It restarts if it
/// stops, and its output goes to the same log as the program started from SSH.
fn agent_text(contract: &dyn ServeContract, p: &Paths) -> String {
    let mut words = program(contract, p, contract.serve_args(&p.socket));
    if words.first().is_some_and(|w| w == "env") {
        words[0] = "/usr/bin/env".into();
    }
    let strings = words
        .iter()
        .map(|w| format!("    <string>{}</string>\n", xml_escape(w)))
        .collect::<String>();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <!-- Written by the app that set this computer up. Removing the app's computer removes it. -->\n\
         <plist version=\"1.0\">\n<dict>\n\
         \x20 <key>Label</key>\n  <string>{label}</string>\n\
         \x20 <key>ProgramArguments</key>\n  <array>\n{strings}  </array>\n\
         \x20 <key>WorkingDirectory</key>\n  <string>{home}</string>\n\
         \x20 <key>RunAtLoad</key>\n  <true/>\n\
         \x20 <key>KeepAlive</key>\n  <dict>\n    <key>SuccessfulExit</key>\n    <false/>\n  </dict>\n\
         \x20 <key>ProcessType</key>\n  <string>Interactive</string>\n\
         \x20 <key>StandardOutPath</key>\n  <string>{log}</string>\n\
         \x20 <key>StandardErrorPath</key>\n  <string>{log}</string>\n\
         </dict>\n</plist>\n",
        label = xml_escape(&p.label),
        home = xml_escape(&p.home),
        log = xml_escape(&p.log),
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `glibc 2.36` from `getconf GNU_LIBC_VERSION` or the first line of `ldd --version`.
fn libc_of(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let low = raw.to_ascii_lowercase();
    if low.contains("musl") {
        return Some("musl".into());
    }
    if !(low.contains("glibc") || low.contains("gnu libc") || low.starts_with("ldd")) {
        return None;
    }
    let v = raw.split_whitespace().last()?;
    v.starts_with(|c: char| c.is_ascii_digit())
        .then(|| format!("glibc {v}"))
}

fn os_of(kernel: &str) -> Option<&'static str> {
    match kernel {
        "Linux" => Some("linux"),
        "Darwin" => Some("macos"),
        _ => None,
    }
}

fn arch_of(machine: &str) -> Option<&'static str> {
    match machine {
        "x86_64" | "amd64" => Some("x86_64"),
        "aarch64" | "arm64" => Some("aarch64"),
        _ => None,
    }
}

/// The Look step's output, read, and whether ARK has a build for the system. `version` comes
/// from the lines after `version-follows`.
fn read_facts(contract: &dyn ServeContract, home: &str, stdout: &str) -> (Facts, bool) {
    let (head, version_out) = match stdout.split_once("\nversion-follows\n") {
        Some((h, v)) => (h, Some(v)),
        None => (
            stdout.strip_suffix("version-follows\n").unwrap_or(stdout),
            None,
        ),
    };
    let mut f = Facts {
        home: home.to_string(),
        user: String::new(),
        system: String::new(),
        os: String::new(),
        arch: String::new(),
        libc: None,
        free_kib: None,
        installed: false,
        version: None,
        sha256: None,
        systemd: false,
        linger: None,
        forwarding: None,
        gui: false,
    };
    let mut fwd_seen = false;
    let mut fwd_refused = false;
    for line in head.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        match k {
            "user" => f.user = v.to_string(),
            "uname" => f.system = v.to_string(),
            "libc" => f.libc = libc_of(v),
            "disk" => f.free_kib = v.parse().ok(),
            "systemd" => f.systemd = v == "yes",
            "gui" => f.gui = v == "yes",
            "Linger" | "linger" => {
                f.linger = match v {
                    "yes" => Some(true),
                    "no" => Some(false),
                    _ => None,
                }
            }
            "installed" => f.installed = v == "yes",
            "sha256" => {
                f.sha256 = v
                    .split_whitespace()
                    .next()
                    .filter(|h| h.len() == 64)
                    .map(str::to_ascii_lowercase)
            }
            "sshd" => {
                fwd_seen = true;
                let mut it = v.split_whitespace();
                match (it.next(), it.next()) {
                    (Some("allowstreamlocalforwarding"), Some("no" | "remote")) => {
                        fwd_refused = true
                    }
                    (Some("disableforwarding"), Some("yes")) => fwd_refused = true,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if fwd_seen {
        f.forwarding = Some(!fwd_refused);
    }
    if f.installed {
        f.version = version_out.and_then(|v| contract.version_of(v));
    }
    let mut words = f.system.split_whitespace();
    let (kernel, machine) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (os, arch) = (os_of(kernel), arch_of(machine));
    f.os = os.unwrap_or(kernel).to_string();
    f.arch = arch.unwrap_or(machine).to_string();
    let supported = matches!(
        (os, arch),
        (Some("linux"), Some(_)) | (Some("macos"), Some("aarch64"))
    );
    (f, supported)
}

async fn sha256_file(path: &std::path::Path) -> std::io::Result<String> {
    let mut f = tokio::fs::File::open(path).await?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

const LOOK: &str = "b=$1; shift
echo \"user=$(id -un)\"
echo \"uname=$(uname -sm)\"
g=$(getconf GNU_LIBC_VERSION 2>/dev/null)
[ -n \"$g\" ] || g=$(ldd --version 2>&1 | head -n 1)
echo \"libc=$g\"
echo \"disk=$(df -Pk \"$HOME\" 2>/dev/null | awk 'NR==2 {print $4}')\"
if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then echo systemd=yes; fi
if [ \"$(uname)\" = Darwin ] && launchctl print \"gui/$(id -u)\" >/dev/null 2>&1; then echo gui=yes; fi
u=$(id -un)
if [ -e \"/var/lib/systemd/linger/$u\" ]; then echo linger=yes
elif command -v loginctl >/dev/null 2>&1; then loginctl show-user \"$u\" -p Linger 2>/dev/null; fi
for s in /usr/sbin/sshd /usr/local/sbin/sshd; do
  if [ -x \"$s\" ]; then \"$s\" -T 2>/dev/null | grep -Ei '^(allowstreamlocalforwarding|disableforwarding) ' | sed 's/^/sshd=/'; break; fi
done
if [ -x \"$b\" ] && { [ ! -L \"$b\" ] || [ \"$b\" -ef \"$b.good\" ]; }; then
  echo installed=yes
  if command -v sha256sum >/dev/null 2>&1; then echo \"sha256=$(sha256sum \"$b\")\"
  elif command -v shasum >/dev/null 2>&1; then echo \"sha256=$(shasum -a 256 \"$b\")\"; fi
  echo version-follows
  \"$@\" 2>/dev/null
fi
exit 0";

/// Puts the program there and runs it, in one script that finishes on that computer even when
/// ssh drops. Each build is kept as `builds/<sha256>`; the link `<name>` says which one runs and
/// `<name>.good` the last that proved itself: it answered and the same process still answered
/// 5 s later. Nothing changes until there is room and the new program has said its version
/// there, and every change is one rename, so after a reboot any run starts from the top. Its last
/// line is `result=` and one of `swapped`, `mismatch`, `full`, `unfit` (it does not run there; in
/// these three nothing changed), `busy`, `starting` (alive and silent: left alone, as it may be
/// converting data), `stuck` (the one running did not stop: it was told to and nothing else
/// is tried), `restored` (it ended; the good one runs again), `old-down` (the good one is
/// back but does not answer yet) or `down` (nothing runs).
///
/// Data: a program refuses a store whose immutable-record version it does not know, so when the
/// good one ends too, the new one is put back in place and started.
const SWAP: &str = concat!(
    r#"d=$1; n=$2; want=$3; size=$4; state=$5; socks=$6; sock=$7; wait=$8; start=$9; text=${10}; limit=${11}; how=${12}; who=${13}; probe=${14}
shift 14
mkdir -p "$d/builds" "$state" "$socks" && chmod 700 "$d" "$state" "$socks" || exit 1
q="$d/.$n.lock"
"#,
    lock!(),
    "\n",
    alive!(),
    r#"
b="$d/$n"; t="$d/.$n.new.$$"
trap 'rm -f "$t" "$q/$$"; rmdir "$q" 2>/dev/null' EXIT
prune() { for f in "$d/builds"/* "$d/.$n.new."*; do [ "$f" -ef "$b" ] || [ "$f" -ef "$b.good" ] || [ "$f" -ef "$b.run" ] || rm -f "$f"; done; }
prune
free=$(df -Pk "$d" 2>/dev/null | awk 'NR==2 {print $4}')
[ -z "$free" ] || [ "$free" -ge $((size / 512 + 1)) ] || { cat >/dev/null; say full; }
hash_of() { h=$(sha256sum "$1" 2>/dev/null || shasum -a 256 "$1"); echo "${h%% *}"; }
cat > "$t" || say full
[ $(wc -c < "$t") -eq "$size" ] || say mismatch
[ "$(hash_of "$t")" = "$want" ] || say mismatch
chmod 755 "$t" || exit 1
trap '' HUP PIPE
sh -c "$probe" sh "$t" >/dev/null </dev/null & p=$!
i=0; while kill -0 $p 2>/dev/null; do [ $i -lt 300 ] || { kill -9 $p; say unfit; }; sleep 0.1; i=$((i+1)); done
wait $p || say unfit
pid() { p=$(sh -c "$how" sh "$who" 2>/dev/null); [ "$p" = 0 ] || echo "$p"; }
live() { p=$(pid); [ -n "$p" ] && alive "$p"; }
answers() { case $(sh -c "$wait" sh "$sock" "$1" "$how" "$who") in up*) return 0;; *slow) return 3;; esac; return 1; }
point() { ln -sf "$1" "$d/.$n.link" && mv -f "$d/.$n.link" "$2" && sync || exit 1; }
# A plain file from an older install is the good one.
if [ -f "$b" ] && [ ! -L "$b" ]; then
  o=builds/$(hash_of "$b")
  [ "$b" -ef "$d/$o" ] || ln -f "$b" "$d/$o" || exit 1
  point "$o" "$b.good"; point "$o" "$b"
fi
new=builds/$want; was=$(readlink "$b"); good=$(readlink "$b.good")
sync
mv -f "$t" "$d/$new" || exit 1
# A run cut short may have left the socket hidden, or one that answered late unmarked.
[ -e "$sock" ] || mv -f "$sock~" "$sock" 2>/dev/null
[ "$was" = "$new" ] || [ "$was" = "$good" ] || { [ -n "$good" ] && [ "$(readlink "$b.run")" != "$was" ]; } || ! live || ! answers 0 || { point "$was" "$b.good"; good=$was; }
[ "$was" = "$new" ] && live && ! answers 0 && say starting
# `<name>.run` names what was last started: only that may become good by answering, unless there
# is no good one to go back to.
# Runs build $1: 0 proved, 1 it ended or did not start, 3 alive and silent.
up() {
  u=$1; shift
  [ "$(readlink "$b")" = "$u" ] || [ "$(readlink "$b.run")" != "$u" ] || rm -f "$b.run"
  point "$u" "$b"
  # An old socket must not answer for this start; it is put back if nothing was started.
  command -v curl >/dev/null 2>&1 || mv -f "$sock" "$sock~" 2>/dev/null
  why=$(trap - HUP PIPE; printf %s "$text" | sh -c "$start" sh "$@" 2>&1) || {
    e=$?; mv -f "$sock~" "$sock" 2>/dev/null; [ $e != 75 ] || { point "$was" "$b"; say stuck; }; return 1; }
  rm -f "$sock~"; point "$u" "$b.run"
  answers "$limit" || return
  o=$(pid); sleep 5
  [ "$(pid)" = "$o" ] && live || return 1
  answers 0
}
run_new() {
  up "$new" "$@"
  case $? in 3) say starting;; 1) return 1;; esac
  point "$new" "$b.good"
  prune; rm -f "$b.previous"
  say swapped
}
run_new "$@"
# In a subshell: with ssh gone, a failed write must not stay buffered in this shell.
(echo "$why" >&2)
[ -n "$good" ] && [ "$good" != "$new" ] || say down
for i in 1 2 3; do
  up "$good" "$@"; case $? in 0) say restored;; 3) say old-down;; esac
  sleep 1
done
run_new "$@"
say down"#
);

/// The script that runs the service there, its arguments, its input, and whether systemd runs it.
fn service(
    contract: &dyn ServeContract,
    p: &Paths,
    facts: &Facts,
    restart: bool,
) -> (&'static str, Vec<String>, String, bool, [String; 2]) {
    let flag = if restart { "1" } else { "0" }.to_string();
    if facts.os == "macos" && facts.gui {
        let args = [
            &p.agent_dir,
            &p.agent,
            &p.label,
            &flag,
            &p.pid,
            &p.bin,
            &p.socket,
        ];
        let args = args.into_iter().cloned().collect();
        let pid = [LAUNCHD_PID.to_string(), p.label.clone()];
        (LAUNCHD, args, agent_text(contract, p), false, pid)
    } else if facts.systemd {
        let args = [&p.unit_dir, &p.unit, &p.unit_name, &flag];
        let args = args.into_iter().cloned().collect();
        let pid = [SYSTEMD_PID.to_string(), p.unit_name.clone()];
        (UNIT, args, unit_text(contract, p), true, pid)
    } else {
        let mut args = vec![
            p.pid.clone(),
            p.log.clone(),
            flag,
            p.bin.clone(),
            p.socket.clone(),
        ];
        args.extend(program(contract, p, contract.serve_args(&p.socket)));
        let pid = [BACKGROUND_PID.to_string(), p.pid.clone()];
        (BACKGROUND, args, String::new(), false, pid)
    }
}

const UNIT: &str = "set -e
dir=$1; f=$2; u=$3; r=$4
mkdir -p \"$dir\"
t=\"$f.new\"
cat > \"$t\"
if [ -f \"$f\" ] && cmp -s \"$t\" \"$f\"; then rm -f \"$t\"; else mv -f \"$t\" \"$f\"; r=1; systemctl --user daemon-reload; fi
systemctl --user enable \"$u\" >/dev/null 2>&1 || true
if [ \"$r\" = 1 ]; then systemctl --user reset-failed \"$u\" >/dev/null 2>&1 || true; systemctl --user restart \"$u\"; echo restarted
elif systemctl --user is-active --quiet \"$u\"; then echo running
else systemctl --user start \"$u\"; echo restarted; fi";

const BACKGROUND: &str = concat!(
    "pf=$1; log=$2; r=$3; b=$4; sock=$5; shift 5\n",
    alive!(),
    "\no=$(cat \"$pf\" 2>/dev/null || true)
if [ -n \"$o\" ] && alive \"$o\"; then
  if [ \"$r\" != 1 ]; then echo running; exit 0; fi
  kill \"$o\"
  i=0; while alive \"$o\" && [ $i -lt 90 ]; do sleep 1; i=$((i+1)); done
  ! alive \"$o\" || { echo \"the one running did not stop; nothing was started\" >&2; exit 75; }
fi
cd \"$HOME\"
if command -v setsid >/dev/null 2>&1; then
  setsid nohup \"$@\" >> \"$log\" 2>&1 < /dev/null &
else
  nohup \"$@\" >> \"$log\" 2>&1 < /dev/null &
fi
echo $! > \"$pf\" || { kill $!; exit 1; }
echo restarted"
);

const LAUNCHD: &str = concat!(
    alive!(),
    "\nset -e
dir=$1; f=$2; label=$3; r=$4; pf=$5; b=$6; sock=$7
mkdir -p \"$dir\"
t=\"$f.new\"
cat > \"$t\"
if [ -f \"$f\" ] && cmp -s \"$t\" \"$f\"; then rm -f \"$t\"; else mv -f \"$t\" \"$f\"; r=1; fi
o=$(cat \"$pf\" 2>/dev/null || true)
if [ -n \"$o\" ] && alive \"$o\"; then
  kill \"$o\"; r=1
  i=0; while alive \"$o\" && [ $i -lt 90 ]; do sleep 1; i=$((i+1)); done
  ! alive \"$o\" || { echo \"the one running did not stop; nothing was started\" >&2; exit 75; }
fi
rm -f \"$pf\"
d=\"gui/$(id -u)\"
if launchctl print \"$d/$label\" >/dev/null 2>&1; then
  if [ \"$r\" != 1 ]; then echo running; exit 0; fi
  launchctl bootout \"$d/$label\" >/dev/null 2>&1 || true
  i=0; while launchctl print \"$d/$label\" >/dev/null 2>&1 && [ $i -lt 90 ]; do sleep 1; i=$((i+1)); done
  ! launchctl print \"$d/$label\" >/dev/null 2>&1 || { echo \"the one running did not stop; nothing was started\" >&2; exit 75; }
fi
launchctl bootstrap \"$d\" \"$f\"
echo restarted"
);

/// How long a program that is still alive may take to answer: a first start may convert a big store.
const START_LIMIT: &str = "300";

/// Waits for the socket to answer while the program lives: `up <mode>`, `down gone` once its
/// process ended (or none showed up in 10 s), `down slow` at the limit. `$3` prints its process id.
const WAIT: &str = r#"s=$1; limit=$2; how=$3; who=$4; pid=; t0=$(date +%s)
mode() { if [ "$(uname)" = Darwin ]; then stat -f %Lp "$s"; else stat -c %a "$s"; fi 2>/dev/null; }
while :; do
  if [ -S "$s" ] && { ! command -v curl >/dev/null 2>&1 || curl -sf -o /dev/null --max-time 2 --unix-socket "$s" http://localhost/health; }; then echo "up $(mode)"; exit 0; fi
  t=$(($(date +%s) - t0))
  [ -n "$pid" ] || { pid=$(sh -c "$how" sh "$who" 2>/dev/null); [ "$pid" != 0 ] || pid=; }
  if [ -n "$pid" ]; then kill -0 "$pid" 2>/dev/null || break; elif [ $t -ge 10 ]; then break; fi
  [ $t -lt "$limit" ] || { echo "down slow"; exit 0; }
  sleep 0.2
done
echo "down gone""#;

const SYSTEMD_PID: &str = r#"systemctl --user show -p MainPID --value "$1""#;
const LAUNCHD_PID: &str = r#"launchctl print "gui/$(id -u)/$1" 2>/dev/null | sed -n 's/^[[:space:]]*pid = //p' | head -n 1"#;
const BACKGROUND_PID: &str = r#"cat "$1""#;

impl Session {
    /// Step 1: one command over a new connection (`true`). An unknown host key or a missing
    /// passphrase comes back as [`Kind::NeedsTerminal`] with the command to run once.
    pub async fn connect(&self) -> Result<KnownHost, Failure> {
        let step = Step::Connect;
        let Some(host) = self.ssh().resolve(self.target()).await else {
            return Err(Failure::new(
                step,
                Kind::Failed,
                format!("ssh could not read its settings for {}", self.name()),
            ));
        };
        let ran = self
            .run_words(step, &["true"], Input::None, secs(45))
            .await?;
        if !ran.ok() {
            return Err(Failure::new(
                step,
                Kind::Unreachable,
                format!("Could not reach {}: {}", self.name(), ran.last_line()),
            ));
        }
        Ok(host)
    }

    /// Step 2: what the computer is. Refuses a system ARK has no build for, and an `sshd`
    /// known to refuse socket forwarding.
    pub async fn look(&self, contract: &dyn ServeContract) -> Result<Facts, Failure> {
        let step = Step::Look;
        let name = checked_name(contract, step)?;
        let home = self.home(step).await?.to_string();
        let p = Paths::new(&home, &name);
        let mut args = vec![p.bin.clone()];
        args.extend(program(contract, &p, contract.version_args()));
        let ran = self
            .script(step, LOOK, &args, Input::None, secs(60))
            .await?;
        let (facts, supported) = read_facts(contract, &home, &ran.stdout);
        if facts.system.is_empty() {
            return Err(Failure::new(
                step,
                Kind::Failed,
                format!("Could not look at {}: {}", self.name(), ran.last_line()),
            ));
        }
        if !supported {
            return Err(Failure::new(
                step,
                Kind::Unsupported,
                format!(
                    "{} runs {}; ARK runs on Linux x86_64 and arm64, and macOS arm64",
                    self.name(),
                    facts.system
                ),
            ));
        }
        if facts.forwarding == Some(false) {
            return Err(Failure::new(
                step,
                Kind::ForwardingRefused,
                format!("{} does not allow forwarding (sshd_config)", self.name()),
            ));
        }
        Ok(facts)
    }

    /// Step 3: check the build's SHA-256 here, then send it over the connection and put it
    /// in place, keeping the one before. Nothing is sent when the hash differs. Skipped when
    /// the program there already has this hash (or, without `sha256sum` there, this version).
    /// True when it sent the build.
    pub async fn install(
        &self,
        contract: &dyn ServeContract,
        facts: &Facts,
        build: &Build,
    ) -> Result<bool, Failure> {
        let step = Step::Install;
        let name = checked_name(contract, step)?;
        let got = sha256_file(&build.path).await.map_err(|e| {
            Failure::new(
                step,
                Kind::Failed,
                format!("Could not read the build {}: {e}", build.path.display()),
            )
        })?;
        let want = build.sha256.trim().to_ascii_lowercase();
        if got != want {
            return Err(Failure::new(
                step,
                Kind::BuildMismatch,
                "The build did not match; nothing was installed",
            ));
        }
        let same = match &facts.sha256 {
            Some(h) => *h == want,
            None => facts.installed && facts.version.as_deref() == Some(build.version.as_str()),
        };
        if same {
            return Ok(false);
        }
        let p = Paths::new(&facts.home, &name);
        self.socket_fits(&p)?;
        let size = std::fs::metadata(&build.path).map(|m| m.len()).unwrap_or(0);
        let (start, start_args, text, systemd, [how, who]) = service(contract, &p, facts, true);
        let size = size.to_string();
        let probe: Vec<String> = program(contract, &p, contract.version_args())
            .iter()
            .map(|w| match w == &p.bin {
                true => "\"$1\"".to_string(),
                false => format!("'{}'", w.replace('\'', r"'\''")),
            })
            .collect();
        let probe = format!("exec {}", probe.join(" "));
        let mut args: Vec<&str> = vec![
            &p.dir,
            &name,
            &want,
            &size,
            &p.state,
            &p.sock_dir,
            &p.socket,
            WAIT,
            start,
            &text,
            START_LIMIT,
            &how,
            &who,
            &probe,
        ];
        args.extend(start_args.iter().map(String::as_str));
        let ran = self
            .script(
                step,
                &with_verb(contract, SWAP),
                &args,
                Input::File(&build.path),
                secs(1200),
            )
            .await?;
        let result = ran.stdout.lines().last().unwrap_or("").trim();
        let there = self.name();
        let stop = |step, kind, words: String| Err(Failure::new(step, kind, words));
        match result {
            "result=swapped" => {}
            "result=mismatch" => {
                let words =
                    format!("The copy that reached {there} did not match; nothing was installed");
                return stop(step, Kind::BuildMismatch, words);
            }
            "result=busy" => {
                let words = format!("{there} is already being set up; try again in a minute");
                return stop(step, Kind::Failed, words);
            }
            "result=stuck" => {
                let words = format!(
                    "The program running on {there} did not stop; the new one was not started"
                );
                return stop(Step::Start, Kind::NotStarted, words);
            }
            "result=full" => {
                let words = format!("{there} has too little free space; nothing was changed");
                return stop(step, Kind::Failed, words);
            }
            "result=unfit" => {
                let words = format!("The new version does not run on {there}; nothing was changed");
                return stop(step, Kind::Failed, words);
            }
            "result=starting" => {
                let words = format!(
                    "The new version is on {there} and still starting; it was left to finish"
                );
                return stop(Step::Start, Kind::NotStarted, words);
            }
            "result=restored" => {
                let words = format!(
                    "The new version on {there} did not start; the one that was there runs again"
                );
                return stop(Step::Start, Kind::NotStarted, words);
            }
            "result=old-down" | "result=down" => {
                let words = if result == "result=down" {
                    format!("The program is on {there} but did not start")
                } else {
                    format!("The new version on {there} did not start; the one that was there is back and has not answered yet")
                };
                let mut f = Failure::new(Step::Start, Kind::NotStarted, words);
                f.log = self.service_log(&p, systemd).await;
                return Err(f);
            }
            _ => {
                // The shell's own words hold the person's paths: details, not the message.
                let words = format!("Could not install on {there}");
                let mut f = Failure::new(step, Kind::Failed, words);
                f.log = vec![ran.last_line()];
                return Err(f);
            }
        }
        let ran = self
            .run_words(
                step,
                &program(contract, &p, contract.version_args()),
                Input::None,
                secs(30),
            )
            .await?;
        let version = contract.version_of(&ran.stdout);
        // An empty `build.version`: any version, as long as the program runs there and says one.
        let fits = match build.version.as_str() {
            "" => version.is_some(),
            want => version.as_deref() == Some(want),
        };
        if !fits {
            return Err(Failure::new(
                step,
                Kind::Failed,
                format!(
                    "The program on {} says it is {}, not {}",
                    self.name(),
                    version.as_deref().unwrap_or("no version"),
                    build.version
                ),
            ));
        }
        Ok(true)
    }

    /// Step 4: serve on the socket, as a `systemd --user` service with lingering on when it
    /// can, else in the background with a pid file. `restart` starts it again (a new build).
    /// Waits until the socket answers; on failure, returns the service's last log lines.
    pub async fn start(
        &self,
        contract: &dyn ServeContract,
        facts: &Facts,
        restart: bool,
    ) -> Result<Started, Failure> {
        let step = Step::Start;
        let name = checked_name(contract, step)?;
        let p = Paths::new(&facts.home, &name);
        self.socket_fits(&p)?;
        let ran = self
            .script(
                step,
                "mkdir -p \"$1\" \"$2\" && chmod 700 \"$1\" \"$2\"",
                &[&p.state, &p.sock_dir],
                Input::None,
                secs(30),
            )
            .await?;
        if !ran.ok() {
            return Err(self.failed(step, "Could not start on", &ran));
        }
        let screen = facts.os == "macos" && facts.gui;
        let (script, mut args, text, systemd, [how, who]) = service(contract, &p, facts, restart);
        args.insert(0, format!("{}/.{name}.lock", p.dir));
        let script = format!("q=$1; shift\n{}\n{script}", lock!());
        let script = with_verb(contract, &script);
        let ran = self
            .script(
                step,
                &script,
                &args,
                Input::Bytes(text.as_bytes()),
                secs(150),
            )
            .await?;
        if !ran.ok() {
            let mut f = self.failed(step, "Could not start on", &ran);
            f.kind = Kind::NotStarted;
            f.log = self.service_log(&p, systemd).await;
            return Err(f);
        }
        if ran.stdout.lines().any(|l| l.trim() == "result=busy") {
            let words = format!("{} is being set up; try again in a minute", self.name());
            return Err(Failure::new(step, Kind::Failed, words));
        }
        let restarted = ran.stdout.lines().any(|l| l.trim() == "restarted");

        let ran = self
            .script(
                step,
                WAIT,
                &[p.socket.as_str(), START_LIMIT, &how, &who],
                Input::None,
                secs(360),
            )
            .await?;
        let answer = ran.stdout.lines().last().unwrap_or("").trim().to_string();
        let Some(mode) = answer.strip_prefix("up") else {
            let mut f = Failure::new(
                step,
                Kind::NotStarted,
                format!("The service on {} did not start", self.name()),
            );
            f.log = self.service_log(&p, systemd).await;
            return Err(f);
        };
        let mode = mode.trim();
        if !mode.is_empty() && mode != "600" {
            return Err(Failure::new(
                step,
                Kind::Failed,
                format!(
                    "The service on {} left its socket open to others (mode {mode})",
                    self.name()
                ),
            ));
        }

        let mut linger = facts.linger == Some(true);
        if systemd && !linger {
            let ran = self
                .script(
                    step,
                    "loginctl enable-linger \"$1\" >/dev/null 2>&1; loginctl show-user \"$1\" -p Linger 2>/dev/null",
                    &[&facts.user],
                    Input::None,
                    secs(30),
                )
                .await?;
            linger = ran.stdout.lines().any(|l| l.trim() == "Linger=yes");
        }
        let linger_terminal = (systemd && !linger).then(|| {
            self.terminal_run(&["sudo", "loginctl", "enable-linger", facts.user.as_str()])
        });
        Ok(Started {
            socket: p.socket,
            systemd,
            linger,
            linger_terminal,
            restarted,
            screen,
        })
    }

    /// Step 5: a new token named `token` (the computer's name), made by the program there.
    /// A token with that name is revoked first, so pairing again replaces it.
    pub async fn pair(&self, contract: &dyn ServeContract, token: &str) -> Result<Secret, Failure> {
        let step = Step::Pair;
        let name = checked_name(contract, step)?;
        if token.trim().is_empty() || token.chars().any(char::is_control) {
            return Err(Failure::new(
                step,
                Kind::Failed,
                "A token needs a name without line breaks",
            ));
        }
        let home = self.home(step).await?.to_string();
        let p = Paths::new(&home, &name);
        self.run_words(
            step,
            &program(contract, &p, contract.revoke_args(token)),
            Input::None,
            secs(30),
        )
        .await?;
        let ran = self
            .run_words(
                step,
                &program(contract, &p, contract.token_args(token)),
                Input::None,
                secs(30),
            )
            .await?;
        if !ran.ok() {
            return Err(Failure::new(
                step,
                Kind::Failed,
                format!("Could not pair with {}: {}", self.name(), ran.last_line()),
            ));
        }
        match contract.token_of(&ran.stdout) {
            Some(t) if !t.is_empty() => Ok(Secret::new(t)),
            _ => Err(Failure::new(
                step,
                Kind::Failed,
                format!("{} did not answer with a token", self.name()),
            )),
        }
    }

    fn socket_fits(&self, p: &Paths) -> Result<(), Failure> {
        if p.socket.len() <= SOCKET_MAX && !p.socket.contains(':') {
            return Ok(());
        }
        Err(Failure::new(
            Step::Start,
            Kind::Failed,
            format!(
                "The home folder on {} is too long for a socket: {}",
                self.name(),
                p.socket
            ),
        ))
    }

    fn failed(&self, step: Step, what: &str, ran: &crate::ssh::Ran) -> Failure {
        Failure::new(
            step,
            Kind::Failed,
            format!("{what} {}: {}", self.name(), ran.last_line()),
        )
    }

    /// The service's last 20 log lines, best effort.
    async fn service_log(&self, p: &Paths, systemd: bool) -> Vec<String> {
        let ran = if systemd {
            self.script(
                Step::Start,
                "journalctl --user -u \"$1\" -n 20 --no-pager 2>/dev/null || systemctl --user status \"$1\" --no-pager 2>&1 | tail -n 20",
                &[&p.unit_name],
                Input::None,
                secs(30),
            )
            .await
        } else {
            self.script(
                Step::Start,
                "tail -n 20 \"$1\" 2>/dev/null",
                &[&p.log],
                Input::None,
                secs(30),
            )
            .await
        };
        ran.map(|r| r.stdout.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }
}

/// The real swap and systemd scripts in a temporary home, with a fake `systemctl` and wait.
#[cfg(all(test, unix))]
mod swap_tests {
    use super::*;
    use std::io::Write as _;
    use std::process::{Child, Command, Stdio};

    /// A stand-in serves until it is stopped. Second line of defence: it also ends when its folder
    /// or the test run is gone (a killed run drops no guard). `scripts/test-leftovers.sh` turns that
    /// off, to see what the guard alone leaves.
    macro_rules! serves {
        () => {
            "while [ \"$ARK_KEEP_STANDINS\" ] || { [ -d \"${0%/*}\" ] && kill -0 ${ARK_TEST_RUN:-$$} 2>/dev/null; }; do sleep 1; done\n"
        };
    }

    /// A test's own folder. When the test ends, also by a panic, every process started from it is
    /// stopped, before the folder goes.
    struct Home(tempfile::TempDir);

    impl Home {
        fn new() -> Home {
            Home(tempfile::tempdir().unwrap())
        }
        fn path(&self) -> &std::path::Path {
            self.0.path()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            // Until none is left, as a script still running may start one more. Nothing here may
            // panic: inside a panic that would abort the run.
            let kill = "for _ in 1 2 3 4 5 6 7 8 9 10; do p=$(ps -axo pid=,command= | grep -F \"$1/\" | grep -v grep | awk '{print $1}'); [ -n \"$p\" ] || exit 0; kill -9 $p; sleep 0.1; done";
            let _ = Command::new("sh")
                .args(["-c", kill, "sh"])
                .arg(self.path())
                .output();
        }
    }

    const OLD: &str = concat!(
        "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\necho old > \"$SOCK\"\n",
        serves!(),
        "# old\n"
    );
    const NEW: &str = concat!(
        "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\necho new > \"$SOCK\"\n",
        serves!(),
        "# new\n"
    );
    const DIES: &str = "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nexit 0\n";

    /// Writes `text` from a child, so no test thread holds a file that another one runs.
    fn sh(script: &str, arg: &str, text: &str) -> String {
        let mut child = Command::new("sh")
            .args(["-c", script, "sh", arg])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }

    /// Stops the script dead after its `$CUT`th change of a file, as a reboot would.
    /// `sync` writes the whole computer's disk: many tests at once would wait on it.
    const CUT: &str = "k=0; step() { k=$((k+1)); [ $k != \"$CUT\" ] || kill -9 $$; }\n\
        mv() { command mv \"$@\"; r=$?; step; return $r; }\n\
        ln() { command ln \"$@\"; r=$?; step; return $r; }\n\
        rm() { command rm \"$@\"; r=$?; step; return $r; }\n\
        sync() { :; }\n";

    struct There {
        home: Home,
        p: Paths,
        limit: &'static str,
        fail: &'static str,
        curl: bool,
        cut: u32,
        /// The waits of a start that answers, cut short.
        quick: bool,
    }

    impl There {
        fn new() -> There {
            let home = Home::new();
            let p = Paths::new(home.path().to_str().unwrap(), "x");
            let fake = home.path().join("systemctl");
            sh(
                "cat > \"$1\" && chmod 755 \"$1\"",
                fake.to_str().unwrap(),
                "#!/bin/sh\ncase $2 in\nrestart|start) n=$(($(cat \"$HOME/n\" 2>/dev/null || echo 0)+1)); echo $n > \"$HOME/n\"\ncase \" $FAIL \" in *\" $n! \"*) exit 75;; *\" $n \"*) exit 1;; esac\nsleep \"${SLOW:-0}\"; kill $(cat \"$HOME/pid\" 2>/dev/null) 2>/dev/null\n[ \"$CURL\" = false ] || rm -f \"$SOCK\"\n\"$HOME/.local/share/x/x\" serve \"$SOCK\" >/dev/null 2>&1 & echo $! > \"$HOME/pid\";;\nshow) cat \"$HOME/pid\" 2>/dev/null;;\nesac\n",
            );
            let curl = home.path().join("curl");
            sh(
                "cat > \"$1\" && chmod 755 \"$1\"",
                curl.to_str().unwrap(),
                "#!/bin/sh\nkill -0 $(cat \"$HOME/pid\") 2>/dev/null\n",
            );
            There {
                home,
                p,
                limit: "30",
                fail: "",
                curl: true,
                cut: 0,
                quick: false,
            }
        }

        /// The script, told to expect `build`; its input is left open.
        fn spawn(&self, build: &str, slow: &str) -> Child {
            let p = &self.p;
            let sum = sh(
                "if command -v sha256sum >/dev/null; then sha256sum; else shasum -a 256; fi",
                "",
                build,
            );
            let size = build.len().to_string();
            let path = std::env::var("PATH").unwrap();
            let mut wait = WAIT.replace("-S ", "-e ");
            let mut swap = SWAP.to_string();
            if !self.curl {
                wait = wait.replace("command -v curl", "false");
                swap = swap.replace("command -v curl", "false");
            }
            if self.quick {
                assert!(swap.contains("sleep 5\n"));
                swap = swap.replace("sleep 5\n", "sleep 1\n");
            }
            Command::new("sh")
                .args([
                    "-c",
                    &format!("{CUT}{swap}"),
                    "sh",
                    &p.dir,
                    "x",
                    &sum[..64],
                    &size,
                ])
                .args([&p.state, &p.sock_dir, &p.socket])
                // The real wait; the fake programs make a plain file for a socket.
                .args([&wait, UNIT, "[unit]\n"])
                .args([
                    self.limit,
                    SYSTEMD_PID,
                    &p.unit_name,
                    r#"exec "$1" --version"#,
                ])
                .env("FAIL", self.fail)
                .env("CURL", self.curl.to_string())
                .env("CUT", self.cut.to_string())
                .args([&p.unit_dir, &p.unit, &p.unit_name])
                .arg("1")
                .env("HOME", self.home.path())
                .env("PATH", format!("{}:{path}", self.home.path().display()))
                .env("SOCK", &p.socket)
                .env("SLOW", slow)
                .env("ARK_TEST_RUN", std::process::id().to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        }

        fn send(&self, build: &str, sent: &str, slow: &str) -> Child {
            let mut child = self.spawn(build, slow);
            let mut input = child.stdin.take().unwrap();
            input.write_all(sent.as_bytes()).unwrap();
            child
        }

        fn run(&self, build: &str) -> String {
            result(self.send(build, build, "0"))
        }

        fn bin(&self) -> String {
            std::fs::read_to_string(&self.p.bin).unwrap()
        }

        fn good(&self) -> Option<String> {
            std::fs::read_to_string(format!("{}.good", self.p.bin)).ok()
        }

        fn kept(&self) -> usize {
            let builds = format!("{}/builds", self.p.dir);
            std::fs::read_dir(builds).unwrap().count()
        }

        fn starts(&self) -> String {
            std::fs::read_to_string(self.home.path().join("n")).unwrap()
        }

        /// What a reboot leaves: no process, its number in the pid file maybe taken by another.
        fn reboot(&self) -> Child {
            let pid = self.home.path().join("pid");
            let script = "kill $(cat \"$1\" 2>/dev/null) 2>/dev/null || :";
            sh(script, pid.to_str().unwrap(), "");
            let other = Command::new("sleep").arg("60").spawn().unwrap();
            std::fs::write(pid, other.id().to_string()).unwrap();
            let _ = std::fs::remove_file(&self.p.socket);
            other
        }
        fn answers(&self) -> bool {
            std::path::Path::new(&self.p.socket).exists()
        }
    }

    fn result(child: Child) -> String {
        let out = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn a_first_install_then_a_good_build_leaves_only_the_new_one() {
        let there = There::new();
        assert_eq!(there.run(OLD), "result=swapped");
        assert_eq!((there.bin().as_str(), there.kept()), (OLD, 1));
        assert_eq!(there.run(NEW), "result=swapped");
        assert_eq!((there.bin().as_str(), there.kept()), (NEW, 1));
        assert_eq!(there.good().as_deref(), Some(NEW));
        assert!(!std::path::Path::new(&format!("{}/.x.lock", there.p.dir)).exists());
    }

    #[test]
    fn a_build_that_exits_at_once_brings_the_old_one_back() {
        let there = There::new();
        assert_eq!(there.run(DIES), "result=down");
        assert_eq!(there.run(OLD), "result=swapped");
        assert_eq!(there.run(DIES), "result=restored");
        assert_eq!(there.bin(), OLD);
        assert!(there.answers());
    }

    #[test]
    fn a_slow_first_start_is_waited_for() {
        const SLOW: &str = concat!(
            "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nsleep 2\n: > \"$SOCK\"\n",
            serves!()
        );
        let there = There::new();
        there.run(OLD);
        assert_eq!(there.run(SLOW), "result=swapped");
        assert_eq!(there.good().as_deref(), Some(SLOW));
    }

    /// Answers nothing: no socket of an earlier one is left to answer for it.
    const SILENT: &str = concat!(
        "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nrm -f \"$SOCK\"\n",
        serves!()
    );

    #[test]
    fn a_silent_program_is_left_alone_and_does_not_block_the_next_build() {
        let mut there = There::new();
        there.run(OLD);
        there.limit = "1";
        assert_eq!(there.run(SILENT), "result=starting");
        assert_eq!(there.run(SILENT), "result=starting");
        assert_eq!(there.starts().trim(), "2", "restarted while starting");
        assert_eq!(there.run(NEW), "result=swapped");
        assert_eq!(there.bin(), NEW);
    }

    #[test]
    fn a_pid_that_is_now_another_process_is_not_the_program() {
        let mut there = There::new();
        there.run(OLD);
        there.limit = "1";
        assert_eq!(there.run(SILENT), "result=starting");
        let mut other = there.reboot();
        assert_eq!(there.run(SILENT), "result=starting");
        assert_eq!(there.starts().trim(), "3");
        let _ = (other.kill(), other.wait());
    }

    #[test]
    fn a_new_one_that_converts_and_dies_once_stays() {
        const READS_V1: &str = concat!("#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n[ -f \"$SOCK.v2\" ] && exit 1\n: > \"$SOCK\"\n", serves!());
        const ONCE: &str = concat!("#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n: > \"$SOCK.v2\"\n[ -f \"$SOCK.once\" ] || { : > \"$SOCK.once\"; exit 1; }\n: > \"$SOCK\"\n", serves!());
        let there = There::new();
        there.run(READS_V1);
        assert_eq!(there.run(ONCE), "result=swapped");
        assert_eq!(there.bin(), ONCE);
        assert!(there.answers());
    }

    #[test]
    fn an_old_socket_does_not_answer_for_a_silent_program_without_curl() {
        let mut there = There::new();
        there.curl = false;
        there.run(OLD);
        there.limit = "1";
        let deaf = SILENT.replace("rm -f \"$SOCK\"\n", "");
        assert_eq!(there.run(&deaf), "result=starting");
    }

    #[test]
    fn one_that_answers_and_then_dies_is_not_kept() {
        const BRIEF: &str = "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n: > \"$SOCK\"\nsleep 2\n";
        let there = There::new();
        there.run(OLD);
        assert_eq!(there.run(BRIEF), "result=restored");
        assert_eq!(there.bin(), OLD);
    }

    #[test]
    fn one_that_cannot_run_there_changes_nothing() {
        let there = There::new();
        there.run(OLD);
        assert_eq!(there.run("#!/bin/sh\nexit 127\n"), "result=unfit");
        assert_eq!((there.bin().as_str(), there.kept()), (OLD, 1));
    }

    #[test]
    fn a_full_disk_changes_nothing() {
        let there = There::new();
        there.run(OLD);
        let df = there.home.path().join("df");
        sh(
            "cat > \"$1\" && chmod 755 \"$1\"",
            df.to_str().unwrap(),
            "#!/bin/sh\necho h\necho x 0 0 0\n",
        );
        assert_eq!(there.run(NEW), "result=full");
        assert_eq!((there.bin().as_str(), there.kept()), (OLD, 1));
    }

    /// After a cut between any two steps, a build that answered or the new one answers. `last` is
    /// more cuts than a run in `mode` changes files: `cell` fails when that is not so.
    fn table(mode: &str, last: u32) {
        let third = NEW.replace("new", "third");
        let bad = format!("{DIES}# another\n");
        for first in [NEW, DIES] {
            // Each cell is a computer of its own. 15 at a time: many more run out of processes.
            for from in (1..=last).step_by(5) {
                std::thread::scope(|all| {
                    for next in [first, third.as_str(), bad.as_str()] {
                        for cut in from..(from + 5).min(last + 1) {
                            all.spawn(move || cell(mode, first, next, cut, last));
                        }
                    }
                });
            }
        }
    }

    #[test]
    fn a_build_answers_after_a_reboot_between_any_two_steps() {
        table("reboot", 21);
    }

    #[test]
    fn a_build_answers_after_a_cut_between_any_two_steps() {
        table("live", 14);
    }

    #[test]
    fn a_build_answers_after_a_cut_where_there_is_no_curl() {
        table("no curl", 16);
    }

    /// The run link already names the build, as an earlier start of it leaves.
    #[test]
    fn a_build_answers_after_a_cut_with_an_old_run_link() {
        table("stale", 14);
    }

    /// Cuts the run of `first` at its `cut`th change of a file, then runs `next` whole.
    fn cell(mode: &str, first: &str, next: &str, cut: u32, last: u32) {
        let at = format!("{mode}, cut {cut}, {first:?} then {next:?}");
        let mut there = There::new();
        there.curl = mode != "no curl";
        there.quick = true;
        if mode == "reboot" {
            // A plain file, as an older install left it.
            std::fs::create_dir_all(&there.p.dir).unwrap();
            sh("cat > \"$1\" && chmod 755 \"$1\"", &there.p.bin, OLD);
        } else {
            there.run(OLD);
        }
        if mode == "stale" {
            let hash = "if command -v sha256sum >/dev/null; then sha256sum; else shasum -a 256; fi";
            let build = format!("builds/{}", &sh(hash, "", first)[..64]);
            let run = format!("{}.run", there.p.bin);
            let _ = std::fs::remove_file(&run);
            std::os::unix::fs::symlink(build, run).unwrap();
        }
        there.cut = cut;
        if !there.run(first).is_empty() {
            return;
        }
        assert!(cut < last, "{at}: cuts short of the last step");
        let other = (mode == "reboot").then(|| there.reboot());
        let now = there.bin();
        assert!(now == OLD || now == first, "{at}: {now}");
        there.cut = 0;
        let ends = match next.contains("SOCK") {
            true => "result=swapped",
            false => "result=restored",
        };
        let got = there.run(next);
        let held =
            "for f in \"$1\"/.x.lock/*; do echo \"$f $(ps -o lstart=,command= -p ${f##*/})\"; done";
        assert_eq!(got, ends, "{at}: {}", sh(held, &there.p.dir, ""));
        let pid = std::fs::read_to_string(there.home.path().join("pid")).unwrap();
        sh("kill -0 $1", pid.trim(), "");
        let answering = std::fs::read_to_string(&there.p.socket).unwrap();
        let tag = |build: &str| {
            ["old", "new", "third"]
                .into_iter()
                .find(|t| build.contains(&format!("echo {t} ")))
        };
        let allowed = [tag(OLD), tag(first), tag(next)];
        assert!(
            allowed.contains(&Some(answering.trim())),
            "{at}: {answering}"
        );
        assert_eq!(there.good(), Some(there.bin()), "{at}");
        if let Some(mut other) = other {
            let _ = (other.kill(), other.wait());
        }
    }

    #[test]
    fn a_failed_start_of_the_old_one_is_tried_again() {
        let mut there = There::new();
        there.run(OLD);
        there.fail = "3";
        assert_eq!(there.run(DIES), "result=restored");
        assert_eq!(there.bin(), OLD);
        assert!(there.answers());
    }

    #[test]
    fn with_no_start_working_the_one_running_stays_reachable() {
        let mut there = There::new();
        there.run(OLD);
        there.fail = "2 3 4 5 6";
        assert_eq!(there.run(NEW), "result=down");
        assert_eq!(there.good().as_deref(), Some(OLD));
        assert!(there.answers());
    }

    #[test]
    fn an_old_program_that_cannot_read_the_store_says_so() {
        const READS_V1: &str = concat!("#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n[ -f \"$SOCK.v2\" ] && exit 1\n: > \"$SOCK\"\n", serves!());
        const CONVERTS: &str =
            "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n: > \"$SOCK.v2\"\nexit 1\n";
        let there = There::new();
        assert_eq!(there.run(READS_V1), "result=swapped");
        assert_eq!(there.run(CONVERTS), "result=down");
        assert_eq!(there.bin(), CONVERTS);
        assert_eq!(there.good().as_deref(), Some(READS_V1));
    }

    #[test]
    fn starting_and_removing_wait_for_the_lock() {
        let dir = Home::new();
        std::fs::write(dir.path().join(std::process::id().to_string()), "").unwrap();
        let script = format!("q=$1\n{}\necho ran", lock!());
        let out = sh(&script, dir.path().to_str().unwrap(), "");
        assert_eq!(out.trim(), "result=busy");
    }

    #[test]
    fn the_background_way_starts_nothing_beside_a_live_one() {
        let dir = Home::new();
        let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
        let (pid, log, bin) = (at("pid"), at("log"), at("deaf"));
        std::fs::write(&bin, "trap '' TERM\nsleep 30\n").unwrap();
        let sock = at("sock");
        let mut old = Command::new("/bin/sh").args([&bin, &sock]).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::fs::write(&pid, old.id().to_string()).unwrap();
        let out = Command::new("sh")
            .args(["-c", &BACKGROUND.replace("-lt 90", "-lt 2"), "sh"])
            .args([&pid, &log, "1", &bin, &sock, "true"])
            .env("HOME", dir.path())
            .output()
            .unwrap();
        old.kill().unwrap();
        old.wait().unwrap();
        assert!(!out.status.success());
        assert_eq!(std::fs::read_to_string(&pid).unwrap(), old.id().to_string());
    }

    #[test]
    fn the_background_way_leaves_nothing_running_that_it_could_not_record() {
        let dir = Home::new();
        let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
        let (pid, log, bin) = (at("pid"), at("log"), at("x"));
        // The process number cannot be written, as on a full disk.
        std::fs::create_dir(&pid).unwrap();
        std::fs::write(&bin, serves!()).unwrap();
        let out = Command::new("sh")
            .args(["-c", BACKGROUND, "sh", &pid, &log, "1", &bin, "sock"])
            .args(["/bin/sh", &bin, "sock"])
            .env("HOME", dir.path())
            .output()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let ps = Command::new("ps")
            .args(["-axo", "command="])
            .output()
            .unwrap();
        let left = String::from_utf8_lossy(&ps.stdout).contains(&format!("{bin} sock"));
        assert!(!out.status.success() && !left, "left running: {left}");
    }

    #[test]
    fn a_program_that_answered_late_is_the_one_to_go_back_to() {
        let refuses = concat!(
            "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n[ -f \"$HOME/v2\" ] && exit 1\n\
            : > \"$SOCK\"\n",
            serves!()
        );
        let late = concat!(
            "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n: > \"$HOME/v2\"\n\
            [ -f \"$HOME/up\" ] || { : > \"$HOME/up\"; sleep 4; }\n: > \"$SOCK\"\n\
            ",
            serves!()
        );
        let mut there = There::new();
        there.run(refuses);
        there.limit = "1";
        assert_eq!(there.run(late), "result=starting");
        for _ in 0..1000 {
            if there.answers() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(there.run(DIES), "result=restored");
        assert_eq!(there.bin(), late);
        assert_eq!(there.good().as_deref(), Some(late));
    }

    #[test]
    fn the_first_program_of_a_computer_stays_up_when_its_install_was_cut_and_the_next_is_bad() {
        std::thread::scope(|all| {
            for cut in 1..=12 {
                all.spawn(move || {
                    let mut there = There::new();
                    there.quick = true;
                    there.cut = cut;
                    let whole = !there.run(NEW).is_empty();
                    let pid = there.home.path().join("pid");
                    if whole || !pid.exists() {
                        return;
                    }
                    there.cut = 0;
                    assert_eq!(there.run(DIES), "result=restored", "cut {cut}");
                    let pid = std::fs::read_to_string(pid).unwrap();
                    sh("kill -0 $1", pid.trim(), "");
                    assert_eq!(there.bin(), NEW, "cut {cut}");
                });
            }
        });
    }

    #[test]
    fn one_that_did_not_stop_is_said_and_nothing_else_is_tried() {
        let mut there = There::new();
        there.run(OLD);
        there.fail = "2!";
        assert_eq!(there.run(NEW), "result=stuck");
        assert_eq!(there.starts().trim(), "2");
        assert_eq!(there.bin(), OLD);
    }

    /// Runs the background way over the process `pid`; true when it started the new one.
    fn background(dir: &std::path::Path, pid: u32, bin: &str) -> bool {
        let at = |name: &str| dir.join(name).to_str().unwrap().to_string();
        std::fs::write(at("pid"), pid.to_string()).unwrap();
        Command::new("sh")
            .args(["-c", BACKGROUND, "sh", &at("pid"), &at("log"), "1"])
            .args([bin, "sock", "true"])
            .env("HOME", dir)
            .output()
            .unwrap()
            .status
            .success()
    }

    #[test]
    fn the_background_way_waits_for_a_slow_stop() {
        let dir = Home::new();
        let bin = dir.path().join("slow").to_str().unwrap().to_string();
        let text = concat!("trap 'sleep 25; exit' TERM\n", serves!());
        std::fs::write(&bin, text).unwrap();
        let mut old = Command::new("/bin/sh")
            .args([&bin, "sock"])
            .env("ARK_TEST_RUN", std::process::id().to_string())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let started = background(dir.path(), old.id(), &bin);
        let _ = (old.kill(), old.wait());
        assert!(started);
    }

    #[test]
    fn a_process_that_only_names_the_program_is_left_alone() {
        let dir = Home::new();
        let bin = dir.path().join("x").to_str().unwrap().to_string();
        let mine = format!("{bin}.log-of-mine");
        std::fs::write(&mine, "").unwrap();
        let mut other = Command::new("tail")
            .args(["-f", &mine])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(background(dir.path(), other.id(), &bin));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let left = other.try_wait().unwrap().is_none();
        let _ = (other.kill(), other.wait());
        assert!(left);
    }

    #[test]
    fn the_program_is_known_by_its_serve_word_in_a_home_with_any_name() {
        let dir = Home::new();
        let home = dir.path().join("José");
        std::fs::create_dir(&home).unwrap();
        let at = |name: &str| home.join(name).to_str().unwrap().to_string();
        let (bin, sock) = (at("x"), at("sock"));
        std::fs::write(&bin, "sleep 5\n").unwrap();
        let script = format!("serve_word=--serve; b=$1; sock=$2\n{}\nalive $3", alive!());
        for (word, ours) in [("--serve", true), ("--notes", false)] {
            let mut child = Command::new("/bin/sh")
                .args([&bin, word, &sock])
                .spawn()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(200));
            let pid = child.id().to_string();
            let seen = Command::new("sh")
                .args(["-c", &script, "sh", &bin, &sock, &pid])
                .env("LC_ALL", "C")
                .status()
                .unwrap();
            let _ = (child.kill(), child.wait());
            assert_eq!(seen.success(), ours, "{word}");
        }
    }

    #[test]
    fn builds_that_failed_and_unfinished_copies_do_not_pile_up() {
        let there = There::new();
        there.run(OLD);
        let half = format!("{}/.x.new.1", there.p.dir);
        std::fs::write(&half, "").unwrap();
        for i in 0..3 {
            assert_eq!(there.run(&format!("{DIES}# {i}\n")), "result=restored");
        }
        assert_eq!(there.kept(), 2);
        assert!(!std::path::Path::new(&half).exists());
    }

    #[test]
    fn remove_leaves_nothing_of_the_program() {
        let there = There::new();
        there.run(OLD);
        let p = &there.p;
        std::fs::write(format!("{}/.x.new.1", p.dir), "").unwrap();
        let lock = format!("{}/.x.lock", p.dir);
        let path = std::env::var("PATH").unwrap();
        let ran = Command::new("sh")
            .args(["-c", REMOVE, "sh", &p.unit_name, &p.unit, &p.pid, &p.bin])
            .args([&p.sock_dir, &p.state, &p.dir, "", &p.agent, &p.label, &lock])
            .env("HOME", there.home.path())
            .env("PATH", format!("{}:{path}", there.home.path().display()))
            .status()
            .unwrap();
        assert!(ran.success());
        let _ = there.reboot().kill();
        assert!(!std::path::Path::new(&p.dir).exists());
    }

    #[test]
    fn a_wrong_or_short_copy_changes_nothing() {
        let there = There::new();
        there.run(OLD);
        for sent in [NEW.replace("new", "bad"), NEW[..5].to_string()] {
            assert_eq!(result(there.send(NEW, &sent, "0")), "result=mismatch");
            assert_eq!(there.bin(), OLD);
        }
    }

    #[test]
    fn it_brings_the_old_one_back_with_ssh_gone() {
        let there = There::new();
        there.run(OLD);
        let mut child = there.send(DIES, DIES, "1");
        drop(child.stdout.take());
        drop(child.stderr.take());
        child.wait().unwrap();
        assert_eq!(there.bin(), OLD);
        assert!(there.answers());
    }

    #[test]
    fn a_second_run_leaves_and_a_dead_ones_lock_does_not_block() {
        let there = There::new();
        there.run(OLD);
        let first = there.send(NEW, NEW, "3");
        for _ in 0..200 {
            if there.bin() == NEW {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(there.run(DIES), "result=busy");
        assert_eq!(result(first), "result=swapped");
        assert_eq!(there.bin(), NEW);
        let lock = format!("{}/.x.lock", there.p.dir);
        std::fs::create_dir_all(&lock).unwrap();
        std::fs::write(format!("{lock}/999999999"), "").unwrap();
        assert_eq!(there.run(OLD), "result=swapped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl ServeContract for Fake {
        fn name(&self) -> &str {
            "app"
        }
        fn serve_args(&self, socket: &str) -> Vec<String> {
            vec!["serve".into(), "--socket".into(), socket.into()]
        }
        fn token_args(&self, t: &str) -> Vec<String> {
            vec!["token".into(), "new".into(), t.into()]
        }
        fn revoke_args(&self, t: &str) -> Vec<String> {
            vec!["token".into(), "revoke".into(), t.into()]
        }
        fn version_args(&self) -> Vec<String> {
            vec!["--version".into()]
        }
        fn env(&self) -> Vec<(String, String)> {
            vec![("APP_HOME".into(), "100% $HOME".into())]
        }
    }

    #[test]
    fn libc_versions_are_read() {
        assert_eq!(libc_of("glibc 2.31"), Some("glibc 2.31".into()));
        assert_eq!(
            libc_of("ldd (Debian GLIBC 2.36-9+deb12u7) 2.36"),
            Some("glibc 2.36".into())
        );
        assert_eq!(libc_of("musl libc (aarch64)"), Some("musl".into()));
        assert_eq!(libc_of("sh: ldd: not found"), None);
    }

    #[test]
    fn facts_are_read_from_the_look_output() {
        let out = "user=me\nuname=Linux aarch64\nlibc=glibc 2.36\ndisk=1048576\nsystemd=yes\n\
                   Linger=no\nsshd=allowstreamlocalforwarding yes\ninstalled=yes\n\
                   sha256=ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789  /h/x\n\
                   version-follows\napp 1.2.3\n";
        let (f, ok) = read_facts(&Fake, "/home/me", out);
        assert!(ok);
        assert_eq!(f.arch, "aarch64");
        assert_eq!(f.libc.as_deref(), Some("glibc 2.36"));
        assert_eq!(f.free_kib, Some(1048576));
        assert!(f.systemd && f.installed);
        assert_eq!(f.linger, Some(false));
        assert_eq!(f.forwarding, Some(true));
        assert_eq!(f.version.as_deref(), Some("app 1.2.3"));
        assert_eq!(
            f.sha256.as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );

        let (f, ok) = read_facts(
            &Fake,
            "/h",
            "uname=Darwin arm64\nsshd=disableforwarding yes\n",
        );
        assert!(ok);
        assert_eq!((f.os.as_str(), f.arch.as_str()), ("macos", "aarch64"));
        assert_eq!(f.forwarding, Some(false));
        assert!(!f.installed && f.version.is_none());
        let (f, _) = read_facts(&Fake, "/h", "uname=Linux x86_64\n");
        assert_eq!(f.forwarding, None);
        assert_eq!((f.os.as_str(), f.arch.as_str()), ("linux", "x86_64"));
        for unsupported in ["SunOS i86pc", "Linux riscv64", "Darwin", "Darwin x86_64"] {
            let (_, ok) = read_facts(&Fake, "/h", &format!("uname={unsupported}\n"));
            assert!(!ok, "{unsupported}");
        }
    }

    #[test]
    fn the_unit_quotes_for_systemd() {
        let p = Paths::new("/home/me/", "app");
        assert_eq!(p.bin, "/home/me/.local/share/app/app");
        assert_eq!(p.socket, "/home/me/.local/state/app/sock/serve.sock");
        let text = unit_text(&Fake, &p);
        assert!(text.contains(
            "ExecStart=\"/home/me/.local/share/app/app\" \"serve\" \"--socket\" \"/home/me/.local/state/app/sock/serve.sock\"\n"
        ));
        assert!(
            text.contains("Environment=\"APP_HOME=100%% $$HOME\"\n"),
            "{text}"
        );
        assert_eq!(unit_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn a_mac_with_someone_at_its_screen_serves_from_a_launchd_agent() {
        let (facts, _) = read_facts(&Fake, "/Users/me", "user=me\nuname=Darwin arm64\ngui=yes\n");
        assert!(facts.gui);
        let (facts, _) = read_facts(&Fake, "/Users/me", "user=me\nuname=Darwin arm64\n");
        assert!(
            !facts.gui,
            "nobody at the screen: started from SSH as before"
        );

        let p = Paths::new("/Users/me/", "app");
        assert_eq!(
            p.agent,
            "/Users/me/Library/LaunchAgents/dev.aiark.app.plist"
        );
        let text = agent_text(&Fake, &p);
        for part in [
            "<string>dev.aiark.app</string>",
            "<string>/usr/bin/env</string>",
            "<string>APP_HOME=100% $HOME</string>",
            "<string>/Users/me/.local/share/app/app</string>",
            "<string>/Users/me/.local/state/app/sock/serve.sock</string>",
            "<string>/Users/me/.local/state/app/serve.log</string>",
            "<string>/Users/me</string>",
        ] {
            assert!(text.contains(part), "{part} missing in {text}");
        }
        assert_eq!(xml_escape("a<b & \"c\">"), "a&lt;b &amp; &quot;c&quot;&gt;");
        #[cfg(target_os = "macos")]
        {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("agent.plist");
            std::fs::write(&file, &text).unwrap();
            let lint = std::process::Command::new("plutil")
                .arg("-lint")
                .arg(&file)
                .output()
                .unwrap();
            assert!(
                lint.status.success(),
                "{}",
                String::from_utf8_lossy(&lint.stdout)
            );
        }
    }

    /// On this Mac, with `ARK_REACH_LAUNCHD=1`: the start script bootstraps a throwaway agent
    /// (`/bin/sleep`) into the login session, a second run finds it running, and the remove
    /// script takes it out. Nothing is left in `~/Library/LaunchAgents`.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_launchd_scripts_start_and_remove_an_agent_in_the_login_session() {
        if std::env::var_os("ARK_REACH_LAUNCHD").is_none() {
            eprintln!("skipped: set ARK_REACH_LAUNCHD=1 to bootstrap a throwaway agent here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let label = format!("dev.aiark.reach-test-{}", std::process::id());
        let agent = dir.path().join(format!("{label}.plist"));
        let pid = dir.path().join("serve.pid");
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array><string>/bin/sleep</string><string>600</string></array><key>RunAtLoad</key><true/></dict></plist>\n"
        );
        let run = |script: &str, args: &[&str], input: &str| {
            use std::io::Write as _;
            let mut child = std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .arg("sh")
                .args(args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let d = dir.path().to_str().unwrap();
        let (a, p) = (agent.to_str().unwrap(), pid.to_str().unwrap());
        assert_eq!(
            run(LAUNCHD, &[d, a, &label, "0", p, "/bin/sleep"], &plist),
            "restarted"
        );
        let uid = String::from_utf8(
            std::process::Command::new("id")
                .arg("-u")
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let target = format!("gui/{}/{label}", uid.trim());
        // The agent may still be spawning (`xpcproxy`) for a moment.
        let mut shown = String::new();
        for _ in 0..50 {
            let print = std::process::Command::new("launchctl")
                .args(["print", &target])
                .output()
                .unwrap();
            shown = String::from_utf8_lossy(&print.stdout).to_string();
            if shown.contains("state = running") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if !shown.contains("state = running") {
            let _ = std::process::Command::new("launchctl")
                .args(["bootout", &target])
                .output();
            panic!("{shown}");
        }
        assert_eq!(
            run(LAUNCHD, &[d, a, &label, "0", p, "/bin/sleep"], &plist),
            "running"
        );
        assert!(run(LAUNCHD_PID, &[&label], "").parse::<u32>().is_ok());
        let remove = "ag=$1; lb=$2\nif [ -f \"$ag\" ]; then\n  launchctl bootout \"gui/$(id -u)/$lb\" >/dev/null 2>&1\n  rm -f \"$ag\"\nfi";
        run(remove, &[a, &label], "");
        assert!(!agent.exists());
        let gone = std::process::Command::new("launchctl")
            .args(["print", &target])
            .output()
            .unwrap();
        assert!(
            !gone.status.success(),
            "the agent is gone from the login session"
        );
    }

    #[test]
    fn names_and_stores_are_checked() {
        assert!(valid_name("ark"));
        assert!(valid_name("ark-server_2.x"));
        for bad in ["", "-x", ".x", "a b", "a/b", "a'b", "$x"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert_eq!(checked_store(".ark", Step::Remove).unwrap(), ".ark");
        assert_eq!(
            checked_store(".local/share/x/", Step::Remove).unwrap(),
            ".local/share/x"
        );
        for bad in ["/", "/etc", "", "..", "a/../..", "./", "a//b"] {
            assert!(checked_store(bad, Step::Remove).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_program_runs_with_its_environment() {
        let p = Paths::new("/h", "app");
        assert_eq!(
            program(&Fake, &p, vec!["--version".into()]),
            [
                "env",
                "APP_HOME=100% $HOME",
                "/h/.local/share/app/app",
                "--version"
            ]
        );
    }

    #[test]
    fn default_contract_readers() {
        assert_eq!(Fake.token_of("note\n\nark_abc\n\n"), Some("ark_abc".into()));
        assert_eq!(Fake.version_of("\n v1 \nmore"), Some("v1".into()));
    }
}
