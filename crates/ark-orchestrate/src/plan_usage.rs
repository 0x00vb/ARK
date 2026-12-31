//! How much of each AI plan is used: what the CLIs last reported, when a window runs out at
//! the pace it goes, and who in ARK used it. Nothing is stored for it: the uses are read from
//! the model calls ARK already keeps.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ark_model::accounts::ModelAccount;
use ark_model::{runs_out, SubscriptionUsage, UsageWindow};
use ark_os::time::now_ms;
use ark_store::{KeptModelCall, Store};
use serde::Serialize;

use crate::record::AgentRecord;

const DAY_MS: u64 = 86_400_000;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanUsage {
    /// Today on this computer, in days since 1970 of its local time.
    pub today: i64,
    pub plans: Vec<Plan>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    /// The account: the part of a model spec before `:`.
    pub account: String,
    /// The name the person reads.
    pub name: String,
    /// When the CLI last reported; `None` when it has not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reported_ms: Option<u64>,
    pub windows: Vec<PlanWindow>,
    /// ARK's use of the plan since its longest window began. The shares add up to 100.
    pub uses: Vec<Use>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanWindow {
    #[serde(flatten)]
    pub window: UsageWindow,
    /// When it is used up, in Unix seconds, if that is before it resets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs_out: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Use {
    /// The agent's name; `None` for chats that ran no task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The model, without the account and the effort.
    pub model: String,
    /// The local day, counted as `today` is.
    pub day: i64,
    /// Percent of ARK's use of the plan.
    pub share: f64,
}

/// How long a report is kept: reading 120,000 events takes over 100 ms.
const KEPT: Duration = Duration::from_secs(60);

struct Last {
    store: PathBuf,
    reports: Vec<SubscriptionUsage>,
    at: Instant,
    report: PlanUsage,
}

static LAST: Mutex<Option<Last>> = Mutex::new(None);

/// The report of this computer now, the one every client and agent reads. A new report of a
/// CLI is read at once.
pub fn current(store: &Store) -> ark_store::Result<PlanUsage> {
    let reports = ark_model::subscription_usage();
    let mut last = LAST.lock().unwrap();
    if let Some(kept) = last
        .as_ref()
        .filter(|l| l.store == store.root() && l.reports == reports && l.at.elapsed() < KEPT)
    {
        return Ok(kept.report.clone());
    }
    // A list that cannot be read leaves an account with its brand's name.
    let accounts = ark_model::accounts::list().unwrap_or_else(|error| {
        tracing::warn!("the model accounts could not be read: {error}");
        Vec::new()
    });
    let report = plan_usage(store, &reports, &accounts, now_ms())?;
    *last = Some(Last {
        store: store.root().to_path_buf(),
        reports,
        at: Instant::now(),
        report: report.clone(),
    });
    Ok(report)
}

/// The report of `store`: the CLIs' `reports`, the person's `accounts` for their names,
/// and every model call `store` keeps.
pub fn plan_usage(
    store: &Store,
    reports: &[SubscriptionUsage],
    accounts: &[ModelAccount],
    now_ms: u64,
) -> ark_store::Result<PlanUsage> {
    let week = now_ms.saturating_sub(7 * DAY_MS);
    let starts: BTreeMap<&str, u64> = reports
        .iter()
        .filter_map(|r| Some((r.account.as_str(), longest_start(&r.windows, now_ms)?)))
        .collect();
    let since = starts.values().copied().fold(week, u64::min);
    let calls = store.model_calls_since(since)?;
    let names = agent_names(store)?;
    let listed: BTreeSet<&str> = reports
        .iter()
        .map(|r| r.account.as_str())
        .chain(calls.iter().map(|c| split_model(&c.model).0))
        .filter(|account| brand(account).is_some())
        .collect();
    let plans = listed
        .into_iter()
        .map(|account| {
            let report = reports.iter().find(|r| r.account == account);
            let calls: Vec<_> = calls
                .iter()
                .filter(|c| split_model(&c.model).0 == account)
                .collect();
            let start = starts.get(account).copied().unwrap_or(week);
            Plan {
                account: account.into(),
                name: plan_name(account, accounts),
                reported_ms: report.map(|r| r.reported_ms),
                windows: report.map_or_else(Vec::new, |r| windows(r, &calls, now_ms)),
                uses: uses(&calls, &names, start),
            }
        })
        .collect();
    Ok(PlanUsage {
        today: local_day(now_ms),
        plans,
    })
}

/// The brand of an account that is a plan (`claude`, `codex~work`); `None` for the rest.
fn brand(account: &str) -> Option<&'static str> {
    match account.split('~').next()? {
        "claude" => Some("Claude"),
        "codex" => Some("Codex"),
        _ => None,
    }
}

fn plan_name(account: &str, accounts: &[ModelAccount]) -> String {
    let brand = brand(account).unwrap_or_default();
    match accounts.iter().find(|a| a.id == account) {
        Some(own) => format!("{brand}, {}", own.name),
        None => brand.into(),
    }
}

/// A model spec (`claude:sonnet@high`) as its account and its model.
fn split_model(spec: &str) -> (&str, &str) {
    let (account, model) = spec.split_once(':').unwrap_or(("", spec));
    (account, model.split('@').next().unwrap_or(model))
}

/// When the longest window that says its length and reset began. One whose reset passed
/// began again then.
fn longest_start(windows: &[UsageWindow], now_ms: u64) -> Option<u64> {
    let longest = windows
        .iter()
        .filter(|w| w.minutes.is_some() && w.resets_at.is_some())
        .max_by_key(|w| w.minutes)?;
    let reset = longest.resets_at?.saturating_mul(1000);
    Some(if reset <= now_ms {
        reset
    } else {
        reset.saturating_sub(u64::from(longest.minutes?) * 60_000)
    })
}

fn windows(report: &SubscriptionUsage, calls: &[&KeptModelCall], now_ms: u64) -> Vec<PlanWindow> {
    report
        .windows
        .iter()
        .map(|window| {
            let share = longest_start(std::slice::from_ref(window), now_ms).and_then(|start| {
                let within = calls.iter().filter(|c| c.at_ms >= start).count();
                let day = now_ms.saturating_sub(DAY_MS).max(start);
                let recent = calls.iter().filter(|c| c.at_ms >= day).count();
                (within > 0).then(|| recent as f64 / within as f64)
            });
            PlanWindow {
                window: window.clone(),
                runs_out: runs_out(window, share, now_ms / 1000),
            }
        })
        .collect()
}

/// The names the person reads, by project and agent. Two agents with one name show their
/// project.
fn agent_names(store: &Store) -> ark_store::Result<BTreeMap<(String, String), String>> {
    let agents: Vec<AgentRecord> = store
        .list_records(crate::orchestrator::AGENT, None)?
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<_, _>>()?;
    let projects = store.list_projects()?;
    Ok(agents
        .iter()
        .map(|a| {
            let shown = a.spec.shown();
            let twice = agents
                .iter()
                .any(|o| o.project != a.project && o.spec.shown() == shown);
            let project = projects.iter().find(|p| p.id.as_str() == a.project);
            let name = match project.filter(|_| twice) {
                Some(p) => format!("{shown} ({})", p.name),
                None => shown.to_string(),
            };
            ((a.project.clone(), a.name.clone()), name)
        })
        .collect())
}

/// The share of each agent, model and day in the calls since `start`. A call weighs its new
/// input, what it wrote to the cache, its output and a tenth of what it read from the cache.
fn uses(
    calls: &[&KeptModelCall],
    names: &BTreeMap<(String, String), String>,
    start: u64,
) -> Vec<Use> {
    let mut weights: BTreeMap<(Option<String>, &str, i64), f64> = BTreeMap::new();
    for call in calls.iter().filter(|c| c.at_ms >= start) {
        // An agent that was removed keeps the name its calls carry.
        let agent = call
            .agent
            .as_ref()
            .map(|key| names.get(key).unwrap_or(&key.1).clone());
        let key = (agent, split_model(&call.model).1, local_day(call.at_ms));
        let fresh = call.prompt_tokens.saturating_sub(call.cached_tokens) + call.completion_tokens;
        *weights.entry(key).or_default() += fresh as f64 + call.cached_tokens as f64 / 10.0;
    }
    let total: f64 = weights.values().sum();
    weights
        .into_iter()
        .filter(|_| total > 0.0)
        .map(|((agent, model, day), weight)| Use {
            agent,
            model: model.into(),
            day,
            share: weight * 100.0 / total,
        })
        .collect()
}

fn local_day(ms: u64) -> i64 {
    let secs = (ms / 1000) as i64;
    (secs + ark_os::time::local_offset(secs)).div_euclid(86_400)
}
