//! The Computer without a question: one agent's bounded, revocable grant (ADR 0157).
//!
//! The person gives it, from the app's window, for one agent: which apps, which actions, how
//! many sends, until when. A scheduled or automation run of that agent then uses the Computer
//! inside it without asking. Outside it, ADR 0128 holds and the run asks once a turn. Only the
//! person's methods write it; no tool does.

use std::sync::{Arc, Mutex};

use ark_runtime::guard::{Standing, StandingGrant};
use ark_sdk::prelude::ark_computer::{
    self as computer, signals, Access, ComputerService, Permissions,
};
use ark_store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::record::now_ms;
use crate::OrchError;

pub(crate) const RECORD: &str = "computer_unattended";
const SENDS: &str = "computer_sends";
const RUN_SENDS: &str = "computer_run_sends";
const DAY_MS: u64 = 86_400_000;
const MAX_AHEAD_MS: u64 = 90 * DAY_MS;
const MAX_SENDS: u32 = 1000;
const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// What a grant covers when the person names none: not `see` and not `point`, which act on a
/// picture and not on a named control.
pub const DEFAULT_ACTIONS: [&str; 8] = [
    "look", "open", "click", "type", "keys", "scroll", "draft", "send",
];
const ALL_ACTIONS: [&str; 10] = [
    "look", "open", "click", "type", "keys", "scroll", "draft", "send", "see", "point",
];

/// Local days and hours a grant is good for. A window that ends before it starts crosses
/// midnight: it belongs to the day it starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantWindow {
    /// `mon` .. `sun`.
    pub days: Vec<String>,
    /// `HH:MM`, local.
    pub from: String,
    pub to: String,
}

/// One agent's standing permission to use apps on this computer with nobody there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnattendedComputerGrant {
    pub agent: String,
    /// Exact app names.
    pub apps: Vec<String>,
    #[serde(default = "default_actions")]
    pub actions: Vec<String>,
    #[serde(default = "default_per_run")]
    pub sends_per_run: u32,
    #[serde(default = "default_per_day")]
    pub sends_per_day: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<GrantWindow>,
    pub expires_ms: u64,
    #[serde(default)]
    pub created_ms: u64,
}

fn default_actions() -> Vec<String> {
    DEFAULT_ACTIONS.iter().map(|a| a.to_string()).collect()
}
fn default_per_run() -> u32 {
    8
}
fn default_per_day() -> u32 {
    12
}

/// What a run has used so far, and what is on its screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Use {
    pub run_sends: u32,
    pub day_sends: u32,
    /// The control with the keyboard focus deletes, removes or logs out.
    pub destructive_focus: bool,
}

/// What the grant says about one call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Outside the grant: ask as without one.
    Ask(String),
    /// Inside it, but never: a shortcut that quits, a button that deletes, a send over the cap.
    Refuse(String),
}

fn minutes(text: &str) -> Option<u32> {
    let (h, m) = text.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && text.len() == 5).then_some(h * 60 + m)
}

fn action_name(action: &str) -> Option<&str> {
    action.strip_prefix("computer.")
}

impl UnattendedComputerGrant {
    /// Whether a new or changed grant is well formed. `now_ms` is when the person gives it.
    pub fn validate(&self, now_ms: u64) -> Result<(), String> {
        if self.agent.trim().is_empty() {
            return Err("a grant is for one agent".into());
        }
        let apps_ok = |apps: &[String]| {
            !apps.is_empty()
                && apps
                    .iter()
                    .all(|a| !a.trim().is_empty() && a.trim() == a && a.len() <= 100)
        };
        if !apps_ok(&self.apps) || self.apps.len() > 20 {
            return Err("name the apps, one to twenty, by their exact names".into());
        }
        if self.actions.is_empty()
            || self
                .actions
                .iter()
                .any(|a| !ALL_ACTIONS.contains(&a.as_str()))
        {
            return Err(format!("actions are among {}", ALL_ACTIONS.join(", ")));
        }
        if self.sends_per_run == 0
            || self.sends_per_day == 0
            || self.sends_per_run > MAX_SENDS
            || self.sends_per_day > MAX_SENDS
        {
            return Err(format!("sends are between 1 and {MAX_SENDS}"));
        }
        if let Some(window) = &self.window {
            let valid_days =
                !window.days.is_empty() && window.days.iter().all(|d| DAYS.contains(&d.as_str()));
            match (minutes(&window.from), minutes(&window.to)) {
                (Some(from), Some(to)) if valid_days && from != to => {}
                _ => {
                    return Err(
                        "a window has days (mon to sun) and two different times as HH:MM".into(),
                    )
                }
            }
        }
        if self.expires_ms <= now_ms {
            return Err("the grant must end in the future".into());
        }
        if self.expires_ms > now_ms.saturating_add(MAX_AHEAD_MS) {
            return Err("a grant lasts at most 90 days; the person renews it".into());
        }
        Ok(())
    }

    /// Whether `now_ms` is inside the window. No window: always. `offset_secs` is local time's
    /// distance east of UTC.
    pub fn in_window(&self, now_ms: u64, offset_secs: i64) -> bool {
        let Some(window) = &self.window else {
            return true;
        };
        let (Some(from), Some(to)) = (minutes(&window.from), minutes(&window.to)) else {
            return false;
        };
        let local = (now_ms / 1000) as i64 + offset_secs;
        let day = local.div_euclid(86_400);
        let minute = (local.rem_euclid(86_400) / 60) as u32;
        // 1970-01-01 was a Thursday.
        let listed = |days_since_epoch: i64| {
            let name = DAYS[(days_since_epoch + 3).rem_euclid(7) as usize];
            window.days.iter().any(|d| d == name)
        };
        if from < to {
            listed(day) && (from..to).contains(&minute)
        } else {
            (listed(day) && minute >= from) || (listed(day - 1) && minute < to)
        }
    }

    /// Decide one call of the Computer. The one place the grant's limits are applied.
    pub fn check(
        &self,
        action: &str,
        input: &Value,
        now_ms: u64,
        offset_secs: i64,
        used: Use,
    ) -> Decision {
        let ask = |why: &str| Decision::Ask(why.to_string());
        if self.expires_ms <= now_ms {
            return ask("the grant has expired");
        }
        if !self.in_window(now_ms, offset_secs) {
            return ask("outside the grant's hours");
        }
        let Some(name) = action_name(action) else {
            return ask("not a Computer action");
        };
        let app = input["app"].as_str().unwrap_or("").trim();
        if !self.apps.iter().any(|a| a.eq_ignore_ascii_case(app)) {
            return ask("that app is not in the grant");
        }
        // Clearing a staged draft undoes only what `draft` did.
        let listed = if name == "cancel" { "draft" } else { name };
        if !self.actions.iter().any(|a| a == listed) {
            return ask("that action is not in the grant");
        }
        match name {
            "keys" => {
                let keys = input["keys"].as_str().unwrap_or("");
                if signals::destructive_keys(keys) {
                    return Decision::Refuse(format!(
                        "{keys} quits, closes or deletes, so it is never pressed without the person"
                    ));
                }
                if used.destructive_focus && signals::presses_focus(keys) {
                    return Decision::Refuse(
                        "the control in focus deletes, removes or logs out, so it is never pressed without the person".into(),
                    );
                }
            }
            "click" => {
                let target = input["name"].as_str().unwrap_or("");
                if signals::destructive(target) {
                    return Decision::Refuse(format!(
                        "\"{target}\" deletes, removes or logs out, so it is never pressed without the person"
                    ));
                }
            }
            "send" => {
                if used.run_sends >= self.sends_per_run {
                    return Decision::Refuse(format!(
                        "this run already sent {} messages, the most the grant allows a run. Stop and say what was not sent",
                        self.sends_per_run
                    ));
                }
                if used.day_sends >= self.sends_per_day {
                    return Decision::Refuse(format!(
                        "{app} already got {} messages today, the most the grant allows a day. Stop and say what was not sent",
                        self.sends_per_day
                    ));
                }
            }
            _ => {}
        }
        Decision::Allow
    }

    /// The id a call records as what allowed it.
    pub fn id(&self) -> String {
        format!("{}@{}", self.agent, self.created_ms)
    }

    /// Valid now, ignoring the apps and actions of one call: what makes a run of this agent
    /// able to use `once_a_turn` actions at all.
    pub fn is_live(&self, now_ms: u64, offset_secs: i64) -> bool {
        self.expires_ms > now_ms && self.in_window(now_ms, offset_secs)
    }
}

fn record_id(project: &str, agent: &str) -> String {
    format!("{project}/{agent}")
}

/// The stored grant of `agent` in `project`.
pub(crate) fn load(
    store: &Store,
    project: &str,
    agent: &str,
) -> Result<Option<UnattendedComputerGrant>, OrchError> {
    store
        .get_record(RECORD, &record_id(project, agent))?
        .map(serde_json::from_value)
        .transpose()
        .map_err(Into::into)
}

pub(crate) fn save(
    store: &Store,
    project: &str,
    mut grant: UnattendedComputerGrant,
) -> Result<UnattendedComputerGrant, OrchError> {
    let now = now_ms();
    grant.validate(now).map_err(OrchError::NotAllowed)?;
    grant.created_ms = now;
    store.put_record(
        RECORD,
        &record_id(project, &grant.agent),
        project,
        &serde_json::to_value(&grant)?,
    )?;
    Ok(grant)
}

pub(crate) fn revoke(store: &Store, project: &str, agent: &str) -> Result<bool, OrchError> {
    Ok(store.delete_record(RECORD, &record_id(project, agent))?)
}

impl super::Inner {
    /// Whether the person gave `agent` a grant that is in force now.
    pub(super) fn has_live_computer_grant(&self, agent: &str) -> bool {
        let now = now_ms();
        matches!(
            load(&self.engine.store, self.project.id.as_str(), agent),
            Ok(Some(grant)) if grant.is_live(now, local_offset(now))
        )
    }

    /// Before a run nobody watches uses the Computer: the system must already allow it, and
    /// this never shows the system's prompt (ADR 0157).
    pub(super) fn computer_preflight(
        &self,
        tools: &[String],
        grant: &UnattendedComputerGrant,
    ) -> Result<(), String> {
        let now = now_ms();
        let Some(service) = &self.computer else {
            return Ok(());
        };
        let uses_apps = tools
            .iter()
            .any(|t| ark_tools::action_matches(t, computer::LOOK));
        if !grant.is_live(now, local_offset(now)) || !uses_apps || !service.is_on() {
            return Ok(());
        }
        match service.permissions().accessibility {
            Access::Allowed => Ok(()),
            Access::NotYet(how) => Err(format!(
                "ARK is not allowed to use apps on this computer, so this run did not start. {how}"
            )),
        }
    }
}

fn local_offset(now_ms: u64) -> i64 {
    ark_os::time::local_offset((now_ms / 1000) as i64)
}

/// The grant, in force for one agent's run: decides each call of the Computer, counts its
/// sends, and pauses the run when a screen needs the person.
pub(crate) struct ComputerUnattended {
    store: Arc<Store>,
    project: String,
    agent: String,
    /// What the sends of a run are counted under: the first run of a schedule's slot, so the
    /// runs that continue it share one count.
    slot: String,
    computer: Option<Arc<ComputerService>>,
    run: Mutex<RunState>,
}

#[derive(Default)]
struct RunState {
    pause: Option<String>,
    destructive_focus: bool,
}

impl ComputerUnattended {
    pub(crate) fn new(
        store: Arc<Store>,
        project: &str,
        agent: &str,
        slot: &str,
        computer: Option<Arc<ComputerService>>,
    ) -> Self {
        Self {
            store,
            project: project.into(),
            agent: agent.into(),
            slot: slot.into(),
            computer,
            run: Mutex::default(),
        }
    }

    fn day_key(&self, app: &str, now_ms: u64) -> String {
        let day = ((now_ms / 1000) as i64 + local_offset(now_ms)).div_euclid(86_400);
        format!(
            "{}/{}/{}/{day}",
            self.project,
            self.agent,
            app.trim().to_lowercase()
        )
    }

    fn run_key(&self) -> String {
        format!("{}/{}/{}", self.project, self.agent, self.slot)
    }

    fn count_of(value: Option<Value>) -> u32 {
        value
            .and_then(|v| v["count"].as_u64())
            .map_or(0, |n| n as u32)
    }

    /// The sends so far today to `app`, and in this run's slot.
    fn sends_used(&self, app: &str, now_ms: u64) -> Result<(u32, u32), String> {
        let day = self
            .store
            .get_record(SENDS, &self.day_key(app, now_ms))
            .map_err(|e| e.to_string())?;
        let run = self
            .store
            .get_record(RUN_SENDS, &self.run_key())
            .map_err(|e| e.to_string())?;
        Ok((Self::count_of(day), Self::count_of(run)))
    }

    /// Check a send against the caps and count it in one store transaction, so two runs of
    /// one agent cannot both take the last place.
    fn reserve_send(
        &self,
        grant: &UnattendedComputerGrant,
        input: &Value,
        app: &str,
        now_ms: u64,
        destructive_focus: bool,
    ) -> Result<Result<(), Decision>, String> {
        let (day_key, run_key) = (self.day_key(app, now_ms), self.run_key());
        self.store
            .transact_records::<_, ark_store::StoreError>(&self.project, |tx| {
                let day = Self::count_of(tx.get_record(SENDS, &day_key)?);
                let run = Self::count_of(tx.get_record(RUN_SENDS, &run_key)?);
                let used = Use {
                    run_sends: run,
                    day_sends: day,
                    destructive_focus,
                };
                match grant.check(computer::SEND, input, now_ms, local_offset(now_ms), used) {
                    Decision::Allow => {}
                    other => return Ok(Err(other)),
                }
                tx.put_record(
                    SENDS,
                    &day_key,
                    &json!({ "count": day + 1, "agent": self.agent, "app": app, "at_ms": now_ms }),
                )?;
                tx.put_record(
                    RUN_SENDS,
                    &run_key,
                    &json!({ "count": run + 1, "agent": self.agent, "at_ms": now_ms }),
                )?;
                Ok(Ok(()))
            })
            .map_err(|e| e.to_string())
    }

    fn permission_refusal(&self, action: &str, permissions: &Permissions) -> Option<String> {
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
}

impl StandingGrant for ComputerUnattended {
    fn decide(
        &self,
        action: &str,
        input: &Value,
        _descriptor: &ark_core::ActionDescriptor,
    ) -> Standing {
        if !computer::ACTIONS.contains(&action) {
            return Standing::Ask(None);
        }
        let grant = match load(&self.store, &self.project, &self.agent) {
            Ok(Some(grant)) => grant,
            Ok(None) => return Standing::Ask(None),
            Err(error) => return Standing::Refuse(error.to_string()),
        };
        let now = now_ms();
        let run = self.run.lock().unwrap();
        let app = input["app"].as_str().unwrap_or("").trim().to_string();
        let (day_sends, run_sends) = if action == computer::SEND {
            match self.sends_used(&app, now) {
                Ok(used) => used,
                Err(error) => return Standing::Refuse(error),
            }
        } else {
            (0, 0)
        };
        let used = Use {
            run_sends,
            day_sends,
            destructive_focus: run.destructive_focus,
        };
        match grant.check(action, input, now, local_offset(now), used) {
            Decision::Ask(_) => Standing::Ask(run.pause.clone()),
            Decision::Refuse(reason) => Standing::Refuse(reason),
            Decision::Allow => {
                if let Some(reason) = &run.pause {
                    return Standing::Ask(Some(reason.clone()));
                }
                if let Some(permissions) = self.computer.as_ref().map(|c| c.permissions()) {
                    if let Some(reason) = self.permission_refusal(action, &permissions) {
                        return Standing::Refuse(reason);
                    }
                }
                if action == computer::SEND {
                    match self.reserve_send(&grant, input, &app, now, run.destructive_focus) {
                        Ok(Ok(())) => {}
                        Ok(Err(Decision::Refuse(reason))) => return Standing::Refuse(reason),
                        Ok(Err(_)) => return Standing::Ask(run.pause.clone()),
                        Err(error) => return Standing::Refuse(error),
                    }
                }
                Standing::Allow { grant: grant.id() }
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use ark_tools::Adapter;

    const NOON_MONDAY: u64 = 1_767_614_400_000;

    fn grant() -> UnattendedComputerGrant {
        UnattendedComputerGrant {
            agent: "alfred".into(),
            apps: vec!["WhatsApp".into(), "Notes".into()],
            actions: default_actions(),
            sends_per_run: 2,
            sends_per_day: 3,
            window: None,
            expires_ms: NOON_MONDAY + 30 * DAY_MS,
            created_ms: NOON_MONDAY,
        }
    }

    fn windowed(days: &[&str], from: &str, to: &str) -> UnattendedComputerGrant {
        UnattendedComputerGrant {
            window: Some(GrantWindow {
                days: days.iter().map(|d| d.to_string()).collect(),
                from: from.into(),
                to: to.into(),
            }),
            ..grant()
        }
    }

    fn call(g: &UnattendedComputerGrant, action: &str, input: Value, used: Use) -> Decision {
        g.check(action, &input, NOON_MONDAY, 0, used)
    }

    #[test]
    fn the_test_clock_is_a_monday_at_noon() {
        let g = windowed(&["mon"], "12:00", "12:01");
        assert!(g.in_window(NOON_MONDAY, 0));
        assert!(!windowed(&["tue"], "12:00", "12:01").in_window(NOON_MONDAY, 0));
    }

    #[test]
    fn a_call_inside_the_grant_is_allowed() {
        let g = grant();
        for (action, input) in [
            ("computer.look", json!({ "app": "WhatsApp" })),
            (
                "computer.click",
                json!({ "app": "notes", "ref": 2, "name": "New Note" }),
            ),
            ("computer.keys", json!({ "app": "Notes", "keys": "cmd+s" })),
            ("computer.draft", json!({ "app": "WhatsApp" })),
            ("computer.cancel", json!({ "app": "WhatsApp" })),
        ] {
            assert_eq!(
                call(&g, action, input, Use::default()),
                Decision::Allow,
                "{action}"
            );
        }
    }

    #[test]
    fn an_expired_grant_asks() {
        let g = grant();
        let late = g.expires_ms;
        let d = g.check(
            "computer.look",
            &json!({ "app": "Notes" }),
            late,
            0,
            Use::default(),
        );
        assert!(matches!(d, Decision::Ask(_)), "{d:?}");
    }

    #[test]
    fn an_app_or_an_action_outside_the_grant_asks() {
        let g = grant();
        let other = call(
            &g,
            "computer.look",
            json!({ "app": "Mail" }),
            Use::default(),
        );
        assert!(matches!(other, Decision::Ask(_)), "{other:?}");
        for action in [
            "computer.see",
            "computer.point",
            "computer.menu",
            "computer.active_window",
        ] {
            let d = call(&g, action, json!({ "app": "Notes" }), Use::default());
            assert!(matches!(d, Decision::Ask(_)), "{action}: {d:?}");
        }
    }

    #[test]
    fn see_and_point_are_allowed_only_when_listed() {
        let mut g = grant();
        g.actions.push("see".into());
        assert_eq!(
            call(
                &g,
                "computer.see",
                json!({ "app": "Notes" }),
                Use::default()
            ),
            Decision::Allow
        );
        let d = call(
            &g,
            "computer.point",
            json!({ "app": "Notes" }),
            Use::default(),
        );
        assert!(matches!(d, Decision::Ask(_)));
    }

    #[test]
    fn the_hours_of_a_day_window_end_at_its_to_time() {
        let g = windowed(&["mon"], "09:00", "19:00");
        assert!(g.in_window(NOON_MONDAY, 0));
        assert!(
            !g.in_window(NOON_MONDAY + 7 * 3_600_000 + 60_000, 0),
            "19:01"
        );
        assert!(
            !g.in_window(NOON_MONDAY - 3 * 3_600_000 - 60_000, 0),
            "08:59"
        );
        assert!(!g.in_window(NOON_MONDAY + DAY_MS, 0), "tuesday");
        let d = g.check(
            "computer.look",
            &json!({ "app": "Notes" }),
            NOON_MONDAY + DAY_MS,
            0,
            Use::default(),
        );
        assert!(matches!(d, Decision::Ask(_)), "{d:?}");
    }

    #[test]
    fn the_local_offset_moves_the_window() {
        let g = windowed(&["mon"], "09:00", "19:00");
        assert!(!g.in_window(NOON_MONDAY + 8 * 3_600_000, 0), "20:00 utc");
        assert!(
            g.in_window(NOON_MONDAY + 3 * 3_600_000, -3 * 3600),
            "15:00 utc is 12:00 at -03"
        );
        assert!(!g.in_window(NOON_MONDAY + 8 * 3_600_000, 0));
        assert!(
            g.in_window(NOON_MONDAY + 8 * 3_600_000, -3 * 3600),
            "20:00 utc is 17:00 at -03"
        );
        assert!(
            !g.in_window(NOON_MONDAY - 12 * 3_600_000 + 60_000, 3 * 3600),
            "sunday 15:01 local"
        );
    }

    #[test]
    fn a_window_that_crosses_midnight_belongs_to_the_day_it_starts() {
        let g = windowed(&["mon"], "22:00", "06:00");
        let monday = |h: u64, m: u64| NOON_MONDAY - 12 * 3_600_000 + (h * 60 + m) * 60_000;
        assert!(g.in_window(monday(22, 0), 0));
        assert!(g.in_window(monday(23, 59), 0));
        assert!(
            g.in_window(monday(24, 0), 0),
            "tuesday 00:00 is still monday's window"
        );
        assert!(g.in_window(monday(29, 59), 0), "tuesday 05:59");
        assert!(!g.in_window(monday(30, 0), 0), "tuesday 06:00");
        assert!(!g.in_window(monday(21, 59), 0), "monday 21:59");
        assert!(
            !g.in_window(monday(5, 0), 0),
            "monday 05:00 belongs to sunday's window"
        );
        assert!(!g.in_window(monday(48 + 23, 0), 0), "wednesday 23:00");
    }

    #[test]
    fn sends_stop_at_the_cap_of_a_run_and_of_a_day() {
        let g = grant();
        let send = json!({ "app": "WhatsApp", "recipient": "Me", "text": "hi" });
        let used = |run, day| Use {
            run_sends: run,
            day_sends: day,
            destructive_focus: false,
        };
        assert_eq!(
            call(&g, "computer.send", send.clone(), used(1, 2)),
            Decision::Allow
        );
        let per_run = call(&g, "computer.send", send.clone(), used(2, 0));
        assert!(
            matches!(&per_run, Decision::Refuse(why) if why.contains("a run")),
            "{per_run:?}"
        );
        let per_day = call(&g, "computer.send", send, used(0, 3));
        assert!(
            matches!(&per_day, Decision::Refuse(why) if why.contains("a day")),
            "{per_day:?}"
        );
    }

    #[test]
    fn a_shortcut_that_quits_closes_or_deletes_is_refused_inside_the_grant() {
        let g = grant();
        for keys in ["cmd+q", "cmd+w", "cmd+delete"] {
            let d = call(
                &g,
                "computer.keys",
                json!({ "app": "Notes", "keys": keys }),
                Use::default(),
            );
            assert!(matches!(d, Decision::Refuse(_)), "{keys}: {d:?}");
        }
    }

    #[test]
    fn a_button_that_deletes_is_refused_and_so_is_the_key_that_presses_it() {
        let g = grant();
        let d = call(
            &g,
            "computer.click",
            json!({ "app": "WhatsApp", "ref": 2, "name": "Delete chat" }),
            Use::default(),
        );
        assert!(matches!(d, Decision::Refuse(_)), "{d:?}");
        let focused = Use {
            destructive_focus: true,
            ..Use::default()
        };
        let d = call(
            &g,
            "computer.keys",
            json!({ "app": "WhatsApp", "keys": "return" }),
            focused,
        );
        assert!(matches!(d, Decision::Refuse(_)), "{d:?}");
        let d = call(
            &g,
            "computer.keys",
            json!({ "app": "WhatsApp", "keys": "tab" }),
            focused,
        );
        assert_eq!(d, Decision::Allow);
    }

    #[test]
    fn a_grant_is_well_formed_or_refused() {
        let now = NOON_MONDAY;
        assert_eq!(grant().validate(now), Ok(()));
        let bad = |change: fn(&mut UnattendedComputerGrant)| {
            let mut g = grant();
            change(&mut g);
            g.validate(now).unwrap_err()
        };
        bad(|g| g.apps.clear());
        bad(|g| g.apps = vec![" Notes".into()]);
        bad(|g| g.actions = vec!["menu".into()]);
        bad(|g| g.actions.clear());
        bad(|g| g.sends_per_run = 0);
        bad(|g| g.sends_per_day = 5000);
        bad(|g| g.expires_ms = NOON_MONDAY);
        bad(|g| g.expires_ms = NOON_MONDAY + 91 * DAY_MS);
        bad(|g| {
            g.window = Some(GrantWindow {
                days: vec![],
                from: "09:00".into(),
                to: "10:00".into(),
            })
        });
        bad(|g| {
            g.window = Some(GrantWindow {
                days: vec!["mon".into()],
                from: "9:00".into(),
                to: "10:00".into(),
            })
        });
        bad(|g| {
            g.window = Some(GrantWindow {
                days: vec!["mon".into()],
                from: "10:00".into(),
                to: "10:00".into(),
            })
        });
        bad(|g| {
            g.window = Some(GrantWindow {
                days: vec!["monday".into()],
                from: "09:00".into(),
                to: "10:00".into(),
            })
        });
        let mut ninety = grant();
        ninety.expires_ms = now + 90 * DAY_MS;
        assert_eq!(ninety.validate(now), Ok(()));
    }

    fn standing(store: &Arc<Store>, slot: &str) -> ComputerUnattended {
        ComputerUnattended::new(store.clone(), "p", "alfred", slot, None)
    }

    fn live_grant(store: &Store, per_run: u32, per_day: u32) {
        let mut g = UnattendedComputerGrant {
            sends_per_run: per_run,
            sends_per_day: per_day,
            expires_ms: now_ms() + DAY_MS,
            ..grant()
        };
        g.created_ms = now_ms();
        store
            .put_record(RECORD, "p/alfred", "p", &serde_json::to_value(&g).unwrap())
            .unwrap();
    }

    fn send_to(who: &ComputerUnattended) -> Standing {
        let d = ark_core::ActionDescriptor::new(computer::SEND, "send", ark_core::RiskTier::Mutate);
        who.decide(
            computer::SEND,
            &json!({ "app": "WhatsApp", "recipient": "Me", "text": "hi" }),
            &d,
        )
    }

    #[test]
    fn runs_that_continue_one_slot_share_its_send_count() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path()).unwrap());
        live_grant(&store, 2, 50);
        let first = standing(&store, "t-1");
        assert!(matches!(send_to(&first), Standing::Allow { .. }));
        let continued = standing(&store, "t-1");
        assert!(matches!(send_to(&continued), Standing::Allow { .. }));
        let more = standing(&store, "t-1");
        assert!(
            matches!(send_to(&more), Standing::Refuse(why) if why.contains("a run") || why.contains("this run")),
            "a continuation does not get a fresh per-run count"
        );
        assert!(
            matches!(send_to(&standing(&store, "t-9")), Standing::Allow { .. }),
            "another slot counts apart"
        );
    }

    #[test]
    fn parallel_runs_never_send_past_the_day_cap() {
        for round in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(Store::open(dir.path()).unwrap());
            live_grant(&store, 100, 5);
            let start = Arc::new(std::sync::Barrier::new(8));
            let runs: Vec<_> = (0..8)
                .map(|i| {
                    let (store, start) = (store.clone(), start.clone());
                    std::thread::spawn(move || {
                        let who = standing(&store, &format!("t-{i}"));
                        start.wait();
                        matches!(send_to(&who), Standing::Allow { .. })
                    })
                })
                .collect();
            let allowed = runs
                .into_iter()
                .map(|r| r.join().unwrap())
                .filter(|a| *a)
                .count();
            assert_eq!(allowed, 5, "round {round}");
        }
    }

    #[tokio::test]
    async fn no_agent_tool_reaches_the_grant() {
        let dir = tempfile::tempdir().unwrap();
        let ark = ark_sdk::Ark::builder()
            .store_root(dir.path())
            .computer_with(ComputerService::with_screen(Arc::new(
                computer::fake::FakeScreen::new(),
            )))
            .build()
            .unwrap();
        let project = ark.create_project("p", "").unwrap();
        let o = crate::Orchestrator::builder(&ark, &project)
            .build()
            .unwrap();
        let tools = crate::tools::AgentTools {
            orch: o.inner.me.clone(),
            agent: "a".into(),
            task: "t".into(),
            delegates: vec![("b".into(), "role".into())],
            contacts: vec![("b".into(), "title".into())],
            can_create: true,
            schedule: Some(crate::tools::ScheduleOffer {
                schedule: true,
                unschedule: true,
                auto: true,
            }),
            comes_back: true,
            opens_chat: true,
        };
        let mut names: Vec<String> = tools.actions().into_iter().map(|d| d.name).collect();
        let offered = ark_sdk::offered_tools(ark.engine(), ark.per_agent());
        names.extend(offered.actions().into_iter().map(|d| d.name));
        assert!(names.len() > 20, "{names:?}");
        for name in names {
            assert!(
                !name.contains("unattended") && !name.contains("grant"),
                "{name} could reach the grant"
            );
        }
    }
}
