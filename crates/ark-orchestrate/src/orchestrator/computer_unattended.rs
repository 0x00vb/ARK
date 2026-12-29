//! The Computer in work nobody watches: an agent in Auto uses apps without a question
//! (ADR 0181), and what must have the person still stops: a screen that asks for a sign-in or a
//! code, a control that deletes, a shortcut that quits.

use std::sync::{Arc, Mutex};

use ark_runtime::guard::{Standing, StandingGrant};
use ark_sdk::prelude::ark_computer::{
    self as computer, signals, Access, ComputerService, Permissions,
};
use serde_json::Value;

use super::Inner;

/// In force for one run of an agent: decides each call of the Computer, and pauses the run when
/// a screen needs the person.
pub(crate) struct ComputerUnattended {
    orch: Arc<Inner>,
    agent: String,
    run: Mutex<RunState>,
}

#[derive(Default)]
struct RunState {
    pause: Option<String>,
    destructive_focus: bool,
}

/// Why a call is never made without the person, if it is one.
fn never(action: &str, input: &Value, destructive_focus: bool) -> Option<String> {
    match action {
        computer::KEYS => {
            let keys = input["keys"].as_str().unwrap_or("");
            if signals::destructive_keys(keys) {
                return Some(format!(
                    "{keys} quits, closes or deletes, so it is never pressed without the person"
                ));
            }
            (destructive_focus && signals::presses_focus(keys)).then(|| {
                "the control in focus deletes, removes or logs out, so it is never pressed without the person".into()
            })
        }
        computer::CLICK | computer::MENU => {
            let target = match action {
                computer::MENU => computer::menu_path(input["path"].as_str().unwrap_or("")).pop(),
                _ => input["name"].as_str().map(|n| n.trim().to_string()),
            }
            .unwrap_or_default();
            signals::destructive(&target).then(|| {
                format!("\"{target}\" deletes, removes or logs out, so it is never pressed without the person")
            })
        }
        _ => None,
    }
}

fn permission_refusal(action: &str, permissions: &Permissions) -> Option<String> {
    if let Access::NotYet(how) = &permissions.accessibility {
        return Some(format!(
            "ARK is not allowed to use apps on this computer. {how}"
        ));
    }
    if matches!(action, computer::SEE | computer::POINT) {
        if let Access::NotYet(how) = &permissions.screen_recording {
            return Some(format!("ARK cannot take pictures of windows. {how}"));
        }
    }
    None
}

impl ComputerUnattended {
    pub(crate) fn new(orch: Arc<Inner>, agent: &str) -> Self {
        Self {
            orch,
            agent: agent.into(),
            run: Mutex::default(),
        }
    }

    fn service(&self) -> Option<&Arc<ComputerService>> {
        self.orch.computer.as_ref()
    }
}

impl StandingGrant for ComputerUnattended {
    fn decide(
        &self,
        action: &str,
        input: &Value,
        _descriptor: &ark_core::ActionDescriptor,
    ) -> Standing {
        let run = self.run.lock().unwrap();
        // The setting is read at every call, so Ask first holds inside a run under way.
        if !self.orch.acts_alone(&self.agent) {
            return Standing::Ask(None);
        }
        if let Some(why) = never(action, input, run.destructive_focus) {
            return Standing::Refuse(why);
        }
        if let Some(reason) = &run.pause {
            return Standing::Ask(Some(reason.clone()));
        }
        if computer::ACTIONS.contains(&action) {
            if let Some(why) = self
                .service()
                .and_then(|c| permission_refusal(action, &c.permissions()))
            {
                return Standing::Refuse(why);
            }
        }
        // A point on the screen has no name, so nothing can tell what it presses.
        if action == computer::POINT {
            let app = input["app"].as_str().unwrap_or("the app");
            return Standing::Ask(Some(format!(
                "Click a place in {app} that has no name to check"
            )));
        }
        Standing::Allow {
            grant: self.agent.clone(),
        }
    }

    fn observed(&self, invocation: &ark_core::Invocation) {
        if !computer::ACTIONS.contains(&invocation.action.as_str())
            || invocation.status != ark_core::InvocationStatus::Ok
            || invocation.output.get("elements").is_none()
        {
            return;
        }
        let mut run = self.run.lock().unwrap();
        run.pause = signals::stop_in_look(&invocation.output).map(|stop| {
            let app = invocation.output["app"].as_str().unwrap_or("The app");
            stop.reason(app)
        });
        run.destructive_focus = signals::destructive_focus(&invocation.output);
    }
}
