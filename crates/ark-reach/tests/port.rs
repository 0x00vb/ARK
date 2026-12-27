//! A tunnel whose end here is a port of 127.0.0.1, as where there are no Unix sockets
//! (Windows). The "computer's" socket is served by the test itself.
//!
//! The first tests use a stand-in `ssh`. The last one uses this system's `ssh` and `sshd` as
//! this user, with keys and configs of its own in a temporary folder:
//! `ARK_TEST_LOCAL_SSHD=1 cargo test -p ark-reach --test port`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use ark_reach::{LocalEnd, Ssh, Target, Tunnel, TunnelState};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UnixListener};

/// Listens on the forwarded port and pipes to the socket, as `ssh -L` does. `quiet` beside it
/// keeps it from saying it is ready.
const STAND_IN: &str = r#"#!/usr/bin/env python3
import os, socket, sys, threading
args = sys.argv[1:]
if "-L" not in args:
    sys.exit(1)
here = os.path.dirname(os.path.abspath(__file__))
_, port, remote = args[args.index("-L") + 1].split(":", 2)
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(port)))
s.listen()
with open(os.path.join(here, "run"), "w") as f:
    f.write("%d %s" % (os.getpid(), port))
if not os.path.exists(os.path.join(here, "quiet")):
    sys.stderr.write("debug1: Entering interactive session.\n")
    sys.stderr.flush()
def pipe(a, b):
    try:
        while True:
            d = a.recv(4096)
            if not d:
                break
            b.sendall(d)
    except OSError:
        pass
    for x in (a, b):
        try:
            x.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
while True:
    c, _ = s.accept()
    r = socket.socket(socket.AF_UNIX)
    try:
        r.connect(remote)
    except OSError:
        c.close()
        continue
    threading.Thread(target=pipe, args=(c, r), daemon=True).start()
    threading.Thread(target=pipe, args=(r, c), daemon=True).start()
"#;

/// The computer's runtime: says whether the request carried the token.
fn serve(socket: &Path) {
    let listener = UnixListener::bind(socket).unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut got = Vec::new();
                let mut chunk = [0u8; 1024];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&chunk[..n]),
                    }
                }
                let yes = String::from_utf8_lossy(&got).contains("Bearer good");
                let body = if yes { "hello yes" } else { "hello no" };
                let answer = format!("HTTP/1.0 200 OK\r\n\r\n{body}");
                let _ = s.write_all(answer.as_bytes()).await;
            });
        }
    });
}

/// What a request on the port answers; empty when the connection just closes.
async fn get(port: u16) -> String {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)).await else {
        return String::new();
    };
    let ask = "GET / HTTP/1.0\r\nHost: 127.0.0.1\r\nAuthorization: Bearer good\r\n\r\n";
    let _ = s.write_all(ask.as_bytes()).await;
    let mut out = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut out))
        .await
        .expect("a connection to the port is answered or closed at once");
    out.split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default()
}

fn port_of(tunnel: &Tunnel) -> u16 {
    match tunnel.local() {
        LocalEnd::Port(p) => *p,
        LocalEnd::Socket(s) => panic!("a socket here: {}", s.display()),
    }
}

async fn wait_state(t: &Tunnel, secs: u64, f: impl Fn(&TunnelState) -> bool) -> TunnelState {
    let mut rx = t.state();
    let s = tokio::time::timeout(Duration::from_secs(secs), rx.wait_for(|s| f(s)))
        .await
        .unwrap_or_else(|_| panic!("state stayed {:?}", t.state().borrow()))
        .unwrap()
        .clone();
    s
}

fn stand_in(dir: &Path) -> Ssh {
    let program = dir.join("ssh");
    std::fs::write(&program, STAND_IN).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    Ssh::new(program, None).key(dir.join("no-key"))
}

#[tokio::test]
async fn a_port_tunnel_drops_and_returns_and_never_hands_its_port_on() {
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let remote = dir.path().join("far.sock");
    serve(&remote);
    let tunnel = Tunnel::open_port(
        &stand_in(dir.path()),
        &Target::parse("vps").unwrap(),
        remote.to_str().unwrap(),
    )
    .unwrap();
    tunnel.wait_up(Duration::from_secs(20)).await.unwrap();
    let port = port_of(&tunnel);
    assert_eq!(tunnel.local().address(), format!("http://127.0.0.1:{port}"));
    assert_eq!(get(port).await, "hello yes");

    let run = std::fs::read_to_string(dir.path().join("run")).unwrap();
    let (pid, theirs) = run.split_once(' ').unwrap();
    let theirs: u16 = theirs.parse().unwrap();
    assert_ne!(theirs, port, "callers never get ssh's own port");
    assert!(Command::new("kill").arg(pid).status().unwrap().success());
    wait_state(&tunnel, 20, |s| matches!(s, TunnelState::Down(_))).await;

    // Another program takes the port `ssh` had: nothing sent here reaches it, and the port
    // callers hold is still this tunnel's, closing each connection at once.
    let squatter = std::net::TcpListener::bind(("127.0.0.1", theirs)).unwrap();
    squatter.set_nonblocking(true).unwrap();
    assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_err());
    assert_eq!(get(port).await, "");
    assert!(
        squatter.accept().is_err(),
        "a token reached another program"
    );

    wait_state(&tunnel, 30, |s| *s == TunnelState::Up).await;
    assert_eq!(port_of(&tunnel), port);
    assert_eq!(get(port).await, "hello yes");
    drop(tunnel);
    for _ in 0..100 {
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("a dropped tunnel keeps its port");
}

#[tokio::test]
async fn a_port_is_not_up_before_ssh_says_it_listens() {
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let remote = dir.path().join("far.sock");
    serve(&remote);
    std::fs::write(dir.path().join("quiet"), "").unwrap();
    let tunnel = Tunnel::open_port(
        &stand_in(dir.path()),
        &Target::parse("vps").unwrap(),
        remote.to_str().unwrap(),
    )
    .unwrap();
    assert!(tunnel.wait_up(Duration::from_secs(3)).await.is_err());
    assert_eq!(*tunnel.state().borrow(), TunnelState::Connecting);
    assert_eq!(get(port_of(&tunnel)).await, "");
}

/// This system's `sshd`, as this user, on a port of 127.0.0.1.
struct Sshd {
    child: Child,
    config: PathBuf,
    port: u16,
}

impl Sshd {
    fn start(config: &Path, port: u16) -> Sshd {
        let child = Command::new("/usr/sbin/sshd")
            .args(["-D", "-e", "-f"])
            .arg(config)
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..200 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Sshd {
            child,
            config: config.to_path_buf(),
            port,
        }
    }

    /// End it and the connections it holds, then start it again.
    fn restart(&mut self) {
        self.stop();
        *self = Sshd::start(&self.config, self.port);
    }

    fn stop(&mut self) {
        // Its sessions are children of it: they are ended first.
        let _ = Command::new("pkill")
            .args(["-P", &self.child.id().to_string()])
            .status();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        self.stop();
    }
}

fn keygen(path: &Path) {
    assert!(Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(path)
        .status()
        .unwrap()
        .success());
}

#[tokio::test]
async fn openssh_forwards_a_port_and_a_socket_to_a_socket() {
    if std::env::var_os("ARK_TEST_LOCAL_SSHD").is_none() {
        eprintln!("skipped: set ARK_TEST_LOCAL_SSHD=1");
        return;
    }
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let d = dir.path().display().to_string();
    keygen(&dir.path().join("host"));
    keygen(&dir.path().join("key"));
    std::fs::copy(dir.path().join("key.pub"), dir.path().join("authorized")).unwrap();
    let sshd_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let server = dir.path().join("sshd_config");
    let base = format!(
        "Port {sshd_port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nAuthorizedKeysFile {d}/authorized\n\
         PidFile {d}/sshd.pid\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n"
    );
    std::fs::write(&server, &base).unwrap();
    let host = std::fs::read_to_string(dir.path().join("host.pub")).unwrap();
    std::fs::write(
        dir.path().join("known"),
        format!("[127.0.0.1]:{sshd_port} {host}"),
    )
    .unwrap();
    let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap();
    let client = dir.path().join("config");
    std::fs::write(
        &client,
        format!(
            "Host here\n HostName 127.0.0.1\n Port {sshd_port}\n User {}\n IdentityFile {d}/key\n IdentitiesOnly yes\n IdentityAgent none\n UserKnownHostsFile {d}/known\n GlobalKnownHostsFile /dev/null\n",
            user.trim()
        ),
    )
    .unwrap();
    let mut sshd = Sshd::start(&server, sshd_port);
    let remote = dir.path().join("far.sock");
    serve(&remote);
    let ssh = Ssh::new("/usr/bin/ssh".into(), Some(client)).key(dir.path().join("no-key"));
    let target = Target::parse("here").unwrap();
    let tunnel = Tunnel::open_port(&ssh, &target, remote.to_str().unwrap()).unwrap();
    tunnel.wait_up(Duration::from_secs(30)).await.unwrap();
    let port = port_of(&tunnel);
    assert_eq!(get(port).await, "hello yes");

    sshd.restart();
    let down = wait_state(&tunnel, 30, |s| matches!(s, TunnelState::Down(_))).await;
    eprintln!("after sshd stopped: {down:?}");
    wait_state(&tunnel, 60, |s| *s == TunnelState::Up).await;
    assert_eq!(get(port).await, "hello yes");
    drop(tunnel);

    let socket = Tunnel::open(
        &ssh,
        &target,
        &dir.path().join("t"),
        remote.to_str().unwrap(),
    )
    .unwrap();
    socket.wait_up(Duration::from_secs(30)).await.unwrap();
    assert!(matches!(socket.local(), LocalEnd::Socket(p) if p.exists()));
    drop(socket);

    let none = Tunnel::open_port(&ssh, &target, "/tmp/ark-no-such.sock").unwrap();
    let why = none.wait_up(Duration::from_secs(30)).await.unwrap_err();
    assert!(why.starts_with("here is not answering"), "{why}");
    drop(none);

    std::fs::write(&server, format!("{base}AllowStreamLocalForwarding no\n")).unwrap();
    sshd.restart();
    let refused = Tunnel::open_port(&ssh, &target, remote.to_str().unwrap()).unwrap();
    let why = refused.wait_up(Duration::from_secs(30)).await.unwrap_err();
    assert_eq!(why, "here does not allow forwarding (sshd_config)");
}
