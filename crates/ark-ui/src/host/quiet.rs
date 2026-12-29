//! When the app may restart itself to finish an update without losing anything the person or
//! an agent is doing (ADR 0054, amendment). Quiet is wider than [`Host::busy`]: a restart also
//! waits for a question, a waiting message, a program an agent started, a Terminal with a
//! program in front, a schedule about to run, and the person at work. It never cancels or stops anything: it waits.
//!
//! A restart goes through [`ark_interact::ark_orchestrate::admission`], so nothing starts
//! between the last check and the end of the process.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use ark_interact::ark_orchestrate::admission;
use ark_sdk::prelude::ark_proc;

use super::Host;

/// The person's last key, click or scroll must be older than this.
const INPUT_QUIET_MS: u64 = 2 * 60_000;
/// A schedule due within this runs first, here.
const SCHEDULE_SOON_MS: u64 = 5 * 60_000;
/// The longest a program's command is named.
const NAME_MAX: usize = 40;

/// Why the app is not quiet. The first that holds, in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocker {
    /// A chat turn, an agent's task or a lent model call runs.
    Working,
    /// A question waits for the person.
    Question,
    /// A message waits in a chat's queue.
    Waiting,
    /// A program an agent started still runs: its command.
    Program(String),
    /// A Terminal has a program in front (not an idle prompt): its name.
    Terminal(String),
    /// A schedule is due soon.
    Schedule,
    /// A window saw the person's input a moment ago.
    Typing,
    /// Something the person is in the middle of holds the app open (`ark.updates.hold()`).
    Open,
    /// Work is being admitted at this moment.
    Starting,
}

/// What the windows tell the native side about the person.
#[derive(Default)]
pub(crate) struct Presence {
    input_ms: AtomicU64,
    /// Holds per window, by the window's label.
    holds: Mutex<HashMap<String, usize>>,
}

impl Presence {
    fn typing(&self, now: u64) -> bool {
        let at = self.input_ms.load(Ordering::Relaxed);
        at != 0 && now.saturating_sub(at) < INPUT_QUIET_MS
    }

    fn open(&self) -> bool {
        self.holds.lock().unwrap().values().any(|n| *n > 0)
    }
}

impl Host {
    /// A window saw the person's input.
    pub fn person_input(&self) {
        self.presence
            .input_ms
            .store(ark_os::time::now_ms(), Ordering::Relaxed);
    }

    /// A window takes (`on`) or gives back a hold.
    pub fn hold(&self, window: &str, on: bool) {
        let mut holds = self.presence.holds.lock().unwrap();
        let held = holds.entry(window.to_string()).or_default();
        *held = if on {
            *held + 1
        } else {
            held.saturating_sub(1)
        };
    }

    /// A window's page loaded again or the window closed: its holds are gone.
    pub fn window_gone(&self, window: &str) {
        self.presence.holds.lock().unwrap().remove(window);
    }

    /// What stops a restart now, or `None` when the app is quiet.
    pub fn blocker(&self) -> Option<Blocker> {
        self.blocker_at(ark_os::time::now_ms())
    }

    pub(crate) fn blocker_at(&self, now: u64) -> Option<Blocker> {
        if self.busy() {
            return Some(Blocker::Working);
        }
        let asks = !self.approvals.lock().unwrap().is_empty()
            || self.orchs.list().iter().any(|o| !o.questions().is_empty());
        if asks {
            return Some(Blocker::Question);
        }
        if self.any_queued().unwrap_or(true) {
            return Some(Blocker::Waiting);
        }
        if let Some(program) = self.processes.as_ref().and_then(|p| {
            p.list()
                .into_iter()
                .find(|i| matches!(i.state, ark_proc::State::Running | ark_proc::State::Ready))
        }) {
            return Some(Blocker::Program(ark_os::text::clip(
                &program.command,
                NAME_MAX,
            )));
        }
        if let Some(program) = self.terminals.program_in_front() {
            return Some(Blocker::Terminal(ark_os::text::clip(&program, NAME_MAX)));
        }
        let soon = now + SCHEDULE_SOON_MS;
        let due = self.orchs.list().iter().any(|o| {
            o.schedules()
                .iter()
                .any(|s| s.next_ms().is_some_and(|at| at <= soon))
        });
        if due {
            return Some(Blocker::Schedule);
        }
        if self.presence.typing(now) {
            return Some(Blocker::Typing);
        }
        if self.presence.open() {
            return Some(Blocker::Open);
        }
        None
    }

    /// Run `restart` (it ends the process) only when nothing works, nothing waits for the
    /// person and nothing is being admitted. Otherwise nothing changes and the reason is
    /// returned: the caller asks again later. This never stops or cancels anything.
    pub fn restart_when_quiet(&self, restart: impl FnOnce()) -> Result<(), Blocker> {
        match admission().restart_when(|| self.blocker().is_none(), restart) {
            true => Ok(()),
            false => Err(self.blocker().unwrap_or(Blocker::Starting)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ark_interact::ark_orchestrate::{AgentSpec, TaskSpec, When};
    use ark_interact::App;
    use ark_sdk::prelude::ark_model::{Completion, MockProvider, Usage};
    use ark_sdk::prelude::Ark;
    use serde_json::json;
    use tokio::sync::oneshot;

    use super::*;

    async fn host(dir: &std::path::Path, delay_ms: u64) -> Arc<Host> {
        let provider: Arc<dyn ark_sdk::prelude::ark_model::Provider> = Arc::new(
            MockProvider::new("m", vec![])
                .with_chunk_delay(std::time::Duration::from_millis(delay_ms))
                .with_fallback(|_| Completion {
                    content: "A long, careful answer. ".repeat(40),
                    tool_calls: vec![],
                    usage: Usage::default(),
                }),
        );
        let ark = Ark::builder()
            .store_root(dir)
            .provider(provider)
            .processes(true)
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let app = App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
            Ok(
                ark_interact::ark_orchestrate::Orchestrator::builder(ark, project)
                    .approvals(gate)
                    .build()?,
            )
        });
        crate::ArkUi::new(app).open().await.unwrap().0
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_quiet_app_has_no_blocker() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 1).await;
        assert_eq!(host.blocker(), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_running_turn_blocks_and_a_refused_restart_cancels_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 30).await;
        let mut events = host.subscribe();
        host.call("send", json!({ "text": "tell me about the notes" }))
            .await
            .unwrap();
        assert_eq!(host.blocker(), Some(Blocker::Working));
        let refused = host.restart_when_quiet(|| panic!("restarted while a turn ran"));
        assert_eq!(refused, Err(Blocker::Working));
        let done = loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(30), events.recv())
                .await
                .expect("the turn never ended")
                .unwrap();
            if event["kind"] == "turn_finished" {
                break event;
            }
        };
        assert_eq!(
            (&done["ok"], &done["cancelled"]),
            (&json!(true), &json!(false)),
            "a restart that waits must not stop the turn: {done}"
        );
        assert_eq!(host.blocker(), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_question_that_waits_for_the_person_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 1).await;
        let (reply, _answer) = oneshot::channel();
        host.approvals
            .lock()
            .unwrap()
            .insert(1, (json!({ "request": {}, "session": "s" }), reply));
        assert_eq!(host.blocker(), Some(Blocker::Question));
        host.approvals.lock().unwrap().clear();
        assert_eq!(host.blocker(), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_waiting_in_a_chat_queue_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 1).await;
        // It names no session, so `resume_chat_queues`, which runs as the host opens, leaves it.
        host.engine
            .store
            .transact_records::<_, anyhow::Error>("", |tx| {
                tx.put_record(
                    "chat_queue",
                    "s",
                    &json!({ "items": [{ "text": "hello" }] }),
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(host.blocker(), Some(Blocker::Waiting));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_program_an_agent_started_blocks_and_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 1).await;
        let processes = host.processes.clone().unwrap();
        let started = processes
            .start(
                work.path(),
                &ark_proc::Start {
                    command: "sleep 30".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(host.blocker(), Some(Blocker::Program("sleep 30".into())));
        processes.stop(&started.id).await;
        assert_eq!(host.blocker(), None);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn an_idle_terminal_does_not_block_and_a_program_in_front_does() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 1).await;
        let opened = host
            .terminals
            .open(&host.feed, "p", work.path().to_path_buf(), 80, 24)
            .unwrap();
        until(|| host.blocker().is_none()).await;
        host.terminals
            .write_for("p", &opened.session, "sleep 30\n")
            .unwrap();
        until(|| host.blocker() == Some(Blocker::Terminal("sleep".into()))).await;
        host.terminals
            .write_for("p", &opened.session, "\u{3}")
            .unwrap();
        until(|| host.blocker().is_none()).await;
        host.terminals.close(&opened.session);
    }

    async fn until(mut done: impl FnMut() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("it did not happen");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_schedule_due_within_five_minutes_blocks_and_a_far_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 1).await;
        let orch = host
            .orchs
            .list()
            .into_iter()
            .next()
            .expect("an orchestrator");
        orch.spawn(AgentSpec::new("a")).await.unwrap();
        orch.schedule(
            "a",
            TaskSpec::new("later"),
            When::on_date("2099-01-01", "09:00"),
        )
        .unwrap();
        assert_eq!(host.blocker(), None);
        orch.schedule("a", TaskSpec::new("soon"), When::every_minutes(5))
            .unwrap();
        assert_eq!(host.blocker(), Some(Blocker::Schedule));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_person_at_work_blocks_for_two_minutes_and_a_hold_until_it_is_given_back() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), 1).await;
        host.person_input();
        let now = ark_os::time::now_ms();
        assert_eq!(host.blocker_at(now), Some(Blocker::Typing));
        assert_eq!(host.blocker_at(now + INPUT_QUIET_MS + 1), None);
        host.hold("main", true);
        host.hold("second", true);
        assert_eq!(
            host.blocker_at(now + INPUT_QUIET_MS + 1),
            Some(Blocker::Open)
        );
        host.hold("main", false);
        assert_eq!(
            host.blocker_at(now + INPUT_QUIET_MS + 1),
            Some(Blocker::Open),
            "another window still holds"
        );
        host.window_gone("second");
        assert_eq!(host.blocker_at(now + INPUT_QUIET_MS + 1), None);
    }
}
