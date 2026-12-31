//! # ark-proc
//!
//! Project processes (ADR 0041). An agent starts a long-running command in the project folder
//! (a dev server, a watcher, a worker), with the person's own shell and tools, after the person
//! allows it. The person sees every process and its output and can stop it; the window opens
//! a process's page once it is ready.
//!
//! ```text
//! process.start {command, folder, port, open}
//!   -> the program in the person's PATH?   no: acquire_capability installs it (install.rs)
//!   -> $SHELL -c command, own process group, in the project folder
//!   -> output: kept (last 256 KB), sent to windows, scanned for a local address
//!   -> ready: that address (or `port`) answers  -> the window opens `open` in its Browser
//! process.stop  -> SIGTERM to the group, SIGKILL after 5 s
//! quitting      -> every group stopped; a crash leaves running.json, swept at the next start
//! ```
//!
//! Nothing is contained: a process runs as the person. That is what the approval says.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use ark_os::memory::Room;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::sync::{broadcast, watch, Notify};

pub mod install;
pub mod ready;
mod serve;
pub mod shell;
mod tool;

pub use install::Installs;
pub use shell::Shell;
pub use tool::{distill, state_of, ProcessTool, LIST, START, STOP};

/// Output kept per process, for the window and the agent.
const KEEP: usize = 256 * 1024;
/// Ended processes that no task holds, kept in the list: of one owner, and of everyone.
const KEEP_ENDED: usize = 8;
const KEEP_ENDED_ALL: usize = 40;
/// From SIGTERM to SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(5);
/// While the runtime closes ([`Processes::closing`]): how much longer a call waits for its
/// command to end by itself, and how long a command has after SIGTERM before SIGKILL.
const CLOSING_WAIT: Duration = Duration::from_millis(1500);
const CLOSING_GRACE: Duration = Duration::from_secs(1);
/// The record of running processes, for the sweep after a crash.
const RUNNING: &str = "running.json";
/// Commands ARK's end stopped, each kept until the chat that started it is told.
const LOST: &str = "lost.json";
/// The newest ones kept, for chats that never run again.
const KEEP_LOST: usize = 50;

/// Where a process is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Started; no address answers yet (or it serves none).
    Running,
    /// Its address answers.
    Ready,
    /// Ended on its own.
    Exited,
    /// Stopped by the agent, the person or ARK quitting.
    Stopped,
}

/// A process as the agent and the window see it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Info {
    pub id: String,
    pub command: String,
    /// The project folder.
    pub project: String,
    /// The folder inside it, `""` for the project folder itself.
    pub folder: String,
    pub state: State,
    /// The local address it serves, once seen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The exit code, once it ended on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    pub pid: u32,
    /// RFC 3339.
    pub started: String,
}

/// What windows are told.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Started {
        process: Info,
    },
    Output {
        id: String,
        data: String,
    },
    /// Ready, exited or stopped. `open`: the address the window shows in its Browser.
    Changed {
        process: Info,
        #[serde(skip_serializing_if = "Option::is_none")]
        open: Option<String>,
    },
}

/// What a start asks for.
#[derive(Clone, Debug, Default)]
pub struct Start {
    pub command: String,
    /// Inside the project folder; `""` for the folder itself.
    pub folder: String,
    /// A port that answers when the process is ready, when its output names none.
    pub port: Option<u16>,
    /// A path (or local address) to show the person once ready.
    pub open: Option<String>,
    /// The chat it is started from. `None`: the person, or ARK.
    pub owner: Option<String>,
    /// What it is started for: its result is kept while that lasts.
    pub by: By,
}

/// Who asked for a process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum By {
    /// Nobody whose end is told: the person, ARK, or work that is over.
    #[default]
    NoTask,
    /// A task, until it ends ([`Processes::task_ended`]).
    Task(String),
    /// A chat's turn, until a later turn of that chat starts a command.
    Turn(String),
}

/// Drop the oldest ended processes that nobody holds, past what the list keeps.
fn trim(procs: &mut Vec<Arc<Proc>>) {
    let owners: HashSet<Option<String>> = procs.iter().map(|p| p.owner.clone()).collect();
    for owner in owners {
        forget(procs, KEEP_ENDED, |p| p.owner == owner);
    }
    forget(procs, KEEP_ENDED_ALL, |_| true);
}

/// Drop the oldest ended ones among `these` that nobody holds, past the `keep` newest.
fn forget(procs: &mut Vec<Arc<Proc>>, keep: usize, these: impl Fn(&Proc) -> bool) {
    let ended = |p: &Proc| these(p) && !p.running() && !p.held();
    let mut drop = procs
        .iter()
        .filter(|p| ended(p))
        .count()
        .saturating_sub(keep);
    procs.retain(|p| {
        let goes = drop > 0 && ended(p);
        drop -= usize::from(goes);
        !goes
    });
}

/// Why a start did not start anything.
#[derive(Debug)]
pub enum Refused {
    /// The command's program is not in the person's PATH. `install`: what installs it.
    Missing {
        program: String,
        install: Option<String>,
        /// Why the last install of that tool failed (exit, end of its output), when one did.
        failed: Option<String>,
    },
    /// The computer has no memory for another one. `yours`: the same owner's that run.
    Full {
        yours: Vec<String>,
    },
    /// The folder is not inside the project, or does not exist.
    Folder(String),
    Spawn(std::io::Error),
    Empty,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Missing { program, failed: Some(why), .. } => write!(
                f,
                "`{program}` is not installed on this computer. ARK tried to install it and it failed: {why} Do not retry it on your own: tell the person what failed and what is missing. Call acquire_capability again only if the person says the cause is fixed."
            ),
            Refused::Missing { program, install: Some(id), .. } => write!(
                f,
                "`{program}` is not installed on this computer. Call acquire_capability with need \"{id}\": it asks the person to install it. Then start the process again."
            ),
            Refused::Missing { program, install: None, .. } if program.contains('/') => write!(
                f,
                "there is no program at `{program}` from the folder this ran in. Correct the path, or `folder`."
            ),
            Refused::Missing { program, install: None, .. } => write!(
                f,
                "`{program}` is not installed on this computer, and ARK does not know how to install it. Tell the person what is missing."
            ),
            Refused::Full { yours } if yours.is_empty() => write!(
                f,
                "this computer has no memory free for another command: try again in a minute, and do not stop one you did not start"
            ),
            Refused::Full { yours } => write!(
                f,
                "this computer has no memory free for another command: wait for one of yours to end ({}; process.list with its id and `wait`), stop one you no longer need, or try again in a minute",
                yours.join(", ")
            ),
            Refused::Folder(why) => write!(f, "{why}"),
            Refused::Spawn(e) => write!(f, "could not start: {e}"),
            Refused::Empty => write!(f, "`command` is the command line to run"),
        }
    }
}

/// One process.
struct Proc {
    id: String,
    command: String,
    root: PathBuf,
    folder: String,
    owner: Option<String>,
    /// Everyone who asked for it and has not stopped since.
    asked: Mutex<Vec<By>>,
    pid: u32,
    started: SystemTime,
    port: Option<u16>,
    open: Option<String>,
    st: Mutex<ProcState>,
    changed: Notify,
}

struct ProcState {
    state: State,
    url: Option<(String, u16)>,
    code: Option<i32>,
    log: VecDeque<u8>,
    /// Bytes of a character cut at the end of the last chunk.
    carry: Vec<u8>,
}

impl Proc {
    fn info(&self) -> Info {
        let st = self.st.lock().unwrap();
        Info {
            id: self.id.clone(),
            command: self.command.clone(),
            project: self.root.display().to_string(),
            folder: self.folder.clone(),
            state: st.state.clone(),
            url: st.url.as_ref().map(|(u, _)| u.clone()),
            code: st.code,
            pid: self.pid,
            started: rfc3339(self.started),
        }
    }

    fn running(&self) -> bool {
        matches!(self.st.lock().unwrap().state, State::Running | State::Ready)
    }

    /// Whether a task or a turn may still ask for its result.
    fn held(&self) -> bool {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .any(|by| *by != By::NoTask)
    }

    /// The kept output as text, without colour codes, and whether its start is still there.
    fn text(&self) -> (String, bool) {
        let st = self.st.lock().unwrap();
        let bytes: Vec<u8> = st.log.iter().copied().collect();
        let text = ready::plain(&String::from_utf8_lossy(&bytes));
        (text, bytes.len() < KEEP)
    }
}

struct Inner {
    dir: PathBuf,
    /// What says how many more fit ([`Processes::room`]).
    room: Room,
    shell: Shell,
    procs: Mutex<Vec<Arc<Proc>>>,
    events: broadcast::Sender<Event>,
    next: AtomicU64,
    /// Once the runtime closes: until when a call still waits for its command.
    closing: watch::Sender<Option<tokio::time::Instant>>,
    installs: install::Catalog,
    /// The last failed install of each tool, by tool id, until one succeeds.
    install_failures: Mutex<std::collections::HashMap<String, String>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The runtime is going away: nothing it started outlives it.
        let procs = self.procs.lock().unwrap();
        lose(&self.dir, lost_among(&procs));
        for p in procs.iter() {
            if p.running() {
                signal_group(p.pid, Signal::Kill);
            }
        }
        let _ = std::fs::remove_file(self.dir.join(RUNNING));
    }
}

/// [`Processes`] without keeping them alive ([`Processes::downgrade`]).
#[derive(Clone)]
pub struct WeakProcesses(std::sync::Weak<Inner>);

impl WeakProcesses {
    pub fn upgrade(&self) -> Option<Processes> {
        self.0.upgrade().map(|inner| Processes { inner })
    }
}

/// The processes of one runtime. Cheap to clone.
#[derive(Clone)]
pub struct Processes {
    inner: Arc<Inner>,
}

impl Processes {
    /// The service, its records in `dir` (`<store>/processes`), commands run through the
    /// person's shell. Ends what a crashed runtime left running. `None` where ARK cannot stop
    /// a process with everything it started (Windows, for now).
    pub fn open(dir: impl Into<PathBuf>) -> Option<Processes> {
        Processes::with_shell(dir, Shell::person())
    }

    /// [`open`](Processes::open) with a shell the app chose (tests, a server's own setup).
    pub fn with_shell(dir: impl Into<PathBuf>, shell: Shell) -> Option<Processes> {
        if !cfg!(unix) {
            return None;
        }
        let dir = dir.into();
        let _ = std::fs::create_dir_all(&dir);
        sweep(&dir);
        let (events, _) = broadcast::channel(4096);
        Some(Processes {
            inner: Arc::new(Inner {
                dir,
                room: Arc::new(ark_os::memory::room),
                shell,
                procs: Mutex::new(Vec::new()),
                events,
                next: AtomicU64::new(1),
                closing: watch::Sender::new(None),
                installs: install::Catalog::builtin(),
                install_failures: Mutex::new(Default::default()),
            }),
        })
    }

    /// What says how many more fit (default [`ark_os::memory::room`]). Set it before the
    /// service is shared.
    pub fn room(mut self, room: Room) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.room = room;
        }
        self
    }

    /// The task `task` is over: its results join the list's history. A `stopped` one also
    /// stops what only it asked for.
    pub fn task_ended(&self, task: &str, stopped: bool) {
        let ended = By::Task(task.into());
        let mut stop = Vec::new();
        {
            let mut procs = self.inner.procs.lock().unwrap();
            for p in procs.iter() {
                let mut asked = p.asked.lock().unwrap();
                let Some(at) = asked.iter().position(|by| *by == ended) else {
                    continue;
                };
                if !stopped {
                    asked[at] = By::NoTask;
                    continue;
                }
                asked.remove(at);
                if asked.is_empty() {
                    stop.push(p.id.clone());
                }
            }
            trim(&mut procs);
        }
        for id in stop {
            let processes = self.clone();
            tokio::spawn(async move {
                processes.stop(&id).await;
            });
        }
    }

    /// Every event from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    pub fn shell(&self) -> &Shell {
        &self.inner.shell
    }

    /// Why the last install of the tool `id` failed, until an install of it succeeds.
    pub fn install_failure(&self, id: &str) -> Option<String> {
        self.inner.install_failures.lock().unwrap().get(id).cloned()
    }

    /// Keep why an install failed, so a start that needs the tool says it instead of asking again.
    pub fn record_install_failure(&self, id: &str, why: String) {
        self.inner
            .install_failures
            .lock()
            .unwrap()
            .insert(id.to_string(), why);
    }

    pub(crate) fn clear_install_failure(&self, id: &str) {
        self.inner.install_failures.lock().unwrap().remove(id);
    }

    pub(crate) fn installs(&self) -> &install::Catalog {
        &self.inner.installs
    }

    /// Every process, running first, then the ones that ended, newest first.
    pub fn list(&self) -> Vec<Info> {
        let procs = self.inner.procs.lock().unwrap();
        let mut v: Vec<Info> = procs.iter().rev().map(|p| p.info()).collect();
        v.sort_by_key(|i| !matches!(i.state, State::Running | State::Ready));
        v
    }

    /// Processes belonging to exactly one project root. Front-ends use this instead of
    /// filtering after exposing runtime-wide ids.
    pub fn list_for(&self, root: &Path) -> Vec<Info> {
        let procs = self.inner.procs.lock().unwrap();
        let mut v: Vec<Info> = procs
            .iter()
            .rev()
            .filter(|p| p.root == root)
            .map(|p| p.info())
            .collect();
        v.sort_by_key(|i| !matches!(i.state, State::Running | State::Ready));
        v
    }

    /// The ports on this computer that running processes of project `root` serve themselves:
    /// the port of their address, when the socket listening there belongs to the process (not
    /// another app that answers on it). What an agent's browser may open (ADR 0046). `root` is
    /// compared as given to [`start`](Processes::start). Asks the system, so call it off the
    /// async threads.
    pub fn serving(&self, root: &Path) -> Vec<u16> {
        let wanted: Vec<(u32, u16)> = self
            .inner
            .procs
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.root == root && p.running())
            .filter_map(|p| Some((p.pid, p.st.lock().unwrap().url.as_ref()?.1)))
            .collect();
        let groups = wanted.iter().map(|(pid, _)| *pid).collect();
        let listening = serve::listeners(&groups);
        let mut ports: Vec<u16> = wanted
            .into_iter()
            .filter(|(pid, port)| listening.contains(&(*port, *pid)))
            .map(|(_, port)| port)
            .collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }

    /// Whether a process started here, in any project, serves `port` itself. `None` where the
    /// system cannot tell. Asks the system, so call it off the async threads.
    pub fn serves(&self, port: u16) -> Option<bool> {
        if !cfg!(any(target_os = "macos", target_os = "linux")) {
            return None;
        }
        let roots: std::collections::HashSet<PathBuf> = self
            .inner
            .procs
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.running())
            .map(|p| p.root.clone())
            .collect();
        Some(roots.iter().any(|root| self.serving(root).contains(&port)))
    }

    /// A handle that does not keep the service alive: what runs is still stopped when the
    /// runtime goes away, and the handle then gives nothing.
    pub fn downgrade(&self) -> WeakProcesses {
        WeakProcesses(Arc::downgrade(&self.inner))
    }

    pub fn get(&self, id: &str) -> Option<Info> {
        self.find(id).map(|p| p.info())
    }

    /// The end of a process's output (up to `chars` characters), without colour codes.
    pub fn output(&self, id: &str, chars: usize) -> Option<String> {
        self.find(id)
            .map(|p| ark_tools::clip::tail(&p.text().0, chars))
    }

    /// [`output`](Processes::output) for an agent: a cut end says so.
    pub fn marked_output(&self, id: &str, chars: usize) -> Option<String> {
        self.find(id).map(|p| {
            let (text, whole) = p.text();
            ark_tools::clip::marked_tail(&text, chars, whole)
        })
    }

    /// The output of a command that has ended: its start and its end. Only the end when
    /// the start is no longer kept, so that line numbers are never wrong.
    pub fn result(&self, id: &str, chars: usize) -> Option<String> {
        self.find(id).map(|p| match p.text() {
            (text, true) => ark_tools::clip::ends(&text, chars),
            (text, false) => ark_tools::clip::marked_tail(&text, chars, false),
        })
    }

    /// Everything kept of a process's output, as it was written (for a terminal view).
    pub fn raw_output(&self, id: &str) -> Option<String> {
        let p = self.find(id)?;
        let st = p.st.lock().unwrap();
        let bytes: Vec<u8> = st.log.iter().copied().collect();
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Kept output only when `id` belongs to `root`.
    pub fn raw_output_for(&self, root: &Path, id: &str) -> Option<String> {
        let p = self.find(id)?;
        if p.root != root {
            return None;
        }
        let st = p.st.lock().unwrap();
        let bytes: Vec<u8> = st.log.iter().copied().collect();
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn find(&self, id: &str) -> Option<Arc<Proc>> {
        self.inner
            .procs
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.id == id)
            .cloned()
    }

    /// The running process with this command in this folder, if one is.
    pub fn running_like(&self, root: &Path, folder: &str, command: &str) -> Option<Info> {
        self.like(root, folder, command).map(|p| p.info())
    }

    fn like(&self, root: &Path, folder: &str, command: &str) -> Option<Arc<Proc>> {
        self.inner
            .procs
            .lock()
            .unwrap()
            .iter()
            .find(|p| {
                p.root == root && p.folder == folder && p.command == command.trim() && p.running()
            })
            .cloned()
    }

    /// A new turn of a chat: what its earlier turns asked for is theirs no more.
    fn end_turns(&self, owner: &Option<String>, now: &By) {
        for p in self.inner.procs.lock().unwrap().iter() {
            if p.owner != *owner {
                continue;
            }
            for by in p.asked.lock().unwrap().iter_mut() {
                if matches!(by, By::Turn(_)) && by != now {
                    *by = By::NoTask;
                }
            }
        }
    }

    /// Start a process in `root` (the project folder). Answers at once; [`Processes::settle`]
    /// waits for it to be ready.
    pub async fn start(&self, root: &Path, req: &Start) -> Result<Info, Refused> {
        let command = req.command.trim().to_string();
        if command.is_empty() {
            return Err(Refused::Empty);
        }
        let folder = clean_folder(&req.folder);
        let cwd = inside(root, &folder)?;
        if matches!(req.by, By::Turn(_)) {
            self.end_turns(&req.owner, &req.by);
        }
        if let Some(same) = self.like(root, &folder, &command) {
            let mut asked = same.asked.lock().unwrap();
            if !asked.contains(&req.by) {
                asked.push(req.by.clone());
            }
            drop(asked);
            return Ok(same.info());
        }
        if (self.inner.room)() <= 0 {
            let procs = self.inner.procs.lock().unwrap();
            let yours = procs
                .iter()
                .filter(|p| p.running() && p.owner == req.owner)
                .map(|p| p.id.clone())
                .collect();
            return Err(Refused::Full { yours });
        }
        let env = self.inner.shell.env().await;
        if let Some(program) = shell::program_of(&command) {
            if Shell::find(&program, &env, &cwd).is_none() {
                let install = self
                    .inner
                    .installs
                    .for_program(&program)
                    .map(|t| t.id.clone());
                let failed = install.as_ref().and_then(|id| self.install_failure(id));
                return Err(Refused::Missing {
                    program,
                    install,
                    failed,
                });
            }
        }
        self.spawn(root, folder, cwd, command, env, req).await
    }

    async fn spawn(
        &self,
        root: &Path,
        folder: String,
        cwd: PathBuf,
        command: String,
        env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
        req: &Start,
    ) -> Result<Info, Refused> {
        let mut cmd = tokio::process::Command::new(self.inner.shell.program());
        cmd.arg("-c")
            .arg(&command)
            .current_dir(&cwd)
            .env_clear()
            .envs(env)
            .env(ark_os::process::CHILD_MARKER, "1")
            // A server opens no browser of its own: the window shows its page.
            .env("BROWSER", "none")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().map_err(Refused::Spawn)?;
        let pid = child.id().unwrap_or(0);
        let n = self.inner.next.fetch_add(1, Ordering::Relaxed);
        let proc = Arc::new(Proc {
            id: format!("p{n}"),
            command,
            root: root.to_path_buf(),
            folder,
            owner: req.owner.clone(),
            asked: Mutex::new(vec![req.by.clone()]),
            pid,
            started: SystemTime::now(),
            port: req.port,
            open: req.open.clone().filter(|o| !o.trim().is_empty()),
            st: Mutex::new(ProcState {
                state: State::Running,
                url: None,
                code: None,
                log: VecDeque::new(),
                carry: Vec::new(),
            }),
            changed: Notify::new(),
        });
        {
            let mut procs = self.inner.procs.lock().unwrap();
            procs.push(proc.clone());
            trim(&mut procs);
        }
        self.record();
        let _ = self.inner.events.send(Event::Started {
            process: proc.info(),
        });

        let events = self.inner.events.clone();
        let readers = [
            child.stdout.take().map(|s| self.read(proc.clone(), s)),
            child.stderr.take().map(|s| self.read(proc.clone(), s)),
        ];
        // The tasks hold the service weakly: when the runtime drops it, `Drop` ends what runs.
        let weak = Arc::downgrade(&self.inner);
        let p = proc.clone();
        tokio::spawn(async move {
            let status = child.wait().await;
            // The output a process wrote before it ended belongs to it.
            for r in readers.into_iter().flatten() {
                let _ = r.await;
            }
            let ended = {
                let mut st = p.st.lock().unwrap();
                if st.state != State::Stopped {
                    st.state = State::Exited;
                    st.code = status.ok().and_then(|s| s.code());
                }
                st.state.clone()
            };
            // The shell ended; anything it left behind in its group goes with it.
            signal_group(p.pid, Signal::Kill);
            tracing::debug!("process {} ({}) {:?}", p.id, p.command, ended);
            p.changed.notify_waiters();
            if let Some(inner) = weak.upgrade() {
                Processes { inner }.record();
            }
            let _ = events.send(Event::Changed {
                process: p.info(),
                open: None,
            });
        });
        tokio::spawn(watch_ready(self.inner.events.clone(), proc.clone()));
        Ok(proc.info())
    }

    /// Read one stream into the process's output until it closes.
    fn read<R>(&self, p: Arc<Proc>, mut stream: R) -> tokio::task::JoinHandle<()>
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
    {
        let events = self.inner.events.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 8192];
            loop {
                let n = match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let text = {
                    let mut st = p.st.lock().unwrap();
                    st.log.extend(&buf[..n]);
                    let over = st.log.len().saturating_sub(KEEP);
                    st.log.drain(..over);
                    let mut bytes = std::mem::take(&mut st.carry);
                    bytes.extend_from_slice(&buf[..n]);
                    let (text, carry) = utf8_prefix(bytes);
                    st.carry = carry;
                    if st.url.is_none() {
                        let seen: Vec<u8> = st.log.iter().rev().take(8192).rev().copied().collect();
                        st.url =
                            ready::local_address(&ready::plain(&String::from_utf8_lossy(&seen)));
                    }
                    text
                };
                p.changed.notify_waiters();
                if !text.is_empty() {
                    let _ = events.send(Event::Output {
                        id: p.id.clone(),
                        data: text,
                    });
                }
            }
        })
    }

    /// Wait up to `wait` for a process to be ready or to end; its state then.
    pub async fn settle(&self, id: &str, wait: Duration) -> Option<Info> {
        let p = self.find(id)?;
        self.wait_while(&p, wait, || {
            matches!(p.st.lock().unwrap().state, State::Running)
        })
        .await;
        Some(p.info())
    }

    /// Wait up to `wait` for a process to end; its state then.
    pub async fn wait_end(&self, id: &str, wait: Duration) -> Option<Info> {
        let p = self.find(id)?;
        self.wait_while(&p, wait, || p.running()).await;
        Some(p.info())
    }

    /// Wait up to `wait` while `going`, and no longer than a closing runtime allows.
    async fn wait_while(&self, p: &Proc, wait: Duration, going: impl Fn() -> bool) {
        let mut closing = self.inner.closing.subscribe();
        let mut deadline = tokio::time::Instant::now() + wait;
        loop {
            let notified = p.changed.notified();
            if !going() {
                return;
            }
            if let Some(last) = *closing.borrow_and_update() {
                deadline = deadline.min(last);
            }
            tokio::select! {
                _ = notified => {}
                _ = closing.changed() => {}
                _ = tokio::time::sleep_until(deadline) => return,
            }
        }
    }

    /// The runtime is closing. A call that waits for a command gives it a moment to end by
    /// itself, then answers that it still runs: [`stop_all`](Processes::stop_all) ends it, so
    /// waiting longer gains nothing.
    pub fn closing(&self) {
        let last = tokio::time::Instant::now() + CLOSING_WAIT;
        self.inner.closing.send_replace(Some(last));
    }

    /// Stop a process and everything it started: SIGTERM, then SIGKILL after a grace.
    /// `None` when there is no such process.
    pub async fn stop(&self, id: &str) -> Option<Info> {
        self.stop_within(id, STOP_GRACE).await
    }

    async fn stop_within(&self, id: &str, grace: Duration) -> Option<Info> {
        let p = self.find(id)?;
        if !p.running() {
            return Some(p.info());
        }
        p.st.lock().unwrap().state = State::Stopped;
        signal_group(p.pid, Signal::Term);
        let deadline = tokio::time::Instant::now() + grace;
        while group_alive(p.pid) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        signal_group(p.pid, Signal::Kill);
        self.record();
        p.changed.notify_waiters();
        let _ = self.inner.events.send(Event::Changed {
            process: p.info(),
            open: None,
        });
        Some(p.info())
    }

    /// Stop `id` only when it belongs to `root`.
    pub async fn stop_for(&self, root: &Path, id: &str) -> Option<Info> {
        if self.find(id).is_none_or(|p| p.root != root) {
            return None;
        }
        self.stop(id).await
    }

    /// Stop every running process (the runtime is stopping).
    pub async fn stop_all(&self) {
        let ids: Vec<String> = {
            let procs = self.inner.procs.lock().unwrap();
            lose(&self.inner.dir, lost_among(&procs));
            let running = procs.iter().filter(|p| p.running());
            running.map(|p| p.id.clone()).collect()
        };
        // All at once: one that ignores SIGTERM does not hold the others, or the close.
        let mut stops = tokio::task::JoinSet::new();
        for id in ids {
            let all = self.clone();
            stops.spawn(async move {
                all.stop_within(&id, CLOSING_GRACE).await;
            });
        }
        while stops.join_next().await.is_some() {}
    }

    /// What `owner`'s next run is told, once: its commands that stopped when ARK did.
    pub fn take_lost(&self, owner: &str) -> Option<String> {
        let _one_at_a_time = self.inner.procs.lock().unwrap();
        let (mine, rest): (Vec<Lost>, Vec<Lost>) = read_lost(&self.inner.dir)
            .into_iter()
            .partition(|l| l.owner == owner);
        if mine.is_empty() {
            return None;
        }
        write_lost(&self.inner.dir, &rest);
        let mut note = String::from(
            "ARK closed, and these commands you had started stopped with it. They are not \
             running now and will not finish; start one again if you still need it:",
        );
        for l in mine {
            note.push_str("\n- ");
            note.push_str(&l.command);
        }
        Some(note)
    }

    /// Write the running processes' groups, for the sweep after a crash.
    fn record(&self) {
        let now = SystemTime::now();
        let running: Vec<Record> = self
            .inner
            .procs
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.running())
            .map(|p| Record {
                pid: p.pid,
                command: p.command.clone(),
                owner: p.owner.clone(),
                started: unix(p.started),
                recorded: unix(now),
            })
            .collect();
        let path = self.inner.dir.join(RUNNING);
        if running.is_empty() {
            let _ = std::fs::remove_file(&path);
        } else if let Ok(json) = serde_json::to_vec_pretty(&running) {
            let _ = std::fs::write(&path, json);
        }
    }
}

/// Mark a process ready once its address (or the agent's port) answers.
async fn watch_ready(events: broadcast::Sender<Event>, p: Arc<Proc>) {
    loop {
        let (state, port) = {
            let st = p.st.lock().unwrap();
            (
                st.state.clone(),
                st.url.as_ref().map(|(_, port)| *port).or(p.port),
            )
        };
        if state != State::Running {
            return;
        }
        if let Some(port) = port {
            if ready::answers(port).await {
                let open = {
                    let mut st = p.st.lock().unwrap();
                    if st.state != State::Running {
                        return;
                    }
                    st.state = State::Ready;
                    if st.url.is_none() {
                        st.url = Some((format!("http://localhost:{port}/"), port));
                    }
                    let base = st.url.as_ref().map(|(u, _)| u.clone()).unwrap_or_default();
                    p.open.as_deref().map(|o| ready::with_path(&base, o))
                };
                p.changed.notify_waiters();
                let _ = events.send(Event::Changed {
                    process: p.info(),
                    open,
                });
                return;
            }
        }
        let _ = tokio::time::timeout(Duration::from_millis(250), p.changed.notified()).await;
    }
}

/// A running process's group, as recorded.
#[derive(Serialize, Deserialize)]
struct Record {
    /// The group leader (the shell), whose id is the group's.
    pid: u32,
    command: String,
    /// The chat that started it.
    #[serde(default)]
    owner: Option<String>,
    /// Unix seconds.
    started: u64,
    recorded: u64,
}

/// A command that ARK's end stopped, for the chat that started it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Lost {
    owner: String,
    command: String,
}

/// The running ones a chat started.
fn lost_among(procs: &[Arc<Proc>]) -> Vec<Lost> {
    let running = procs.iter().filter(|p| p.running());
    running
        .filter_map(|p| {
            Some(Lost {
                owner: p.owner.clone()?,
                command: p.command.clone(),
            })
        })
        .collect()
}

fn read_lost(dir: &Path) -> Vec<Lost> {
    std::fs::read(dir.join(LOST))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_lost(dir: &Path, lost: &[Lost]) {
    let path = dir.join(LOST);
    if lost.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if let Ok(json) = serde_json::to_vec_pretty(lost) {
        let _ = std::fs::write(path, json);
    }
}

fn lose(dir: &Path, new: Vec<Lost>) {
    if new.is_empty() {
        return;
    }
    let mut all = read_lost(dir);
    all.retain(|l| !new.contains(l));
    all.extend(new);
    let old = all.len().saturating_sub(KEEP_LOST);
    write_lost(dir, &all[old..]);
}

/// End the groups a runtime that did not stop cleanly left running: only a group whose leader
/// still runs and started when the record says (a reused id is someone else's).
fn sweep(dir: &Path) {
    let path = dir.join(RUNNING);
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    let records: Vec<Record> = serde_json::from_slice(&bytes).unwrap_or_default();
    let lost = records.iter().filter_map(|r| {
        Some(Lost {
            owner: r.owner.clone()?,
            command: r.command.clone(),
        })
    });
    lose(dir, lost.collect());
    for r in records {
        match leader_started(r.pid) {
            Some(started) if started.abs_diff(r.started) <= 2 => {
                tracing::info!(
                    "ending `{}` (group {}), left running by an earlier run",
                    r.command,
                    r.pid
                );
                signal_group(r.pid, Signal::Kill);
            }
            _ => {}
        }
    }
    let _ = std::fs::remove_file(&path);
}

/// When the process `pid` started (unix seconds), if it runs and leads its own group.
fn leader_started(pid: u32) -> Option<u64> {
    let out = std::process::Command::new("ps")
        .args(["-o", "pgid=,etime=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut words = text.split_whitespace();
    let pgid: u32 = words.next()?.parse().ok()?;
    if pgid != pid {
        return None;
    }
    let elapsed = elapsed_secs(words.next()?)?;
    Some(unix(SystemTime::now()).saturating_sub(elapsed))
}

/// `ps`'s elapsed time, `[[dd-]hh:]mm:ss`, in seconds.
fn elapsed_secs(s: &str) -> Option<u64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let parts: Vec<u64> = rest
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let (h, m, sec) = match parts.as_slice() {
        [m, s] => (0, *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    Some(days * 86_400 + h * 3600 + m * 60 + sec)
}

enum Signal {
    Term,
    Kill,
}

fn signal_group(pid: u32, sig: Signal) {
    #[cfg(unix)]
    if pid > 1 {
        let sig = match sig {
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        // SAFETY: killpg only sends a signal; the group is one this service started.
        unsafe {
            libc::killpg(pid as libc::pid_t, sig);
        }
    }
    #[cfg(not(unix))]
    let _ = (pid, sig);
}

fn group_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal 0 checks only that the group exists.
        pid > 1 && unsafe { libc::killpg(pid as libc::pid_t, 0) } == 0
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// `folder` with `/` separators and no leading `./` or `/`.
fn clean_folder(folder: &str) -> String {
    folder
        .trim()
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string()
}

/// The absolute folder for `folder` inside `root`, when it exists and stays inside.
fn inside(root: &Path, folder: &str) -> Result<PathBuf, Refused> {
    let root = root
        .canonicalize()
        .map_err(|e| Refused::Folder(format!("the project folder: {e}")))?;
    let dir = root
        .join(folder)
        .canonicalize()
        .map_err(|_| Refused::Folder(format!("there is no folder `{folder}` in the project")))?;
    if !dir.starts_with(&root) || !dir.is_dir() {
        return Err(Refused::Folder(format!(
            "`{folder}` is not a folder inside the project"
        )));
    }
    Ok(dir)
}

/// The longest valid UTF-8 text at the start of `bytes`, and the bytes of a character cut at
/// the end (invalid bytes in the middle become U+FFFD).
fn utf8_prefix(bytes: Vec<u8>) -> (String, Vec<u8>) {
    match std::str::from_utf8(&bytes) {
        Ok(_) => (String::from_utf8(bytes).unwrap_or_default(), Vec::new()),
        Err(e) if e.error_len().is_none() => {
            let at = e.valid_up_to();
            let carry = bytes[at..].to_vec();
            (String::from_utf8_lossy(&bytes[..at]).into_owned(), carry)
        }
        Err(_) => (String::from_utf8_lossy(&bytes).into_owned(), Vec::new()),
    }
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn rfc3339(t: SystemTime) -> String {
    time::OffsetDateTime::from(t)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_reads_every_form() {
        assert_eq!(elapsed_secs("00:05"), Some(5));
        assert_eq!(elapsed_secs("01:02:03"), Some(3723));
        assert_eq!(elapsed_secs("2-00:00:01"), Some(172_801));
        assert_eq!(elapsed_secs("x"), None);
    }

    #[test]
    fn a_character_cut_between_chunks_waits_for_its_end() {
        let arrow = "➜".as_bytes();
        let mut first = b"Local ".to_vec();
        first.extend_from_slice(&arrow[..1]);
        let (text, carry) = utf8_prefix(first);
        assert_eq!(text, "Local ");
        let mut next = carry;
        next.extend_from_slice(&arrow[1..]);
        assert_eq!(utf8_prefix(next).0, "➜");
    }

    #[test]
    fn a_folder_stays_inside_the_project() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("web")).unwrap();
        assert!(inside(dir.path(), "web").is_ok());
        assert!(inside(dir.path(), "").is_ok());
        assert!(matches!(inside(dir.path(), ".."), Err(Refused::Folder(_))));
        assert!(matches!(
            inside(dir.path(), "nope"),
            Err(Refused::Folder(_))
        ));
        assert_eq!(clean_folder("./web/"), "web");
    }
}
