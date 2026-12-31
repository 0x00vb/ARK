//! A long task never loses its goal (ADR 0050). Many steps with large results under a small
//! request budget drop old rounds; every request the model gets still holds the goal, what the
//! person said while it ran, and a ledger of what the dropped steps did. A vendor session that
//! rotates starts from such a request, so it gets them too.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ark_core::{ActionDescriptor, ArtifactKind, RiskTier};
use ark_model::session::{Base, Delta, SessionBackend, SessionPolicy, SubscriptionRuntime};
use ark_model::{Completion, Message, MockProvider, Provider, ToolCall, ToolDef, Usage};
use ark_runtime::session::Goal;
use ark_runtime::{
    AgentProfile, ApprovalDecision, ApprovalGate, ApprovalRequest, Approver, DistillerSet, Engine,
    Harness, HarnessEvent, ModelRouter, Steering,
};
use ark_tools::{ActionOutput, Adapter, ProducedArtifact, Registry, RunCtx};
use serde_json::json;

const REQUEST: &str =
    "On the editor file, support syntax highlighting according to the user's theme";
const STEER: &str = "use the theme's own colour tokens, not new ones";
const CALLS: usize = 80;

/// `docs.read`: a page of about 1,500 tokens.
struct Docs;

#[async_trait::async_trait]
impl Adapter for Docs {
    fn name(&self) -> &str {
        "docs"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![
            ActionDescriptor::new("docs.read", "read a page", RiskTier::Read),
            ActionDescriptor::new("docs.write", "write a page", RiskTier::Mutate),
        ]
    }
    async fn run(
        &self,
        _a: &str,
        i: serde_json::Value,
        _c: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let page = i["path"].as_str().unwrap_or("").to_string();
        if _a == "docs.write" {
            return Ok(ActionOutput::json(json!({ "saved": page })).with_artifact(
                ProducedArtifact::bytes(ArtifactKind::Text, page.clone(), b"tokens".to_vec())
                    .at(page),
            ));
        }
        Ok(ActionOutput::json(json!({
            "path": page,
            "body": format!("{page}: {}", "const token = theme.colour; ".repeat(200)),
        })))
    }
}

/// The page whole, as a file read gives a model its text.
fn profile() -> AgentProfile {
    profile_told("")
}

fn profile_told(instructions: &str) -> AgentProfile {
    AgentProfile::builder()
        .instructions(instructions)
        .core_actions(["docs.read", "docs.write"])
        .distillers(DistillerSet::with_common().with(Arc::new(
            |a: &str, out: &serde_json::Value| {
                (a == "docs.read").then(|| {
                    (
                        out["body"].as_str().unwrap_or("").to_string(),
                        vec![out["path"].as_str().unwrap_or("").to_string()],
                    )
                })
            },
        )))
        .build()
}

/// Step `n` of the scripted model: a read of page `n` with its plan, then the answer.
fn step(n: usize) -> Completion {
    step_of(n, CALLS)
}

fn step_of(n: usize, total: usize) -> Completion {
    if n >= total {
        return Completion {
            content: "Highlighting is in place.\n\nThe editor draws it from part3.js.".into(),
            tool_calls: vec![],
            usage: Usage::default(),
        };
    }
    Completion {
        content: format!("Reading web/js/part{n}.js to see how the editor draws."),
        tool_calls: vec![ToolCall {
            id: format!("c{n}"),
            name: "docs.read".into(),
            arguments: json!({ "path": format!("web/js/part{n}.js") }),
        }],
        usage: Usage::default(),
    }
}

fn all_text(messages: &[Message]) -> String {
    messages
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn engine() -> (tempfile::TempDir, Engine, ark_core::ProjectId) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with(dir.path(), Registry::new().with(Arc::new(Docs))).unwrap();
    let project = engine.create_project("editor", "").unwrap().id;
    (dir, engine, project)
}

/// A turn that continues an unfinished one ("cointinue"), 80 large reads under a 6,000 budget,
/// with a message from the person midway.
#[tokio::test]
async fn a_long_task_keeps_its_goal_what_the_person_said_and_what_it_did() {
    let (_dir, engine, project) = engine();
    let steer = Steering::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let (s, c) = (steer.clone(), calls.clone());
    let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(move |_| {
        let n = c.fetch_add(1, Ordering::SeqCst);
        if n == CALLS / 2 {
            s.push(STEER);
        }
        step(n)
    }));
    let mut goal = Goal::new(REQUEST);
    goal.then("cointinue");
    let mut steered = Vec::new();
    let mut dropped = 0;
    let out = Harness::new(ModelRouter::single(model.clone() as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .budget(6_000)
        .max_steps(CALLS + 5)
        .goal(Some(goal))
        .steering(Some(steer))
        .ask(&engine, &profile(), &project, "cointinue", |e| match e {
            HarnessEvent::Steered { text, .. } => steered.push(text),
            HarnessEvent::Context { report } => dropped = dropped.max(report.compressed_rounds),
            _ => {}
        })
        .await
        .unwrap();
    assert_eq!(
        out.answer,
        "Highlighting is in place.\n\nThe editor draws it from part3.js."
    );
    assert_eq!(steered, [STEER]);
    assert!(dropped > 60, "most rounds were dropped: {dropped}");

    let requests = model.recorded();
    assert_eq!(requests.len(), CALLS + 1);
    let mut steer_seen_from = None;
    for (i, r) in requests.iter().enumerate() {
        let text = all_text(&r.messages);
        assert!(text.contains(REQUEST), "request {i} lost the goal");
        assert!(
            text.contains("cointinue"),
            "request {i} lost the person's newest message"
        );
        assert!(
            r.messages[0].content.contains(REQUEST),
            "request {i}: the goal is the first message"
        );
        if steer_seen_from.is_none() && text.contains(STEER) {
            steer_seen_from = Some(i);
        }
        if let Some(from) = steer_seen_from {
            let tail = &r.messages.last().unwrap().content;
            assert!(
                tail.contains(STEER),
                "request {i}: what the person said stays after its round is dropped (seen from {from})"
            );
        }
        if i > 10 {
            assert!(
                text.contains("[Earlier steps of this task"),
                "request {i} has no ledger"
            );
            // The ledger names the reads it stands for.
            assert!(text.contains("docs.read path=web/js/part"), "request {i}");
            assert!(
                text.contains("Your last note in those steps"),
                "request {i}"
            );
        }
    }
    assert!(
        steer_seen_from.is_some(),
        "the person's message reached the model"
    );
    let state = engine
        .store
        .get_research_state(&project, "")
        .unwrap()
        .unwrap();
    assert_eq!(
        state.goal, REQUEST,
        "the research state's goal is the request"
    );
    let peak = model.peak_prompt_tokens();
    assert!(
        peak < 6_000 + 3_000,
        "requests stay near the budget: {peak}"
    );
}

/// A vendor session over a scripted backend: it keeps what it was sent and reports the
/// thread's size, so the managed session rotates; every new vendor session must start with
/// the goal.
struct Vendor {
    opened: Mutex<Vec<Vec<Message>>>,
    thread: AtomicUsize,
    step: AtomicUsize,
    steps: usize,
    window: Option<u32>,
    /// The thread's size at each call.
    sizes: Mutex<Vec<usize>>,
}

impl Vendor {
    fn reply(&self, sent: u32) -> Completion {
        let size = self.thread.fetch_add(sent as usize, Ordering::SeqCst) + sent as usize;
        self.sizes.lock().unwrap().push(size);
        let mut c = step_of(self.step.fetch_add(1, Ordering::SeqCst), self.steps);
        c.usage = Usage::measured(size as u32, 50);
        c
    }
}

fn tokens(messages: &[Message]) -> u32 {
    messages
        .iter()
        .map(|m| ark_model::estimate_tokens(&m.content) + 4)
        .sum()
}

#[async_trait::async_trait]
impl SessionBackend for Vendor {
    fn label(&self) -> String {
        "vendor".into()
    }
    fn model(&self) -> String {
        "vendor:m".into()
    }
    fn account(&self) -> String {
        "vendor".into()
    }
    fn context_window(&self) -> Option<u32> {
        self.window
    }
    async fn open(
        &self,
        system: &str,
        _tools: &[ToolDef],
        messages: &[Message],
    ) -> ark_model::Result<(String, Completion)> {
        self.opened.lock().unwrap().push(messages.to_vec());
        // With a real window the instructions count in the thread, as a vendor bills them.
        let held = self
            .window
            .map_or(0, |_| ark_model::estimate_tokens(system));
        self.thread.store(held as usize, Ordering::SeqCst);
        let n = self.opened.lock().unwrap().len();
        Ok((format!("v{n}"), self.reply(tokens(messages))))
    }
    async fn resume(
        &self,
        _vendor: &str,
        _base: Base<'_>,
        delta: &Delta,
    ) -> ark_model::Result<Completion> {
        Ok(self.reply(tokens(&delta.messages)))
    }
}

#[tokio::test]
async fn a_vendor_session_that_rotates_starts_from_the_goal() {
    let (_dir, engine, project) = engine();
    let rt = SubscriptionRuntime::builder()
        .policy(SessionPolicy {
            max_context_tokens: 12_000,
            ..Default::default()
        })
        .build();
    let vendor = Arc::new(Vendor {
        opened: Mutex::new(Vec::new()),
        thread: AtomicUsize::new(0),
        step: AtomicUsize::new(0),
        steps: CALLS,
        window: None,
        sizes: Mutex::new(Vec::new()),
    });
    let session = rt.session_with("chat", vendor.clone()).await;
    let out = Harness::new(ModelRouter::single(session as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .budget(6_000)
        .max_steps(CALLS + 5)
        .ask(&engine, &profile(), &project, REQUEST, |_| {})
        .await
        .unwrap();
    assert!(out.answer.starts_with("Highlighting is in place."));
    let opened = vendor.opened.lock().unwrap();
    assert!(
        opened.len() > 3,
        "the vendor session rotated: {}",
        opened.len()
    );
    for (i, messages) in opened.iter().enumerate() {
        assert!(
            messages[0].content.contains(REQUEST),
            "vendor session {i} started without the goal"
        );
        if i > 0 {
            assert!(
                all_text(messages).contains("[Earlier steps of this task"),
                "vendor session {i} started without the ledger"
            );
        }
    }
}

/// What the person added and every file written stay in the request however many steps ago.
#[tokio::test]
async fn a_message_added_and_a_file_written_long_ago_stay_whole() {
    let (_dir, engine, project) = engine();
    let added = format!("{}END-OF-MESSAGE", "keep the theme's tokens. ".repeat(20));
    let steer = Steering::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let (s, c, text) = (steer.clone(), calls.clone(), added.clone());
    let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(move |_| {
        let n = c.fetch_add(1, Ordering::SeqCst);
        if n == 1 {
            s.push(&text);
        }
        let mut reply = step(n);
        if n == 0 {
            reply.tool_calls[0].name = "docs.write".into();
            reply.tool_calls[0].arguments = json!({ "path": "web/js/theme.js" });
        }
        reply
    }));
    Harness::new(ModelRouter::single(model.clone() as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .allow_mutate(true)
        .budget(6_000)
        .max_steps(CALLS + 5)
        .steering(Some(steer))
        .ask(&engine, &profile(), &project, REQUEST, |_| {})
        .await
        .unwrap();
    let requests = model.recorded();
    let last = all_text(&requests[62].messages);
    assert!(last.contains(&added), "the added message was cut: {last}");
    assert!(
        last.contains("web/js/theme.js"),
        "the written file is gone: {last}"
    );
}

/// Request sizes into a reused vendor thread over a long task, with a long system prompt: the
/// instructions and the task head count against the 16k request.
#[tokio::test]
async fn a_long_task_sends_a_vendor_thread_small_requests() {
    let (_dir, engine, project) = engine();
    let rt = SubscriptionRuntime::builder()
        .policy(SessionPolicy::default())
        .build();
    let vendor = Arc::new(Vendor {
        opened: Mutex::new(Vec::new()),
        thread: AtomicUsize::new(0),
        step: AtomicUsize::new(0),
        steps: 200,
        window: Some(200_000),
        sizes: Mutex::new(Vec::new()),
    });
    let session = rt.session_with("chat", vendor.clone()).await;
    let harness = Harness::new(ModelRouter::single(session as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .max_steps(210);
    let budget = harness.request_budget();
    let rules = "Follow the house rules of this project. ".repeat(500);
    let out = harness
        .ask(&engine, &profile_told(&rules), &project, REQUEST, |_| {})
        .await
        .unwrap();
    assert!(out.answer.starts_with("Highlighting is in place."));
    let sizes = vendor.sizes.lock().unwrap();
    let opened = vendor.opened.lock().unwrap();
    let average = sizes.iter().sum::<usize>() / sizes.len();
    let peak = sizes.iter().max().copied().unwrap_or(0);
    println!(
        "budget {budget}; {} calls; average {average} tokens per call; peak {peak}; {} vendor sessions; largest open {}",
        sizes.len(),
        opened.len(),
        opened.iter().map(|m| tokens(m)).max().unwrap_or(0),
    );
    assert_eq!(budget, 16_000);
    assert!(opened.len() > 1, "it rotated");
    assert!(peak <= 100_000, "the thread passed the limit: {peak}");
    for messages in opened.iter() {
        assert!(messages[0].content.contains(REQUEST));
        assert!(tokens(messages) < 16_000, "{}", tokens(messages));
    }
}

/// A small model (an 8k window): the budget is half of it, the goal's request is clipped to
/// fit, and no request the model gets is over its window.
#[tokio::test]
async fn a_small_window_is_never_overrun() {
    let (_dir, engine, project) = engine();
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let model = Arc::new(
        MockProvider::new("small", vec![])
            .with_context_window(8_192)
            .with_fallback(move |_| {
                step(c.fetch_add(1, Ordering::SeqCst).saturating_add(CALLS - 30))
            }),
    );
    let mut goal = Goal::new(format!(
        "{REQUEST}. {}",
        "Keep every existing behaviour. ".repeat(300)
    ));
    for i in 0..12 {
        goal.then(&format!("and also point {i}: {}", "details ".repeat(80)));
    }
    let harness = Harness::new(ModelRouter::single(model.clone() as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .max_steps(40)
        .goal(Some(goal));
    assert_eq!(harness.request_budget(), 4_096, "half the window");
    let out = harness
        .ask(&engine, &profile(), &project, "continue", |_| {})
        .await
        .unwrap();
    assert!(out.answer.starts_with("Highlighting is in place."));
    let peak = model.peak_prompt_tokens();
    assert!(peak < 8_192, "a request went over the window: {peak}");
    let head = &model.recorded()[0].messages[0].content;
    assert!(head.contains(REQUEST), "the request leads, clipped: {head}");
    assert!(head.contains("(+8 earlier messages)"), "{head}");
}

/// A turn that reaches its step limit answers, and says the work may not be done, so the next
/// turn continues its goal.
#[tokio::test]
async fn a_turn_at_its_step_limit_says_it_ran_out() {
    let (_dir, engine, project) = engine();
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(move |r| {
        if r.tools.is_empty() {
            return Completion {
                content: "Here is where I got to.".into(),
                tool_calls: vec![],
                usage: Usage::default(),
            };
        }
        step(c.fetch_add(1, Ordering::SeqCst))
    }));
    let out = Harness::new(ModelRouter::single(model as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .max_steps(3)
        .ask(&engine, &profile(), &project, REQUEST, |_| {})
        .await
        .unwrap();
    assert!(out.ran_out, "the limit ended the work");
    assert!(!out.answer.is_empty());

    let model = Arc::new(MockProvider::new("m", vec![step(CALLS)]));
    let out = Harness::new(ModelRouter::single(model as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .ask(&engine, &profile(), &project, REQUEST, |_| {})
        .await
        .unwrap();
    assert!(!out.ran_out, "its own answer");
}

/// Allows the first question and leaves every later one unanswered.
struct OnceThenSilent(AtomicUsize);

#[async_trait::async_trait]
impl Approver for OnceThenSilent {
    async fn decide(&self, _r: &ApprovalRequest) -> ApprovalDecision {
        match self.0.fetch_add(1, Ordering::SeqCst) {
            0 => ApprovalDecision::AllowOnce,
            _ => ApprovalDecision::Unanswered,
        }
    }
}

fn write(n: usize, path: &str) -> Completion {
    let mut c = step(0);
    c.tool_calls[0] = ToolCall {
        id: format!("w{n}"),
        name: "docs.write".into(),
        arguments: json!({ "path": path }),
    };
    c
}

/// The harness marks what changed and what did not run, so neither is forgotten.
#[tokio::test]
async fn a_change_and_an_unanswered_one_stay_after_their_rounds_are_dropped() {
    let (_dir, engine, project) = engine();
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(move |_| {
        match c.fetch_add(1, Ordering::SeqCst) {
            0 => write(0, "pay.js"),
            1 => write(1, "bill.js"),
            n => step_of(n, 50),
        }
    }));
    let gate = Arc::new(ApprovalGate::new(Arc::new(OnceThenSilent(
        AtomicUsize::new(0),
    ))));
    Harness::new(ModelRouter::single(model.clone() as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .approvals(Some(gate))
        .budget(6_000)
        .max_steps(60)
        .ask(&engine, &profile(), &project, REQUEST, |_| {})
        .await
        .unwrap();
    let last = all_text(&model.recorded().last().unwrap().messages);
    assert!(last.contains("docs.write path=pay.js"), "{last}");
    assert!(last.contains("Nobody answered"), "{last}");
}

#[tokio::test]
async fn ten_long_messages_stay_within_the_budget_and_each_can_be_read() {
    const BUDGET: u32 = 16_000;
    let (_dir, engine, project) = engine();
    let steer = Steering::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let (s, c) = (steer.clone(), calls.clone());
    let model = Arc::new(MockProvider::new("m", vec![]).with_fallback(move |_| {
        let n = c.fetch_add(1, Ordering::SeqCst);
        if (1..=10).contains(&n) {
            s.push(format!("MSG{n}-START {}MSG{n}-END", "word ".repeat(1600)));
        }
        step_of(n, 40)
    }));
    Harness::new(ModelRouter::single(model.clone() as Arc<dyn Provider>))
        .planner(false)
        .critic(false)
        .budget(BUDGET)
        .max_steps(45)
        .steering(Some(steer))
        .ask(&engine, &profile(), &project, REQUEST, |_| {})
        .await
        .unwrap();
    let requests = model.recorded();
    for (i, r) in requests.iter().enumerate() {
        let size = tokens(&r.messages);
        assert!(size <= BUDGET, "request {i}: {size}");
    }
    let last = all_text(&requests.last().unwrap().messages);
    assert!(
        last.contains("web/js/part39.js: const"),
        "the newest result stays"
    );
    let (_, after) = last
        .split_once("get_evidence(invocation=\"")
        .expect("a pointer to the rest");
    let id = after.split_once('"').unwrap().0;
    let kept = engine
        .store
        .resolve_invocation(&project, id)
        .unwrap()
        .unwrap();
    let lines: Vec<&str> = kept.output["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l.as_str())
        .collect();
    assert!(
        lines.iter().all(|l| l.chars().count() <= 400),
        "a read shows each line whole"
    );
    let whole = lines.concat();
    for n in 1..=10 {
        assert!(whole.contains(&format!("MSG{n}-START")), "message {n}");
        assert!(whole.contains(&format!("MSG{n}-END")), "message {n}");
    }
}
