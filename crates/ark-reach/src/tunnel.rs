//! This computer's end of a tunnel to the computer's Unix socket (`ssh -N -L local:remote`),
//! kept up.
//!
//! | This end | Where | What holds it |
//! |---|---|---|
//! | [`LocalEnd::Socket`] | Unix | `ssh` makes it, mode 0600, in a 0700 folder: no other user reaches it |
//! | [`LocalEnd::Port`] | where there are no Unix sockets (Windows) | a port of 127.0.0.1 (ADR 0052, amendment) |
//!
//! A port is open to every user of this computer and to its web pages, so the far runtime's
//! token is what guards it. It must also never change hands: `ssh`'s own listener is freed
//! each time `ssh` ends, and whoever binds it next would be sent the token. So the port callers
//! get is bound here for the whole life of the [`Tunnel`], and each connection to it is relayed
//! to `ssh`'s port only while that `ssh` is running.
//!
//! `-L` forwards are opened per connection, so a refusal (an `sshd` that turns socket
//! forwarding off, or a service that is not there) shows only when something connects. Each
//! time `ssh` starts, the tunnel connects once to find out before it says [`TunnelState::Up`].
//! When that connection is refused, a plain `ssh` command asks whether the socket answers on
//! the computer: if it does, `sshd` is what refuses.

use std::collections::VecDeque;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use crate::ssh::{last_line, private_dir, short_hash, Ssh, SOCKET_MAX};
use crate::target::{command_line, Target};

/// Where the tunnel is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TunnelState {
    /// The first `ssh` is starting.
    Connecting,
    /// Connections to [`Tunnel::local`] reach the computer's socket.
    Up,
    /// Not answering, in words the window can show. It tries again with backoff.
    Down(String),
}

/// What happens to a tunnel.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TunnelEvent {
    /// A connection through the forward reached the computer's socket.
    Reached,
    /// `ssh` ended, or never came up, for these words.
    Lost(String),
}

/// The one place that says how a tunnel's state moves. Total: any event ends in a state,
/// whatever the tunnel was before. Only [`apply`] writes the state with it.
fn transition(from: &TunnelState, event: TunnelEvent) -> TunnelState {
    match (from, event) {
        (_, TunnelEvent::Reached) => TunnelState::Up,
        (_, TunnelEvent::Lost(why)) => TunnelState::Down(why),
    }
}

/// The one writer of a tunnel's state. Watchers hear of every event, also one that leaves it as
/// it was (a tunnel that is down again for the same words).
fn apply(state: &watch::Sender<TunnelState>, event: TunnelEvent) {
    state.send_modify(|s| *s = transition(s, event));
}

/// This computer's end of a [`Tunnel`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalEnd {
    /// A Unix socket in a folder only this user opens.
    Socket(PathBuf),
    /// A port of 127.0.0.1.
    Port(u16),
}

impl LocalEnd {
    /// The address an HTTP client of the runtime takes: `unix:/path` or `http://127.0.0.1:port`.
    pub fn address(&self) -> String {
        match self {
            LocalEnd::Socket(path) => format!("unix:{}", path.display()),
            LocalEnd::Port(port) => format!("http://127.0.0.1:{port}"),
        }
    }
}

/// A tunnel kept up in the background. Dropping it stops `ssh` and closes this end.
pub struct Tunnel {
    local: LocalEnd,
    state: watch::Receiver<TunnelState>,
    task: tokio::task::JoinHandle<()>,
    wake: Arc<Notify>,
}

/// First wait after `ssh` ends; it doubles up to [`MAX_WAIT`] and goes back after an `Up`.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const MAX_WAIT: Duration = Duration::from_secs(20);

impl Tunnel {
    /// Forward to `remote_socket` on `target`: from a socket in `local_dir` (made 0700), or
    /// from a port of 127.0.0.1 where there are no Unix sockets. Fails when a path is too long
    /// for a Unix socket or has a `:` in it. Returns at once; watch [`state`](Self::state) or
    /// call [`wait_up`](Self::wait_up).
    pub fn open(
        ssh: &Ssh,
        target: &Target,
        local_dir: &Path,
        remote_socket: &str,
    ) -> std::io::Result<Tunnel> {
        if cfg!(not(unix)) {
            return Tunnel::open_port(ssh, target, remote_socket);
        }
        private_dir(local_dir)?;
        let config = ssh
            .config()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let socket = local_dir.join(format!(
            "{}.sock",
            short_hash(&[&target.to_string(), &config, remote_socket])
        ));
        socket_path(&socket.to_string_lossy())?;
        socket_path(remote_socket)?;
        let local = LocalEnd::Socket(socket.clone());
        Ok(Self::start(
            ssh,
            target,
            remote_socket,
            local,
            Near::Socket(socket),
        ))
    }

    /// [`open`](Self::open) with a port of 127.0.0.1 as this computer's end, on any system.
    pub fn open_port(ssh: &Ssh, target: &Target, remote_socket: &str) -> std::io::Result<Tunnel> {
        socket_path(remote_socket)?;
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let port = listener.local_addr()?.port();
        let near = Near::Port {
            listener,
            _held: ark_os::ports::hold(port),
        };
        Ok(Self::start(
            ssh,
            target,
            remote_socket,
            LocalEnd::Port(port),
            near,
        ))
    }

    fn start(
        ssh: &Ssh,
        target: &Target,
        remote_socket: &str,
        local: LocalEnd,
        near: Near,
    ) -> Tunnel {
        let (tx, state) = watch::channel(TunnelState::Connecting);
        let wake = Arc::new(Notify::new());
        let job = Job {
            wake: wake.clone(),
            ssh: ssh.clone(),
            target: target.clone(),
            near,
            remote: remote_socket.to_string(),
        };
        let task = tokio::spawn(job.keep(tx));
        Tunnel {
            local,
            state,
            task,
            wake,
        }
    }

    /// The network may have changed: retry now when waiting, and replace an `ssh` whose
    /// forward no longer answers.
    pub fn wake(&self) {
        // Kept until the job next waits, so a wake during a try is not lost.
        self.wake.notify_one();
    }

    /// This computer's end: connect here to reach the computer's socket.
    pub fn local(&self) -> &LocalEnd {
        &self.local
    }

    /// The state now and every change.
    pub fn state(&self) -> watch::Receiver<TunnelState> {
        self.state.clone()
    }

    /// Wait until the tunnel is up. Err with the reason when it goes down first, or after
    /// `limit`.
    pub async fn wait_up(&self, limit: Duration) -> Result<(), String> {
        let mut rx = self.state.clone();
        let done = tokio::time::timeout(
            limit,
            rx.wait_for(|s| matches!(s, TunnelState::Up | TunnelState::Down(_))),
        )
        .await;
        match done {
            Ok(Ok(s)) => match &*s {
                TunnelState::Up => Ok(()),
                TunnelState::Down(why) => Err(why.clone()),
                TunnelState::Connecting => unreachable!(),
            },
            Ok(Err(_)) => Err("The tunnel stopped".into()),
            Err(_) => Err(format!(
                "The tunnel did not come up within {} s",
                limit.as_secs()
            )),
        }
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
        if let LocalEnd::Socket(socket) = &self.local {
            let _ = std::fs::remove_file(socket);
        }
    }
}

/// Refuse a path `ssh -L` cannot take as a socket.
fn socket_path(p: &str) -> std::io::Result<()> {
    if p.len() > SOCKET_MAX || p.contains(':') || !p.starts_with('/') {
        return Err(std::io::Error::other(format!(
            "This path cannot be a socket for the tunnel: {p}"
        )));
    }
    Ok(())
}

/// What the running job holds of this end.
enum Near {
    Socket(PathBuf),
    Port {
        listener: TcpListener,
        _held: ark_os::ports::Held,
    },
}

/// Where one `ssh` run listens.
enum At {
    #[cfg_attr(not(unix), allow(dead_code))]
    Socket(PathBuf),
    Port(u16),
}

trait Conn: tokio::io::AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + AsyncWrite + Unpin + Send> Conn for T {}

/// Run `f`, closing every connection that comes to the port meanwhile: nothing is there to
/// take it, so it fails at once, as a connection to a socket that is not there does.
async fn refusing<F: Future>(near: &Near, f: F) -> F::Output {
    tokio::pin!(f);
    loop {
        tokio::select! {
            out = &mut f => return out,
            _ = accept(near) => {}
        }
    }
}

async fn accept(near: &Near) -> TcpStream {
    let Near::Port { listener, .. } = near else {
        return std::future::pending().await;
    };
    loop {
        match listener.accept().await {
            Ok((s, _)) => return s,
            // Out of file descriptors or similar: pause instead of spinning.
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

struct Job {
    ssh: Ssh,
    target: Target,
    near: Near,
    remote: String,
    wake: Arc<Notify>,
}

/// How one `ssh` run ended.
enum Ended {
    /// It was up, then `ssh` ended.
    AfterUp(String),
    /// It never came up.
    Before(String),
}

/// Why `ssh` ended, from its last stderr lines.
struct Why {
    words: String,
    /// The words already say what is wrong with forwarding, so asking the computer adds
    /// nothing.
    about_forwarding: bool,
}

impl Job {
    async fn keep(self, tx: watch::Sender<TunnelState>) {
        let mut wait = FIRST_WAIT;
        loop {
            match self.once(&tx).await {
                Ended::AfterUp(why) => {
                    wait = FIRST_WAIT;
                    apply(&tx, TunnelEvent::Lost(why));
                }
                Ended::Before(why) => apply(&tx, TunnelEvent::Lost(why)),
            }
            let woken = async {
                tokio::select! {
                    _ = tokio::time::sleep(wait) => false,
                    _ = self.wake.notified() => true,
                }
            };
            wait = if refusing(&self.near, woken).await {
                FIRST_WAIT
            } else {
                (wait * 2).min(MAX_WAIT)
            };
        }
    }

    fn name(&self) -> &str {
        self.target.host()
    }

    fn refused_words(&self) -> String {
        format!("{} does not allow forwarding (sshd_config)", self.name())
    }

    /// Why a tunnel is not answering, from `ssh`'s last stderr lines.
    fn reason(&self, lines: &[String]) -> Why {
        let all = lines.join("\n").to_ascii_lowercase();
        if all.contains("administratively prohibited") {
            return Why {
                words: self.refused_words(),
                about_forwarding: true,
            };
        }
        let last = last_line(&lines.join("\n"));
        let words = if last.is_empty() {
            format!("{} is not answering", self.name())
        } else {
            format!("{} is not answering: {last}", self.name())
        };
        Why {
            about_forwarding: last.contains("forwarding"),
            words,
        }
    }

    /// Whether the socket answers on the computer itself, asked over a plain `ssh` command.
    /// `sshd` answers a refused socket forward as "connect failed", the same words as for a
    /// socket that is not there, so this tells the two apart.
    async fn answers_there(&self) -> bool {
        let script = "s=$1; [ -S \"$s\" ] || exit 1; command -v curl >/dev/null 2>&1 || exit 0; curl -s -o /dev/null --max-time 3 --unix-socket \"$s\" http://localhost/";
        let mut c = self.ssh.command();
        c.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15"])
            .args(["-o", "ControlMaster=no", "-o", "ControlPath=none"])
            .args(["-o", "RemoteCommand=none", "-o", "ClearAllForwardings=yes"])
            .arg("--")
            .arg(self.target.to_string())
            .arg(command_line(&["sh", "-c", script, "sh", &self.remote]))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        matches!(
            tokio::time::timeout(Duration::from_secs(20), c.status()).await,
            Ok(Ok(s)) if s.success()
        )
    }

    async fn once(&self, tx: &watch::Sender<TunnelState>) -> Ended {
        // A port for this run of `ssh`, free now. If another program takes it first, `ssh`
        // ends (`ExitOnForwardFailure`) before it says it is ready.
        let (at, forward, _held) = match &self.near {
            Near::Socket(path) => {
                let _ = std::fs::remove_file(path);
                let forward = format!("{}:{}", path.to_string_lossy(), self.remote);
                (At::Socket(path.clone()), forward, None)
            }
            Near::Port { .. } => {
                let free = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                    .and_then(|l| l.local_addr());
                let port = match free {
                    Ok(a) => a.port(),
                    Err(e) => return Ended::Before(format!("No free port here: {e}")),
                };
                let forward = format!("127.0.0.1:{port}:{}", self.remote);
                (At::Port(port), forward, Some(ark_os::ports::hold(port)))
            }
        };
        let port = matches!(at, At::Port(_));
        let mut c = self.ssh.command();
        c.args(["-N", "-T"])
            .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=15"])
            .args(["-o", "ControlMaster=no", "-o", "ControlPath=none"])
            .args(["-o", "ExitOnForwardFailure=yes"])
            .args([
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
            ])
            .args(["-o", "RemoteCommand=none"]);
        if port {
            // `ssh` says when its listener is its own: see `ready` below.
            c.arg("-v");
        } else {
            c.args(["-o", "StreamLocalBindUnlink=yes"]);
        }
        c.arg("-L")
            .arg(&forward)
            .arg("--")
            .arg(self.target.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = match c.spawn() {
            Ok(c) => c,
            Err(e) => return Ended::Before(format!("Could not start ssh: {e}")),
        };
        let mut tree = ark_os::process::Tree::of(child.id());
        let lines = Arc::new(Mutex::new(VecDeque::<String>::new()));
        // A socket is in a folder of ours, so whatever answers it is `ssh`. A port is not
        // `ssh`'s until it has bound it, which this line comes after.
        let ready = Arc::new(AtomicBool::new(!port));
        if let Some(err) = child.stderr.take() {
            let (lines, ready) = (lines.clone(), ready.clone());
            tokio::spawn(async move {
                let mut r = BufReader::new(err).lines();
                while let Ok(Some(l)) = r.next_line().await {
                    if l.contains("Entering interactive session") {
                        ready.store(true, Ordering::SeqCst);
                    }
                    if port && chatter(&l) {
                        continue;
                    }
                    let mut v = lines.lock().unwrap();
                    v.push_back(l);
                    if v.len() > 20 {
                        v.pop_front();
                    }
                }
            });
        }
        let seen = |lines: &Arc<Mutex<VecDeque<String>>>| -> Vec<String> {
            lines.lock().unwrap().iter().cloned().collect()
        };

        // Wait for `ssh`'s end to take connections, or for `ssh` to end.
        let start = async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
            loop {
                if let Ok(Some(_)) = child.try_wait() {
                    tree.disarm();
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    return Err(self.reason(&seen(&lines)).words);
                }
                if ready.load(Ordering::SeqCst) {
                    if let Some(s) = probe(&at).await {
                        break Ok(s);
                    }
                }
                if tokio::time::Instant::now() > deadline {
                    return Err(format!("{} did not answer", self.name()));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let first = match refusing(&self.near, start).await {
            Ok(s) => s,
            Err(why) => return Ended::Before(why),
        };

        // ssh closes the connection at once when the far end refuses it. A server that
        // took it waits for a request instead.
        if refusing(&self.near, refused(first)).await {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(child);
            let why = self.reason(&seen(&lines));
            if !why.about_forwarding && refusing(&self.near, self.answers_there()).await {
                return Ended::Before(self.refused_words());
            }
            return Ended::Before(why.words);
        }
        apply(tx, TunnelEvent::Reached);
        // Connections relayed from the port; they end with this `ssh`.
        let mut relayed = JoinSet::new();
        loop {
            tokio::select! {
                _ = child.wait() => break,
                mut here = accept(&self.near) => {
                    let At::Port(to) = at else { continue };
                    let to = SocketAddr::from((Ipv4Addr::LOCALHOST, to));
                    let Ok(mut there) = TcpStream::connect(to).await else { continue };
                    // Still running after the connect: the port was `ssh`'s when it was taken.
                    if !matches!(child.try_wait(), Ok(None)) {
                        continue;
                    }
                    relayed.spawn(async move {
                        let _ = tokio::io::copy_bidirectional(&mut here, &mut there).await;
                    });
                }
                Some(_) = relayed.join_next() => {}
                _ = self.wake.notified() => {
                    // Dropping the tree ends this `ssh`.
                    if !answers(&at).await {
                        return Ended::AfterUp(format!("{} did not answer", self.name()));
                    }
                }
            }
        }
        tree.disarm();
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ended::AfterUp(self.reason(&seen(&lines)).words)
    }
}

/// What `ssh -v` says that is not about why it failed.
fn chatter(line: &str) -> bool {
    [
        "debug",
        "OpenSSH_",
        "Authenticated to ",
        "Transferred: ",
        "Bytes per second",
    ]
    .iter()
    .any(|p| line.starts_with(p))
}

/// One connection to `ssh`'s end of the tunnel.
async fn probe(at: &At) -> Option<Box<dyn Conn>> {
    match at {
        #[cfg(unix)]
        At::Socket(path) => {
            let s = tokio::net::UnixStream::connect(path).await.ok()?;
            Some(Box::new(s))
        }
        #[cfg(not(unix))]
        At::Socket(_) => None,
        At::Port(port) => {
            let s = TcpStream::connect((Ipv4Addr::LOCALHOST, *port))
                .await
                .ok()?;
            Some(Box::new(s))
        }
    }
}

/// Whether something answers a request through the tunnel soon.
async fn answers(at: &At) -> bool {
    use tokio::io::AsyncWriteExt;
    let asked = async {
        let mut s = probe(at).await?;
        s.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .ok()?;
        s.read_exact(&mut [0u8; 1]).await.ok()
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(5), asked).await,
        Ok(Some(_))
    )
}

/// True when the connection is closed from the far side within a second.
async fn refused(mut s: impl tokio::io::AsyncRead + Unpin) -> bool {
    let mut b = [0u8; 1];
    matches!(
        tokio::time::timeout(Duration::from_secs(1), s.read(&mut b)).await,
        Ok(Ok(0)) | Ok(Err(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn paths_that_cannot_be_sockets_are_refused() {
        let ssh = Ssh::new("ssh".into(), None);
        let t = Target::parse("vps").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let long = format!("/{}", "x".repeat(SOCKET_MAX));
        for remote in [long.as_str(), "/a:b", "relative/s"] {
            assert!(
                Tunnel::open(&ssh, &t, dir.path(), remote).is_err(),
                "{remote}"
            );
        }
        let deep = dir.path().join("y".repeat(100));
        assert!(Tunnel::open(&ssh, &t, &deep, "/h/s").is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_wake_retries_a_tunnel_that_waits() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (program, runs) = (dir.path().join("ssh"), dir.path().join("runs"));
        std::fs::write(
            &program,
            format!("#!/bin/sh\necho run >> '{}'\nexit 255\n", runs.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let count = || std::fs::read_to_string(&runs).map_or(0, |s| s.lines().count());
        let sockets = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let tunnel = Tunnel::open(
            &Ssh::new(program, None),
            &Target::parse("vps").unwrap(),
            &sockets.path().join("t"),
            "/h/s",
        )
        .unwrap();
        // Two runs a second apart, so the next one is two seconds away. macOS checks each new
        // program one after another: with many tests starting theirs, the first run waits.
        for _ in 0..600 {
            if count() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(count(), 2);
        tokio::time::sleep(Duration::from_millis(300)).await;
        tunnel.wake();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(count(), 3, "a wake does not wait out the backoff");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_wake_during_a_try_is_not_lost() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (program, runs) = (dir.path().join("ssh"), dir.path().join("runs"));
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\necho run >> '{}'\nsleep 1\nexit 255\n",
                runs.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let count = || std::fs::read_to_string(&runs).map_or(0, |s| s.lines().count());
        let sockets = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let tunnel = Tunnel::open(
            &Ssh::new(program, None),
            &Target::parse("vps").unwrap(),
            &sockets.path().join("t"),
            "/h/s",
        )
        .unwrap();
        // The third run has just started: after it the next one is four seconds away.
        for _ in 0..600 {
            if count() == 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(count(), 3);
        tunnel.wake();
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(count(), 4, "a wake during a try is lost");
    }

    #[test]
    fn a_tunnel_moves_by_its_events_from_any_state() {
        let down = || TunnelState::Down("vps is not answering".into());
        for from in [TunnelState::Connecting, TunnelState::Up, down()] {
            assert_eq!(
                transition(&from, TunnelEvent::Reached),
                TunnelState::Up,
                "{from:?}"
            );
            assert_eq!(
                transition(&from, TunnelEvent::Lost("no route".into())),
                TunnelState::Down("no route".into()),
                "{from:?}"
            );
        }
    }

    #[test]
    fn the_state_is_serialized_as_it_always_was() {
        let words = |s: TunnelState| serde_json::to_string(&s).unwrap();
        assert_eq!(words(TunnelState::Connecting), r#""Connecting""#);
        assert_eq!(words(TunnelState::Up), r#""Up""#);
        assert_eq!(
            words(TunnelState::Down("vps is not answering".into())),
            r#"{"Down":"vps is not answering"}"#
        );
    }

    #[tokio::test]
    async fn watchers_hear_of_every_event_also_one_that_changes_nothing() {
        let (tx, mut rx) = watch::channel(TunnelState::Connecting);
        apply(&tx, TunnelEvent::Lost("no route".into()));
        rx.changed().await.unwrap();
        assert_eq!(
            *rx.borrow_and_update(),
            TunnelState::Down("no route".into())
        );
        apply(&tx, TunnelEvent::Lost("no route".into()));
        assert!(rx.has_changed().unwrap());
    }

    #[cfg(unix)]
    fn fake_ssh(dir: &Path, body: &str) -> Ssh {
        use std::os::unix::fs::PermissionsExt;
        let program = dir.join("ssh");
        std::fs::write(&program, body).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Ssh::new(program, None)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_ssh_that_ends_before_it_forwards_leaves_the_tunnel_down_with_its_words() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = fake_ssh(dir.path(), "#!/bin/sh\nexit 255\n");
        let sockets = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let tunnel =
            Tunnel::open(&ssh, &Target::parse("vps").unwrap(), sockets.path(), "/h/s").unwrap();
        assert_eq!(
            tunnel.wait_up(Duration::from_secs(10)).await,
            Err("vps is not answering".into())
        );
        assert_eq!(
            *tunnel.state().borrow(),
            TunnelState::Down("vps is not answering".into())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_forward_that_answers_is_up_and_an_ssh_that_ends_after_that_is_down() {
        if std::process::Command::new("python3")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipped: no python3 for the fake ssh");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("pid");
        let ssh = fake_ssh(
            dir.path(),
            &format!(
                "#!/usr/bin/env python3\nimport os, socket, sys\n\
                 open('{}', 'w').write(str(os.getpid()))\n\
                 listener = socket.socket(socket.AF_UNIX)\n\
                 listener.bind(sys.argv[sys.argv.index('-L') + 1].split(':')[0])\n\
                 listener.listen()\n\
                 held = []\n\
                 while True:\n    held.append(listener.accept()[0])\n",
                pid.display()
            ),
        );
        let sockets = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let tunnel =
            Tunnel::open(&ssh, &Target::parse("vps").unwrap(), sockets.path(), "/h/s").unwrap();
        tunnel.wait_up(Duration::from_secs(20)).await.unwrap();
        assert_eq!(*tunnel.state().borrow(), TunnelState::Up);
        let pid = std::fs::read_to_string(&pid).unwrap();
        assert!(std::process::Command::new("kill")
            .arg(pid.trim())
            .status()
            .unwrap()
            .success());
        let mut rx = tunnel.state();
        let down = tokio::time::timeout(
            Duration::from_secs(10),
            rx.wait_for(|s| matches!(s, TunnelState::Down(_))),
        )
        .await
        .expect("down within 10 s")
        .unwrap()
        .clone();
        assert_eq!(down, TunnelState::Down("vps is not answering".into()));
    }

    #[test]
    fn reasons_use_the_window_words() {
        let job = Job {
            ssh: Ssh::new("ssh".into(), None),
            target: Target::parse("vps").unwrap(),
            near: Near::Socket("/x".into()),
            remote: "/y".into(),
            wake: Default::default(),
        };
        let prohibited = job
            .reason(&["channel 2: open failed: administratively prohibited: open failed".into()]);
        assert_eq!(
            prohibited.words,
            "vps does not allow forwarding (sshd_config)"
        );
        assert!(prohibited.about_forwarding);
        let closed = job.reason(&["Connection closed by 127.0.0.1 port 2222".into()]);
        assert_eq!(
            closed.words,
            "vps is not answering: Connection closed by 127.0.0.1 port 2222"
        );
        assert!(!closed.about_forwarding);
        let silent = job.reason(&[]);
        assert_eq!(silent.words, "vps is not answering");
        assert!(!silent.about_forwarding);
        let said = job.reason(&["Could not request local forwarding.".into()]);
        assert_eq!(
            said.words,
            "vps is not answering: Could not request local forwarding."
        );
        assert!(said.about_forwarding);
        let named = Job {
            target: Target::parse("forwarding").unwrap(),
            ..job
        };
        let down = named.reason(&["Connection closed".into()]);
        assert_eq!(down.words, "forwarding is not answering: Connection closed");
        assert!(
            !down.about_forwarding,
            "the computer's name is not ssh's words"
        );
    }
}
