//! Asking the person before a program is installed for a process (ADR 0041), in their words:
//! "Install Node.js so ARK can run JavaScript projects", with the exact command. A start whose
//! program is missing asks the install first, then the start once.

use std::sync::Arc;

use ark_sdk::prelude::ark_proc::install::Plan;
use ark_sdk::prelude::ark_proc::{Installs, START};
use ark_sdk::prelude::ark_runtime::needs_here;
use ark_sdk::prelude::AcquisitionProvider;
use ark_sdk::prelude::{ApprovalDecision, ApprovalRequest, Approver};

/// How many times one request asks Install: a failed one asks again, and an approver that
/// always says yes must still come to an end.
const ASKS: usize = 3;

/// Words an agent's `acquire_capability` for a program ARK installs; every other question
/// goes to the front-end's approver unchanged. A yes installs here, before the call goes on.
pub struct Installer {
    inner: Arc<dyn Approver>,
    installs: Installs,
}

impl Installer {
    pub fn new(inner: Arc<dyn Approver>, installs: Installs) -> Self {
        Installer { inner, installs }
    }
}

/// `approver`, with installs worded when the app offers processes.
pub(crate) fn wrap(approver: Arc<dyn Approver>, ark: &ark_sdk::Ark) -> Arc<dyn Approver> {
    match ark.processes() {
        Some(p) => Arc::new(Installer::new(approver, Installs::new(p.clone()))),
        None => approver,
    }
}

impl Installer {
    /// The person's answer to installing `plan` with `command`, asked as `request`.
    async fn ask_install(&self, request: &ApprovalRequest, plan: &Plan, command: &str) -> bool {
        let mut ask = request.clone();
        ask.summary = format!(
            "Install {} so ARK can {}. It runs this on your computer, and you can watch it in Processes:\n  {command}",
            plan.tool.label, plan.tool.says
        );
        if let Some(failed) = request.input["failed"].as_str() {
            ask.summary = format!("{failed}\n{}", ask.summary);
        }
        ask.preview = format!("Install {}", plan.tool.label);
        self.inner.decide(&ask).await.allows()
    }

    /// Asks Install and runs it; a failed one asks again, saying what failed. Returns whether
    /// the program is there, or `None` when the person never said yes.
    async fn install(&self, request: &ApprovalRequest, plan: &Plan, command: &str) -> Option<bool> {
        let mut ask = request.clone();
        let mut tried = None;
        for _ in 0..ASKS {
            if !self.ask_install(&ask, plan, command).await {
                break;
            }
            needs_here(Some(&press_install(plan)));
            let done = self.installs.acquire(&plan.tool.id, true).await;
            let now = self.installs.plan(&plan.tool.id).await;
            if now.is_some_and(|p| p.installed) {
                return Some(true);
            }
            tried = Some(false);
            ask.input["failed"] = what_failed(&done.summary).into();
        }
        tried
    }

    /// A start whose program is missing and installable asks Install first, installs it, then
    /// asks the start once. Without this the start is asked, refused, and asked again after
    /// the install.
    async fn start(&self, request: &ApprovalRequest) -> ApprovalDecision {
        let command = request.input["command"].as_str().unwrap_or("");
        let Some(plan) = self.installs.plan_for_command(command).await else {
            return self.inner.decide(request).await;
        };
        let Some(install) = plan.command.clone().filter(|_| !plan.installed) else {
            return self.inner.decide(request).await;
        };
        // The same question an agent's request to install asks: Install or Not now.
        let mut as_install = request.clone();
        as_install.action = "acquire_capability".into();
        as_install.input = serde_json::json!({ "need": plan.tool.id });
        as_install.class = "acquire_capability".into();
        as_install.ask_each_time = true;
        needs_here(Some(&press_install(&plan)));
        match self.install(&as_install, &plan, &install).await {
            None => ApprovalDecision::Deny,
            Some(true) => {
                // Only the start is left to ask, and any device can answer that.
                needs_here(None);
                self.inner.decide(request).await
            }
            // Still missing: the tool refuses the start (the program is not in the PATH) and
            // says so to the agent, so nothing runs that the person did not answer.
            Some(false) => ApprovalDecision::AllowOnce,
        }
    }
}

fn press_install(plan: &Plan) -> String {
    format!(
        "To install {}, press Install in ARK on {}.",
        plan.tool.label,
        ark_os::process::computer_name()
    )
}

/// An install's failure in one line: how it ended, and the last thing it printed.
fn what_failed(summary: &str) -> String {
    match summary.split_once(" The end of its output:\n") {
        Some((how, output)) => {
            let last = output.lines().rev().find(|l| !l.trim().is_empty());
            let last: String = last.unwrap_or_default().chars().take(200).collect();
            format!("{how} {last}").trim_end().to_string()
        }
        None => summary.to_string(),
    }
}

#[async_trait::async_trait]
impl Approver for Installer {
    async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        if request.action == START {
            return self.start(request).await;
        }
        if request.action != "acquire_capability" {
            return self.inner.decide(request).await;
        }
        let need = request.input["need"].as_str().unwrap_or("");
        let Some(plan) = self.installs.plan(need).await else {
            return self.inner.decide(request).await;
        };
        // Nothing to ask: it is there, or there is no way to install it (the agent is told).
        let Some(command) = plan.command.clone().filter(|_| !plan.installed) else {
            return ApprovalDecision::AllowOnce;
        };
        match self.install(request, &plan, &command).await {
            Some(true) => ApprovalDecision::AllowOnce,
            _ => ApprovalDecision::Deny,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Mutex;

    use ark_sdk::prelude::ark_proc::{Processes, Shell};
    use ark_sdk::prelude::RiskTier;

    use super::*;

    /// The person: says `answer` to every question and remembers each question's line.
    struct Person {
        answer: ApprovalDecision,
        asked: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl Approver for Person {
        async fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
            self.asked.lock().unwrap().push(request.preview.clone());
            if request.preview.starts_with("Install") {
                assert_eq!(request.action, "acquire_capability", "asked as an install");
            }
            self.answer
        }
    }

    fn start(command: &str) -> ApprovalRequest {
        ApprovalRequest {
            invocation: None,
            project: None,
            action: "process.start".into(),
            summary: "start a project process".into(),
            risk: RiskTier::Mutate,
            input: serde_json::json!({ "command": command }),
            class: format!("process.start:{command}"),
            preview: format!("Start {command}"),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        }
    }

    /// The yes was given and the install failed: the agent hears that, not that the person said no.
    #[tokio::test]
    async fn a_failed_install_is_told_to_the_agent_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let brew = bin.join("brew");
        std::fs::write(&brew, "#!/bin/sh\necho no space left\nexit 1\n").unwrap();
        std::fs::set_permissions(&brew, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let shell = Shell::fixed("/bin/sh", vec![("PATH".into(), bin.into())]);
        let processes = Processes::with_shell(dir.path().join("processes"), shell).unwrap();
        let person = Arc::new(Person {
            answer: ApprovalDecision::AllowOnce,
            asked: Mutex::default(),
        });
        let installer = Installer::new(person, Installs::new(processes.clone()));
        let mut ask = start("bun");
        ask.action = "acquire_capability".into();
        ask.input = serde_json::json!({ "need": "bun" });

        assert_eq!(installer.decide(&ask).await, ApprovalDecision::Deny);
        // What the runtime then tells the agent.
        let told = Installs::new(processes).acquire("bun", false).await.summary;
        assert!(
            told.contains("Bun was not installed: it ended with exit 1"),
            "{told}"
        );
        assert!(told.contains("no space left"), "{told}");
    }

    /// A Bun project on a computer without Bun: Install is asked first, then Start once.
    #[tokio::test]
    async fn a_missing_program_is_installed_before_the_start_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // `brew install` here puts a `bun` beside it.
        let brew = bin.join("brew");
        std::fs::write(
            &brew,
            format!(
                "#!/bin/sh\nprintf '#!/bin/sh\\n' > '{0}/bun'\n/bin/chmod +x '{0}/bun'\n",
                bin.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&brew, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let shell = Shell::fixed("/bin/sh", vec![("PATH".into(), bin.clone().into())]);
        let processes = Processes::with_shell(dir.path().join("processes"), shell).unwrap();
        let ask = |answer| {
            let person = Arc::new(Person {
                answer,
                asked: Mutex::default(),
            });
            (
                person.clone(),
                Installer::new(person, Installs::new(processes.clone())),
            )
        };

        let (person, installer) = ask(ApprovalDecision::Deny);
        let said = installer.decide(&start("bun run dev")).await;
        assert_eq!(said, ApprovalDecision::Deny);
        assert_eq!(*person.asked.lock().unwrap(), ["Install Bun"]);
        assert!(!bin.join("bun").exists());

        let (person, installer) = ask(ApprovalDecision::AllowOnce);
        let said = installer.decide(&start("bun run dev")).await;
        assert_eq!(said, ApprovalDecision::AllowOnce);
        assert_eq!(
            *person.asked.lock().unwrap(),
            ["Install Bun", "Start bun run dev"]
        );
        assert!(bin.join("bun").exists());

        // Installed now: only the start is asked.
        let (person, installer) = ask(ApprovalDecision::AllowOnce);
        installer.decide(&start("bun run dev")).await;
        assert_eq!(*person.asked.lock().unwrap(), ["Start bun run dev"]);
    }
}
