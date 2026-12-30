//! A team set up and run by a program outside ARK (ADR 0163): [`TeamSetup`] is checked as a
//! whole, then made from what already exists (agents, groups, rules, the board, tasks and
//! schedules). Everything it starts is marked with the program's name
//! ([`TaskSpec::outside`]) and asks before it changes anything, except for
//! an agent the person set to act without asking.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Result};
use ark_orchestrate::{
    names_the_person, valid_name, AgentRecord, AgentSpec, AgentState, Budget, Due, ModelResolver,
    Orchestrator, ScheduleChange, ScheduleRecord, TaskRecord, TaskSpec, TaskState, When,
    WorkChange, WorkItem, WorkState, STANDING_MAX_CHARS,
};
use ark_sdk::prelude::ark_runtime::worker::parse_spec;
use ark_sdk::prelude::ark_runtime::{scrub_text, Engine};
use ark_sdk::prelude::ProjectId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::orchestration::{PERSON_EVERY_MINUTES, PERSON_SCHEDULES};

/// Agents one call may name.
pub const TEAM_AGENTS: usize = 8;
/// Live agents a project may hold before a program can add more.
pub const PROJECT_AGENTS: usize = 32;
/// Tasks and schedules one call may name.
pub const TEAM_TASKS: usize = 50;
/// Unfinished tasks from outside a project may have.
pub const OPEN_OUTSIDE_TASKS: usize = 20;
/// The longest a [`result`] call waits.
pub const RESULT_WAIT_SECS: u64 = 50;
const ROLE_CHARS: usize = 200;
const TITLE_CHARS: usize = 200;
const DETAIL_CHARS: usize = 8000;
const RESULT_CHARS: usize = 20_000;
/// The agent made when only a goal is given.
const LEAD: &str = "lead";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamSetup {
    /// What the team is for.
    pub goal: String,
    /// The group's name. Empty: the project's.
    pub team: String,
    pub agents: Vec<TeamMember>,
    /// Rules every agent of the team follows. Given: replaces the list.
    pub rules: Option<Vec<String>>,
    /// Board items, started when their agent can start them.
    pub tasks: Vec<TeamTask>,
    pub schedules: Vec<TeamSchedule>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamMember {
    pub name: String,
    pub role: Option<String>,
    pub goal: Option<String>,
    pub instructions: Option<String>,
    pub model: Option<String>,
    pub folder: Option<String>,
    pub works_with: Option<WorksWith>,
}

/// Who an agent works with: `"everyone"`, `"nobody"`, or a list of names.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum WorksWith {
    Word(String),
    Named(Vec<String>),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamTask {
    pub title: String,
    /// An agent, `you` for the person, or empty for nobody yet.
    pub agent: String,
    pub details: String,
    /// A day (`2026-12-28`) or a time (`2026-12-28T15:00:00+01:00[Europe/Madrid]`).
    pub due: String,
    /// Titles of tasks that finish first.
    pub after: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamSchedule {
    pub agent: String,
    pub task: String,
    pub when: Option<When>,
}

/// What a setup did.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TeamReport {
    pub made: Vec<String>,
    pub changed: Vec<String>,
    pub left_alone: Vec<String>,
    /// Task ids of the work started by this call.
    pub started: Vec<Started>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Started {
    pub task: String,
    pub agent: String,
    pub title: String,
}

/// A checked setup: nothing has changed yet.
pub struct Checked {
    setup: TeamSetup,
    members: Vec<CheckedMember>,
    group: Vec<String>,
    order: Vec<usize>,
}

struct CheckedMember {
    name: String,
    /// The spec to spawn; `None`: the agent stays as it is.
    spec: Option<AgentSpec>,
    /// The agent as [`check`] saw it, and whether it was ended; `None`: a new one.
    was: Option<(bool, AgentSpec)>,
    folder: Option<PathBuf>,
    leaves_group: bool,
    note: Option<String>,
}

impl CheckedMember {
    /// Refuses an agent made, ended or taken over since the check; `whole`: or changed at all.
    fn unchanged(&self, o: &Orchestrator, whole: bool) -> Result<()> {
        let now = o
            .agent(&self.name)
            .map(|a| (a.state == AgentState::Terminated, a.spec));
        let same = match (&self.was, &now) {
            (None, None) => true,
            (Some((ended, was)), Some((ended_now, now))) => {
                ended == ended_now
                    && was.made_by == now.made_by
                    && (!whole || serde_json::to_value(was)? == serde_json::to_value(now)?)
            }
            _ => false,
        };
        ensure!(
            same,
            "`{}` changed in ARK meanwhile: read the team and try again",
            self.name
        );
        Ok(())
    }
}

fn person(agent: &str) -> bool {
    agent.is_empty() || names_the_person(agent)
}

fn short(what: &str, text: &str, max: usize) -> Result<()> {
    ensure!(
        text.chars().count() <= max,
        "{what} is too long (at most {max} characters)"
    );
    Ok(())
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    match line.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", line[..at].trim_end()),
        None => line.to_string(),
    }
}

/// A folder a program may give an agent: it exists, and holds neither ARK's own data (tokens,
/// keys) nor the whole home folder.
pub fn folder(engine: &Engine, path: &str) -> Result<PathBuf> {
    let given = PathBuf::from(path);
    ensure!(given.is_absolute(), "give the folder's full path: {path}");
    let dir = ark_os::dirs::canonicalize(&given)
        .map_err(|_| anyhow::anyhow!("{path} is not a folder"))?;
    ensure!(dir.is_dir(), "{path} is not a folder");
    allowed(engine, path, &dir)?;
    Ok(dir)
}

/// A folder as [`folder_or_new`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The folder, its parent resolved through links.
    pub dir: PathBuf,
    /// The last part does not exist yet: the person's yes makes it.
    pub new: bool,
}

/// [`folder`], or a folder whose last part is new: its parent exists, and the parent resolved
/// through links plus that last part passes the same rules. Nothing is made here.
pub fn folder_or_new(engine: &Engine, path: &str) -> Result<Target> {
    if let Ok(dir) = folder(engine, path) {
        return Ok(Target { dir, new: false });
    }
    let given = PathBuf::from(path);
    ensure!(given.is_absolute(), "give the folder's full path: {path}");
    let (Some(last), Some(parent)) = (given.file_name(), given.parent()) else {
        bail!("{path} is not a folder");
    };
    ensure!(
        std::fs::symlink_metadata(&given).is_err(),
        "{path} is not a folder"
    );
    let parent = ark_os::dirs::canonicalize(parent)
        .map_err(|_| anyhow::anyhow!("the folder holding {path} does not exist"))?;
    ensure!(parent.is_dir(), "the folder holding {path} does not exist");
    let dir = parent.join(last);
    allowed(engine, path, &dir)?;
    Ok(Target { dir, new: true })
}

/// The rules for a folder an agent works in, on its path with links resolved.
fn allowed(engine: &Engine, shown: &str, dir: &Path) -> Result<()> {
    let store = ark_os::dirs::canonicalize(engine.store.root())?;
    ensure!(
        !dir.starts_with(&store) && !store.starts_with(dir),
        "{shown} holds ARK's own data; pick a folder of the work"
    );
    let home = home_dir();
    ensure!(
        home.is_none_or(|h| !h.starts_with(dir)),
        "{shown} is the whole home folder or above it; pick a folder of the work"
    );
    // Keys and app data live in the home folder's hidden folders and Library.
    if let Some(under) = home_dir().and_then(|h| dir.strip_prefix(h).ok().map(PathBuf::from)) {
        let private = under.starts_with("Library")
            || under
                .components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
        ensure!(
            !private,
            "{shown} is private to the person; pick a folder of the work"
        );
    }
    if let Some(root) = engine.work_root() {
        ensure!(
            dir.starts_with(root),
            "choose a folder inside {}",
            root.display()
        );
    }
    Ok(())
}

fn home_dir() -> Option<PathBuf> {
    ark_os::dirs::home().and_then(|h| ark_os::dirs::canonicalize(&h).ok())
}

fn standing(setup_goal: &str, m: &TeamMember, rules: &[String]) -> String {
    let mut parts = Vec::new();
    if !setup_goal.is_empty() {
        parts.push(format!("Team goal: {setup_goal}"));
    }
    if let Some(goal) = m.goal.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
        parts.push(format!("Your goal: {goal}"));
    }
    if let Some(text) = m
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        parts.push(text.to_string());
    }
    with_rules(&parts.join("\n"), rules)
}

/// `text` with `rules` as its last block, replacing the one it had.
fn with_rules(text: &str, rules: &[String]) -> String {
    let body = match text.find("Rules:\n- ") {
        Some(at) => text[..at].trim_end(),
        None => text,
    };
    if rules.is_empty() {
        return body.to_string();
    }
    let block = format!("Rules:\n- {}", rules.join("\n- "));
    match body.is_empty() {
        true => block,
        false => format!("{body}\n{block}"),
    }
}

/// Check the whole of `setup` for the project `o` runs (`None`: a project not made yet) and
/// decide what it would do. Nothing changes here.
pub async fn check(
    o: Option<&Orchestrator>,
    models: &Arc<dyn ModelResolver>,
    engine: &Engine,
    project_name: &str,
    program: &str,
    mut setup: TeamSetup,
) -> Result<Checked> {
    setup.goal = setup.goal.trim().to_string();
    short("the goal", &setup.goal, 2000)?;
    setup.team = setup.team.trim().to_string();
    if setup.team.is_empty() {
        setup.team = first_line(project_name, 70);
    }
    short("the team's name", &setup.team, 80)?;
    if let Some(rules) = &mut setup.rules {
        for r in rules.iter_mut() {
            *r = r.trim().to_string();
            ensure!(!r.is_empty(), "a rule is empty");
            short("a rule", r, 300)?;
        }
        ensure!(rules.len() <= 20, "at most 20 rules");
    }
    ensure!(
        !setup.goal.is_empty()
            || !setup.agents.is_empty()
            || !setup.tasks.is_empty()
            || !setup.schedules.is_empty()
            || setup.rules.is_some(),
        "give a goal or agents"
    );
    let existing: HashMap<String, AgentRecord> = o
        .map(|o| {
            o.agents()
                .into_iter()
                .map(|a| (a.name.clone(), a))
                .collect()
        })
        .unwrap_or_default();
    let live = |n: &str| {
        existing
            .get(n)
            .is_some_and(|a| a.state != AgentState::Terminated)
    };
    // One sentence is enough: a lead that forms the team it needs.
    if setup.agents.is_empty()
        && setup.tasks.is_empty()
        && setup.schedules.is_empty()
        && !setup.goal.is_empty()
    {
        setup.agents.push(TeamMember {
            name: LEAD.into(),
            role: Some("Leads the team toward its goal".into()),
            instructions: Some(
                "Plan the work toward the team goal. Create the agents it needs with \
                 agents.create and give each its part with agents.start. Keep the board current. \
                 The person approves changes in ARK."
                    .into(),
            ),
            ..Default::default()
        });
        setup.tasks.push(TeamTask {
            title: first_line(&setup.goal, TITLE_CHARS - 1),
            agent: LEAD.into(),
            details: setup.goal.clone(),
            ..Default::default()
        });
    }
    ensure!(
        setup.agents.len() <= TEAM_AGENTS,
        "at most {TEAM_AGENTS} agents in one call"
    );
    let mut names = BTreeSet::new();
    for m in &setup.agents {
        ensure!(
            valid_name(&m.name) && !names_the_person(&m.name),
            "`{}` cannot name an agent (letters, digits, - _ . and not the person)",
            m.name
        );
        ensure!(
            names.insert(m.name.to_ascii_lowercase()),
            "`{}` is named twice",
            m.name
        );
        ensure!(
            existing
                .get(&m.name)
                .is_none_or(|a| a.state != AgentState::Terminated),
            "`{}` was deleted in ARK: restore it there or pick another name",
            m.name
        );
    }
    let named: BTreeSet<&str> = setup.agents.iter().map(|m| m.name.as_str()).collect();
    let known = |n: &str| named.contains(n) || live(n);
    let unasked = |n: &str| -> Result<bool> {
        Ok(match o {
            Some(o) if live(n) => o.acts_unasked(n),
            _ => false,
        })
    };
    // Why a program cannot change this agent, if so.
    let kept = |n: &str| -> Result<Option<&str>> {
        if unasked(n)? {
            return Ok(Some("acts without asking in ARK"));
        }
        // Also one that was ended: it can be restored.
        let theirs = existing.get(n).is_some_and(|a| a.spec.made_by != program);
        Ok(theirs.then_some("is the person's own agent"))
    };
    let added = setup.agents.iter().filter(|m| !live(&m.name)).count();
    let held = existing
        .values()
        .filter(|a| a.state != AgentState::Terminated)
        .count();
    ensure!(
        added == 0 || held + added <= PROJECT_AGENTS,
        "a project holds at most {PROJECT_AGENTS} agents"
    );

    // Who is in the group: everyone by default for a new agent, never one that acts unasked.
    let current_group = match o {
        Some(o) => o.group_members(&setup.team)?,
        None => Vec::new(),
    };
    // A group that holds an agent of the person's is the person's: a program adds nobody to it.
    let mut theirs = false;
    for member in &current_group {
        theirs |= kept(member)?.is_some();
    }
    let mut group = Vec::new();
    for m in &setup.agents {
        let joins = match &m.works_with {
            Some(WorksWith::Word(w)) => match w.as_str() {
                "everyone" => true,
                "nobody" => false,
                _ => bail!("works_with is \"everyone\", \"nobody\" or a list of names, not `{w}`"),
            },
            Some(WorksWith::Named(list)) => {
                for other in list {
                    ensure!(
                        known(other),
                        "`{}` works with `{other}`, which is no agent",
                        m.name
                    );
                    ensure!(
                        !unasked(other)?,
                        "`{other}` acts without asking: a program cannot give another agent contact with it"
                    );
                }
                false
            }
            // Also on a first setup of agents that exist, so a call that failed half way
            // completes when it is made again.
            None => !live(&m.name) || current_group.is_empty(),
        };
        if joins && !theirs && kept(&m.name)?.is_none() {
            group.push(m.name.clone());
        }
    }
    let mut all_members: BTreeSet<&str> = current_group.iter().map(String::as_str).collect();
    all_members.extend(group.iter().map(String::as_str));
    let has_group = all_members.len() >= 2;
    if !has_group {
        group.clear();
    }
    if setup.rules.is_some() {
        for member in &current_group {
            if let Some(why) = kept(member)? {
                bail!(
                    "the team `{}` has `{member}`, which {why}: a program cannot change its rules",
                    setup.team
                );
            }
        }
    }
    let rules = setup.rules.clone().unwrap_or_default();

    let mut members = Vec::new();
    for m in &setup.agents {
        let record = existing.get(&m.name);
        for (what, text, max) in [
            ("a role", &m.role, ROLE_CHARS),
            ("a goal", &m.goal, 2000),
            ("instructions", &m.instructions, STANDING_MAX_CHARS),
        ] {
            if let Some(t) = text {
                short(what, t, max)?;
            }
        }
        if let Some(model) = &m.model {
            ensure!(
                parse_spec(model).is_none(),
                "`{}` cannot be given an agent program from outside ARK; the person picks that",
                m.name
            );
            models.validate_selection(model).await?;
        }
        let dir = m.folder.as_deref().map(|p| folder(engine, p)).transpose()?;
        let in_group = group.contains(&m.name) || current_group.contains(&m.name);
        let own_rules: &[String] = if in_group { &[] } else { &rules };
        let mut spec = match record {
            Some(r) => r.spec.clone(),
            None => {
                let mut new = AgentSpec::new(m.name.clone());
                new.made_by = program.to_string();
                new
            }
        };
        if let Some(role) = &m.role {
            spec.role = role.trim().to_string();
        }
        if record.is_none() || m.goal.is_some() || m.instructions.is_some() {
            spec.standing = standing(&setup.goal, m, own_rules);
        } else if setup.rules.is_some() && !in_group {
            spec.standing = with_rules(&spec.standing, own_rules);
        }
        short(
            "the goal and instructions together",
            &spec.standing,
            STANDING_MAX_CHARS,
        )?;
        if let Some(model) = &m.model {
            spec.model = Some(model.clone());
        }
        match &m.works_with {
            Some(WorksWith::Named(list)) => {
                spec.delegates_to = list.iter().filter(|n| **n != m.name).cloned().collect();
            }
            Some(WorksWith::Word(_)) => spec.delegates_to.clear(),
            None => {}
        }
        let changed = record.is_none_or(|r| {
            r.spec.role != spec.role
                || r.spec.standing != spec.standing
                || r.spec.model != spec.model
                || r.spec.delegates_to != spec.delegates_to
        });
        let folder_changes = match (&dir, o, record) {
            (Some(dir), _, Some(r)) => {
                let now = engine.store.get_project(&ProjectId(r.scope.clone()))?;
                now.and_then(|p| p.workspace).as_deref() != Some(&*dir.to_string_lossy())
            }
            (Some(_), _, None) => true,
            (None, ..) => false,
        };
        let leaves_group =
            m.works_with.is_some() && !group.contains(&m.name) && current_group.contains(&m.name);
        let joins_now = group.contains(&m.name) && !current_group.contains(&m.name);
        let mut member = CheckedMember {
            name: m.name.clone(),
            spec: changed.then_some(spec),
            was: record.map(|r| (r.state == AgentState::Terminated, r.spec.clone())),
            folder: dir.filter(|_| folder_changes),
            leaves_group,
            note: None,
        };
        if let Some(why) = kept(&m.name)? {
            if changed || folder_changes || leaves_group || joins_now {
                member.spec = None;
                member.folder = None;
                member.leaves_group = false;
                member.note = Some(format!(
                    "{} {why}, so a program cannot change it. It can be given work",
                    m.name
                ));
            }
        }
        members.push(member);
    }

    // Tasks: known owners, readable times, no circles.
    ensure!(
        setup.tasks.len() <= TEAM_TASKS,
        "at most {TEAM_TASKS} tasks in one call"
    );
    let board: Vec<WorkItem> = o.map(|o| o.board()).unwrap_or_default();
    let mut titles = BTreeMap::new();
    for (i, t) in setup.tasks.iter_mut().enumerate() {
        t.title = t.title.trim().to_string();
        ensure!(!t.title.is_empty(), "a task needs a title");
        short("a task's title", &t.title, TITLE_CHARS)?;
        short("a task's details", &t.details, DETAIL_CHARS)?;
        ensure!(
            person(&t.agent) || known(&t.agent),
            "the task \"{}\" is for `{}`, which is no agent",
            t.title,
            t.agent
        );
        ensure!(
            t.due.is_empty() || Due::parse(&t.due).is_some(),
            "`{}` is not a day or a time (2026-12-28, or 2026-12-28T15:00:00+01:00[Europe/Madrid])",
            t.due
        );
        ensure!(
            titles.insert(t.title.to_lowercase(), i).is_none(),
            "two tasks are titled \"{}\"",
            t.title
        );
    }
    let mut order = Vec::new();
    let mut state = vec![0u8; setup.tasks.len()];
    fn visit(
        i: usize,
        tasks: &[TeamTask],
        titles: &BTreeMap<String, usize>,
        board: &[WorkItem],
        state: &mut [u8],
        order: &mut Vec<usize>,
    ) -> Result<()> {
        match state[i] {
            2 => return Ok(()),
            1 => bail!("\"{}\" waits for itself", tasks[i].title),
            _ => state[i] = 1,
        }
        for before in &tasks[i].after {
            match titles.get(&before.trim().to_lowercase()) {
                Some(&j) => visit(j, tasks, titles, board, state, order)?,
                None => ensure!(
                    board.iter().any(|w| same_title(&w.title, before)),
                    "\"{}\" waits for \"{before}\", which is no task",
                    tasks[i].title
                ),
            }
        }
        state[i] = 2;
        order.push(i);
        Ok(())
    }
    for i in 0..setup.tasks.len() {
        visit(i, &setup.tasks, &titles, &board, &mut state, &mut order)?;
    }
    // An agent on an agent program takes no work from outside.
    for agent in setup
        .tasks
        .iter()
        .map(|t| &t.agent)
        .chain(setup.schedules.iter().map(|s| &s.agent))
    {
        ensure!(
            existing.get(agent).is_none_or(|a| !a.on_program()),
            "`{agent}` runs on an agent program and takes no work from outside ARK"
        );
    }
    let open = o.map_or(0, open_outside);
    let new_tasks = setup
        .tasks
        .iter()
        .filter(|t| !person(&t.agent) && !board.iter().any(|w| same_title(&w.title, &t.title)))
        .count();
    ensure!(
        new_tasks == 0 || open + new_tasks <= OPEN_OUTSIDE_TASKS,
        "at most {OPEN_OUTSIDE_TASKS} unfinished tasks from outside; {open} are open"
    );

    ensure!(
        setup.schedules.len() <= TEAM_TASKS,
        "at most {TEAM_TASKS} schedules in one call"
    );
    let kept = o.map(|o| o.schedules()).unwrap_or_default();
    let mut new_schedules = 0;
    for s in &mut setup.schedules {
        s.task = s.task.trim().to_string();
        ensure!(!s.task.is_empty(), "a schedule needs a task");
        short("a schedule's task", &s.task, DETAIL_CHARS)?;
        ensure!(
            known(&s.agent),
            "a schedule is for `{}`, which is no agent",
            s.agent
        );
        let when = s
            .when
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("say when the schedule of {} runs", s.agent))?;
        ensure!(when.cron.is_none(), "pick a time, a repeat or a date");
        ensure!(
            when.every_minutes.is_none_or(|m| m >= PERSON_EVERY_MINUTES),
            "repeat at most every {PERSON_EVERY_MINUTES} minutes"
        );
        s.when = Some(when.upcoming().map_err(anyhow::Error::msg)?);
        if !kept
            .iter()
            .any(|k| k.agent == s.agent && k.task.objective == s.task)
        {
            new_schedules += 1;
        }
    }
    ensure!(
        new_schedules == 0 || kept.len() + new_schedules <= PERSON_SCHEDULES,
        "this project keeps at most {PERSON_SCHEDULES} schedules"
    );
    Ok(Checked {
        setup,
        members,
        group,
        order,
    })
}

/// Whether an item's title is the one `asked` for: long words are cut to a title.
fn same_title(a: &str, asked: &str) -> bool {
    let asked = ark_orchestrate::board::titled(asked, "").0;
    a.trim().eq_ignore_ascii_case(&asked)
}

fn open_outside(o: &Orchestrator) -> usize {
    o.tasks()
        .iter()
        .filter(|t| !t.outside.is_empty() && !t.state.is_final())
        .count()
}

/// The limits of work from outside: an unattended run's.
fn bounds(o: &Orchestrator, agent: &str) -> Budget {
    let own = o.agent(agent).map(|a| a.spec.budget).unwrap_or_default();
    Budget::resolve(&Budget::default(), &own)
}

pub(crate) fn work_of(o: &Orchestrator, program: &str, agent: &str, objective: String) -> TaskSpec {
    let mut task = TaskSpec::new(objective).budget(bounds(o, agent));
    task.outside = program.to_string();
    task
}

/// What an agent is asked for a program's item: its title, and its details when they say more.
pub(crate) fn words_of(title: &str, details: &str) -> String {
    match details.is_empty() || details == title {
        true => title.to_string(),
        false => format!("{title}\n{details}"),
    }
}

/// Make what [`check`] decided, for `program`.
pub async fn apply(
    o: &Orchestrator,
    engine: &Engine,
    program: &str,
    checked: Checked,
) -> Result<TeamReport> {
    let Checked {
        setup,
        members,
        group,
        order,
    } = checked;
    // What the person did since the check stands. Asked of every agent before the first write,
    // and of each again before its own.
    for m in &members {
        m.unchanged(o, true)?;
    }
    let mut report = TeamReport::default();
    for m in members {
        if let Some(note) = m.note {
            report.left_alone.push(note);
            continue;
        }
        let changed = m.spec.is_some() || m.folder.is_some() || m.leaves_group;
        if changed {
            m.unchanged(o, false)?;
        }
        let is_new = m.was.is_none();
        if let Some(spec) = m.spec {
            o.spawn(spec).await?;
        }
        if let Some(dir) = m.folder {
            let record = o
                .agent(&m.name)
                .ok_or_else(|| anyhow::anyhow!("no agent `{}`", m.name))?;
            engine.set_workspace(&ProjectId(record.scope), &dir)?;
        }
        if m.leaves_group {
            o.leave_group_named(&setup.team, std::slice::from_ref(&m.name))?;
        }
        let line = format!("agent {}", m.name);
        match (is_new, changed) {
            (true, _) => report.made.push(line),
            (false, true) => report.changed.push(line),
            (false, false) => report.left_alone.push(line),
        }
    }
    let has_group = !o.group_members(&setup.team)?.is_empty() || group.len() >= 2;
    if has_group && (!group.is_empty() || setup.rules.is_some()) {
        for member in o.group_members(&setup.team)? {
            let own = o.agent(&member).is_some_and(|a| a.spec.made_by == program);
            ensure!(
                own && !o.acts_unasked(&member),
                "the team `{}` changed in ARK meanwhile: read it and try again",
                setup.team
            );
        }
        let change = o
            .set_group(&setup.team, &group, setup.rules.clone())
            .await?;
        let line = format!("team {}", setup.team);
        if change.made {
            report.made.push(line);
        } else if !change.joined.is_empty() || change.rules_changed {
            report.changed.push(line);
        }
    }

    // The board: an item per task, then the work, blockers first.
    let mut items: HashMap<String, WorkItem> = HashMap::new();
    let mut new = BTreeSet::new();
    let mut board = None;
    for &i in &order {
        let t = &setup.tasks[i];
        let key = t.title.to_lowercase();
        if let Some(found) = o
            .board()
            .into_iter()
            .find(|w| same_title(&w.title, &t.title))
        {
            report.left_alone.push(format!("task {}", found.title));
            items.insert(key, found);
            continue;
        }
        if board.is_none() {
            let goal = match setup.goal.is_empty() {
                true => &setup.team,
                false => &setup.goal,
            };
            board = Some(o.add_board(program, &first_line(goal, 100), None)?.id);
        }
        let owner = match t.agent.as_str() {
            "" => String::new(),
            a if names_the_person(a) => "you".into(),
            a => a.to_string(),
        };
        let item = o.add_work_from(
            program,
            program,
            &t.title,
            WorkChange {
                owner: Some(owner),
                due: (!t.due.is_empty()).then(|| t.due.clone()),
                note: (!t.details.is_empty()).then(|| t.details.clone()),
                board: board.clone(),
                ..Default::default()
            },
        )?;
        report.made.push(format!("task {}", item.title));
        new.insert(key.clone());
        items.insert(key, item);
    }
    let mut running: HashMap<String, String> = HashMap::new();
    for &i in &order {
        let t = &setup.tasks[i];
        let key = t.title.to_lowercase();
        if !new.contains(&key) || person(&t.agent) {
            continue;
        }
        let item = items[&key].clone();
        let mut after = Vec::new();
        let mut blocked = Vec::new();
        for before in &t.after {
            let before_key = before.trim().to_lowercase();
            if let Some(task) = running.get(&before_key) {
                after.push(task.clone());
                continue;
            }
            let found = items
                .get(&before_key)
                .cloned()
                .or_else(|| o.board().into_iter().find(|w| same_title(&w.title, before)));
            match found {
                Some(w) if w.state() == WorkState::Done => {}
                found => {
                    let open = found.as_ref().and_then(|w| {
                        w.tasks
                            .iter()
                            .rev()
                            .find(|id| o.task(id).is_some_and(|t| !t.state.is_final()))
                    });
                    match open {
                        Some(id) => after.push(id.clone()),
                        None => blocked.push(before.clone()),
                    }
                }
            }
        }
        if !blocked.is_empty() {
            o.change_work(
                program,
                &item.id,
                WorkChange::default().blocked(format!("waits for: {}", blocked.join(", "))),
            )?;
            continue;
        }
        let task =
            work_of(o, program, &t.agent, words_of(&t.title, &t.details)).item(item.id.clone());
        let at = match Due::parse(&t.due) {
            Some(Due::At(at)) if at > jiff::Zoned::now() => Some(at),
            _ => None,
        };
        match at {
            // It starts at its time, as a board item with a time does.
            Some(at) => {
                let when = When {
                    at: Some(at.strftime("%H:%M").to_string()),
                    date: Some(at.date().to_string()),
                    tz: at.time_zone().iana_name().map(str::to_string),
                    once: true,
                    ..Default::default()
                };
                schedule(o, program, &t.agent, task.after(after), when)?;
            }
            None => {
                let id = o.submit(&t.agent, task.after(after))?;
                running.insert(key, id.clone());
                report.started.push(Started {
                    task: id,
                    agent: t.agent.clone(),
                    title: t.title.clone(),
                });
            }
        }
    }

    for s in &setup.schedules {
        let mut when = s.when.clone().expect("checked");
        let line = format!("schedule of {}: {}", s.agent, first_line(&s.task, 60));
        let found = o
            .schedules()
            .into_iter()
            .find(|k| k.agent == s.agent && k.task.objective == s.task);
        // A zone not said is the one the schedule already has.
        if let Some(k) = &found {
            when.tz = when.tz.or_else(|| k.when.tz.clone());
        }
        match found {
            Some(k) if k.task.outside != program => report
                .left_alone
                .push(format!("{line} (not made by {program})")),
            Some(k) if k.when == when => report.left_alone.push(line),
            Some(k) => {
                o.change_schedule(
                    &k.id,
                    ScheduleChange {
                        when: Some(when),
                        ..Default::default()
                    },
                )?;
                report.changed.push(line);
            }
            None => {
                let task = work_of(o, program, &s.agent, s.task.clone());
                schedule(o, program, &s.agent, task, when)?;
                report.made.push(line);
            }
        }
    }
    Ok(report)
}

fn schedule(
    o: &Orchestrator,
    program: &str,
    agent: &str,
    task: TaskSpec,
    when: When,
) -> Result<ScheduleRecord> {
    let mut task = task.report_to(o.outside_thread(agent, program)?);
    task.reply = true;
    Ok(o.schedule_within(agent, task, when, Default::default(), PERSON_SCHEDULES)?)
}

/// Give one agent of the project a task now.
pub fn send(
    o: &Orchestrator,
    program: &str,
    agent: &str,
    text: &str,
    after: Vec<String>,
    title: &str,
) -> Result<String> {
    let text = text.trim();
    ensure!(!text.is_empty(), "say what to do");
    short("the task", text, DETAIL_CHARS)?;
    let title = title.trim();
    short("the task's title", title, TITLE_CHARS)?;
    ensure!(
        o.agent(agent)
            .is_some_and(|a| a.state != AgentState::Terminated),
        "there is no agent `{agent}` in this project"
    );
    for id in &after {
        own_task(o, program, id)?;
    }
    ensure!(
        open_outside(o) < OPEN_OUTSIDE_TASKS,
        "at most {OPEN_OUTSIDE_TASKS} unfinished tasks from outside"
    );
    let mut task = work_of(o, program, agent, text.to_string()).after(after);
    task.title = (!title.is_empty()).then(|| title.to_string());
    Ok(o.submit(agent, task)?)
}

/// Pause a schedule `program` made. Resuming and deleting are the person's.
pub fn pause(o: &Orchestrator, program: &str, id: &str) -> Result<()> {
    ensure!(
        o.schedule_record(id)
            .is_some_and(|s| s.task.outside == program),
        "there is no schedule `{id}` of yours"
    );
    o.pause_schedule(id)?;
    Ok(())
}

fn own_task(o: &Orchestrator, program: &str, id: &str) -> Result<TaskRecord> {
    o.task(id)
        .filter(|t| t.outside == program)
        .ok_or_else(|| anyhow::anyhow!("there is no task `{id}` of yours"))
}

/// Whether `id` or work it delegated waits for the person's answer.
fn asks(o: &Orchestrator, id: &str) -> Option<String> {
    let t = o.task(id)?;
    if t.question.as_ref().is_some_and(|q| q.open()) {
        return Some(t.owner);
    }
    t.children.iter().find_map(|c| asks(o, c))
}

fn clipped(text: &str, max: usize) -> String {
    let text = scrub_text(text);
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

/// How one of `program`'s tasks stands, waiting up to `wait_secs` (at most
/// [`RESULT_WAIT_SECS`]) for it to end. It returns early when the person has to answer.
pub async fn result(o: &Orchestrator, program: &str, id: &str, wait_secs: u64) -> Result<Value> {
    own_task(o, program, id)?;
    let until = tokio::time::Instant::now() + Duration::from_secs(wait_secs.min(RESULT_WAIT_SECS));
    loop {
        let t = own_task(o, program, id)?;
        if t.state.is_final() {
            let mut out = json!({ "task": id, "agent": t.owner, "state": t.state });
            match t.state {
                TaskState::Done => {
                    out["result"] = json!(clipped(t.result.as_deref().unwrap_or(""), RESULT_CHARS));
                    if let Some(why) = t.stopped_early() {
                        out["not_finished"] = json!(why);
                    }
                }
                _ => out["error"] = json!(clipped(t.error.as_deref().unwrap_or(""), 2000)),
            }
            return Ok(out);
        }
        let waits = asks(o, id);
        if waits.is_some() || tokio::time::Instant::now() >= until {
            let mut out = json!({ "task": id, "agent": t.owner, "state": "working" });
            if let Some(agent) = waits {
                out["waiting_for_person"] =
                    json!(format!("{agent} waits for the person to answer in ARK"));
            }
            return Ok(out);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The project's team as `program` may see it: agents, who waits for the person, the board,
/// and its own tasks and schedules. No chat text of the person.
pub fn status(o: &Orchestrator, program: &str) -> Result<Value> {
    let waiting: BTreeSet<String> = o.questions().into_iter().map(|t| t.owner).collect();
    let mut agents = Vec::new();
    for a in o.colleagues() {
        if a.state == AgentState::Terminated {
            continue;
        }
        agents.push(json!({
            "name": a.name,
            "role": a.spec.role,
            "state": a.state,
            "waiting_for_person": waiting.contains(&a.name),
            "acts_without_asking": o.acts_unasked(&a.name),
        }));
    }
    let board: Vec<Value> = o
        .board()
        .iter()
        .map(|w| {
            json!({
                "title": w.title,
                "agent": w.owner,
                "state": w.state(),
                "blocked": w.blocked,
                "due": w.due,
            })
        })
        .collect();
    let mut mine: Vec<TaskRecord> = o
        .tasks()
        .into_iter()
        .filter(|t| t.outside == program)
        .collect();
    mine.sort_by_key(|t| std::cmp::Reverse(t.created_ms));
    let tasks: Vec<Value> = mine
        .iter()
        .take(TEAM_TASKS)
        .map(|t| {
            json!({
                "task": t.id,
                "agent": t.owner,
                "state": t.state,
                "objective": clipped(&t.objective, 200),
            })
        })
        .collect();
    let schedules: Vec<Value> = o
        .schedules()
        .into_iter()
        .filter(|s| s.task.outside == program)
        .map(|s| {
            json!({
                "schedule": s.id,
                "agent": s.agent,
                "task": clipped(&s.task.objective, 200),
                "when": s.says,
                "next": s.next_label(),
            })
        })
        .collect();
    Ok(json!({
        "agents": agents,
        "waiting_for_person": waiting,
        "board": board,
        "tasks": tasks,
        "schedules": schedules,
    }))
}

#[cfg(test)]
mod tests {
    use super::same_title;

    #[test]
    fn a_long_task_title_still_names_the_item_it_made() {
        let asked = format!("Write the copy of the site, {}", "with care ".repeat(12));
        let made = ark_orchestrate::board::titled(&asked, "").0;
        assert!(same_title(&made, &asked) && !same_title("Write", &asked));
    }
}
