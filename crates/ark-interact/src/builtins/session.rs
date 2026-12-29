//! Commands that move between sessions, projects and models, or change what the front-end
//! shows.

use ark_sdk::prelude::*;

use super::SESSION_GROUP;
use crate::command::{Command, Effect, Reply};
use crate::inspect::sessions_report;
use crate::interaction::Interaction;
use crate::report::{Cell, Report, Row, Table, Tone};

pub struct Help;
#[async_trait::async_trait]
impl Command for Help {
    meta!("help", "Show commands and keys");
    fn works_held(&self) -> bool {
        true
    }
    fn aliases(&self) -> &[&str] {
        &["?"]
    }
    async fn run(&self, ix: &mut Interaction, _args: &str) -> anyhow::Result<Reply> {
        let mut r = Report::new();
        if let Some(intro) = &ix.info().help {
            r = r.text(intro.clone());
        }
        let cmds = ix.commands();
        let mut groups: Vec<String> = Vec::new();
        for c in &cmds {
            if !groups.contains(&c.group) {
                groups.push(c.group.clone());
            }
        }
        // Domain groups first, the generic ones after.
        groups.sort_by_key(|g| g == SESSION_GROUP);
        for g in groups {
            let mut t = Table::plain(2);
            for c in cmds.iter().filter(|c| c.group == g) {
                t.push(Row {
                    cells: vec![
                        Cell::new(format!("/{} {}", c.name, c.usage).trim_end(), Tone::Accent),
                        Cell::new(c.summary.clone(), Tone::Muted),
                    ],
                    tone: Tone::Normal,
                    command: Some(format!("/{}", c.name)),
                });
            }
            r = r.heading(g).table(t);
        }
        if !ix.keys().is_empty() {
            let mut t = Table::plain(2);
            for (k, v) in ix.keys() {
                t.push(Row {
                    cells: vec![
                        Cell::new(k.clone(), Tone::Accent),
                        Cell::new(v.clone(), Tone::Muted),
                    ],
                    tone: Tone::Normal,
                    command: None,
                });
            }
            r = r.heading("Keys").table(t);
        }
        Ok(r.data("commands", &cmds).into())
    }
}

pub struct New;
#[async_trait::async_trait]
impl Command for New {
    meta!(
        "new",
        "Start a new session (working state and evidence are kept)"
    );
    fn works_held(&self) -> bool {
        true
    }
    async fn run(&self, ix: &mut Interaction, _args: &str) -> anyhow::Result<Reply> {
        ix.new_session()?;
        Ok(Report::new()
            .success(format!("new session {}", ix.session().id().short()))
            .into())
    }
}

pub struct Resume;
#[async_trait::async_trait]
impl Command for Resume {
    meta!("resume", "Continue an earlier session");
    fn works_held(&self) -> bool {
        true
    }
    fn usage(&self) -> &str {
        "[session]"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        let target = if args.is_empty() {
            ix.sessions(false)?
                .into_iter()
                .find(|s| !s.current && s.turns > 0)
                .map(|s| s.id)
        } else {
            Some(args.to_string())
        };
        let Some(target) = target else {
            return Ok(Report::new()
                .note("No other session to resume. /sessions lists them.")
                .into());
        };
        if !ix.resume(&target)? {
            // A chat held on another computer opens there.
            let held = crate::held::list(ix.engine(), None)
                .into_iter()
                .find(|c| c.session.starts_with(target.as_str()));
            if let Some(c) = held {
                return Ok(Reply {
                    report: Report::new().note(format!("This chat runs on {}.", c.place)),
                    effect: Some(Effect::Open(c.session)),
                });
            }
            return Ok(Report::new()
                .warning(format!(
                    "No session matches `{target}`. /sessions lists them."
                ))
                .into());
        }
        Ok(ix.recap().into())
    }
}

pub struct Sessions;
#[async_trait::async_trait]
impl Command for Sessions {
    meta!("sessions", "List sessions in this project");
    fn works_held(&self) -> bool {
        true
    }
    fn aliases(&self) -> &[&str] {
        &["chats"]
    }
    async fn run(&self, ix: &mut Interaction, _args: &str) -> anyhow::Result<Reply> {
        let mut r = sessions_report(&ix.sessions(false)?);
        // Chats of this project held on other computers, with their place (ADR 0052).
        let held = crate::held::list(ix.engine(), Some(ix.project().id.as_str()));
        if !held.is_empty() {
            let mut t = Table::plain(3);
            for c in held.iter().take(20) {
                let up = ix.links().state(&c.place) == Some(crate::links::State::Ok);
                let title = match c.title.as_str() {
                    "" => "(empty)".to_string(),
                    t => crate::fmt::clip(t, 50),
                };
                t.push(Row {
                    cells: vec![
                        Cell::new(c.session.chars().take(8).collect::<String>(), Tone::Accent),
                        Cell::new(title, Tone::Normal),
                        Cell::new(
                            match up {
                                true => format!("on {}", c.place),
                                false => format!("on {} · not answering", c.place),
                            },
                            Tone::Muted,
                        ),
                    ],
                    tone: Tone::Normal,
                    command: Some(format!("/resume {}", &c.session[..c.session.len().min(8)])),
                });
            }
            r = r.heading("On other computers").table(t);
        }
        Ok(r.into())
    }
}

pub struct History;
#[async_trait::async_trait]
impl Command for History {
    meta!("history", "List this agent's conversations, newest first");
    fn usage(&self) -> &str {
        "[words]"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        let list = ix.conversations(args)?;
        if list.is_empty() {
            return Ok(Report::new()
                .note(match args.trim() {
                    "" => "No conversations yet.".to_string(),
                    words => format!("No conversation title holds `{words}`."),
                })
                .data("sessions", &list)
                .into());
        }
        // ARK's conversations span the top projects: each row says which folder it works in.
        let folders = ix.project().parent.is_none();
        let mut t = Table::plain(if folders { 4 } else { 3 });
        for s in list.iter().take(30) {
            let mut cells = vec![
                Cell::new(if s.current { "›" } else { " " }, Tone::Accent),
                match s.title.as_str() {
                    "" => Cell::new("(empty)", Tone::Muted),
                    title => Cell::new(crate::fmt::clip(title, 60), Tone::Normal),
                },
            ];
            if folders {
                cells.push(Cell::new(s.project_name.clone(), Tone::Muted));
            }
            cells.push(Cell::new(crate::fmt::ago(s.updated_at), Tone::Muted));
            t.push(Row {
                cells,
                tone: Tone::Normal,
                command: Some(format!("/resume {}", s.id)),
            });
        }
        let mut r = Report::new().table(t);
        if list.len() > 30 {
            r = r.note(format!("… {} more", list.len() - 30));
        }
        Ok(r.data("sessions", &list).into())
    }
}

pub struct Rename;
#[async_trait::async_trait]
impl Command for Rename {
    meta!("rename", "Give this session a title");
    fn usage(&self) -> &str {
        "<title>"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        if args.trim().is_empty() {
            return Ok(Report::new().warning("usage: /rename <title>").into());
        }
        ix.rename_session(None, args)?;
        Ok(Report::new()
            .success(format!("renamed to {}", ix.session().record().title))
            .into())
    }
}

pub struct ProjectCmd;
#[async_trait::async_trait]
impl Command for ProjectCmd {
    meta!(
        "project",
        "List projects, or switch: /project <name> (created if new)"
    );
    fn works_held(&self) -> bool {
        true
    }
    fn usage(&self) -> &str {
        "[name]"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        if args.trim().is_empty() {
            let mut t = Table::plain(3);
            for p in ix.projects()? {
                t.push(Row {
                    cells: vec![
                        Cell::new(if p.current { "›" } else { " " }, Tone::Accent),
                        Cell::new(p.name.clone(), Tone::Normal),
                        Cell::new(p.target.clone(), Tone::Muted),
                    ],
                    tone: Tone::Normal,
                    command: Some(format!("/project {}", p.name)),
                });
            }
            return Ok(Report::new().table(t).into());
        }
        let p = ix.switch_project(args)?;
        Ok(Report::new()
            .success(format!("now in project {}", p.name))
            .into())
    }
}

pub struct Folder;
#[async_trait::async_trait]
impl Command for Folder {
    meta!(
        "folder",
        "Show the folder this project's tools work in, or change it: /folder <path>"
    );
    fn usage(&self) -> &str {
        "[path]"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        let arg = args.trim();
        if arg.is_empty() {
            let (dir, chosen) = ix.workspace()?;
            let r = Report::new().field("folder", dir.display().to_string());
            return Ok(if chosen {
                r
            } else {
                r.note("A scratch folder in the store. Choose one with /folder <path>.")
            }
            .into());
        }
        let dir = ix.set_workspace(std::path::Path::new(arg))?;
        Ok(Report::new()
            .success(format!("tools work in {}", dir.display()))
            .into())
    }
}

pub struct Model;
#[async_trait::async_trait]
impl Command for Model {
    meta!(
        "model",
        "Show the model, or switch: /model <model> or /model <provider> <model>"
    );
    fn usage(&self) -> &str {
        "[provider] [model]"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        if args.trim().is_empty() {
            let router = ix.ark().router();
            let mut r = Report::new()
                .field("reasoning", router.provider(Role::Reason).describe())
                .field("planning", router.provider(Role::Plan).describe())
                .field("routing", router.describe());
            for b in ark_model::catalog().await {
                let state = match (&b.ready, &b.fix) {
                    (true, _) => format!(
                        "{} · /model {}:{}",
                        b.detail,
                        b.provider,
                        b.models.first().map(String::as_str).unwrap_or("")
                    ),
                    (false, Some(fix)) => format!("{} · run `{fix}`", b.detail),
                    (false, None) => b.detail.clone(),
                };
                r = r.field(b.label, state);
            }
            return Ok(r.into());
        }
        Ok(match ix.switch_model(args) {
            Ok(d) => Report::new().success(format!("now using {d}")),
            Err(e) => Report::new().error(format!("Could not switch model: {e}")),
        }
        .into())
    }
}

pub struct Compact;
#[async_trait::async_trait]
impl Command for Compact {
    meta!(
        "compact",
        "Tighten the carried context (keeps goals, findings, open questions)"
    );
    async fn run(&self, ix: &mut Interaction, _args: &str) -> anyhow::Result<Reply> {
        let r = ix.compact()?;
        Ok(Report::new()
            .success("compacted")
            .field(
                "conversation",
                format!(
                    "{} → {} tokens ({} turns folded, {} gists merged)",
                    r.conversation_before, r.conversation_after, r.turns_folded, r.gists_dropped
                ),
            )
            .field(
                "working state",
                format!(
                    "{} → {} tokens ({} stale or duplicate items removed)",
                    r.state_before, r.state_after, r.state_items_removed
                ),
            )
            .note("Nothing was deleted: the transcript and all evidence remain retrievable.")
            .data("compact", &r)
            .into())
    }
}

pub struct Clear;
#[async_trait::async_trait]
impl Command for Clear {
    meta!("clear", "Clear the screen (the conversation is kept)");
    async fn run(&self, _ix: &mut Interaction, _args: &str) -> anyhow::Result<Reply> {
        Ok(Reply::none().effect(Effect::ClearView))
    }
}

pub struct Debug;
#[async_trait::async_trait]
impl Command for Debug {
    meta!(
        "debug",
        "Toggle the detailed view (arguments, durations, model calls)"
    );
    fn usage(&self) -> &str {
        "[on|off]"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        let on = match args.trim() {
            "on" => true,
            "off" => false,
            _ => !ix.detail(),
        };
        ix.set_detail(on);
        Ok(Report::new()
            .note(if on {
                "debug view on"
            } else {
                "debug view off"
            })
            .into())
    }
}

pub struct Exit;
#[async_trait::async_trait]
impl Command for Exit {
    meta!("exit", "Leave (the session is saved; resume with --resume)");
    fn aliases(&self) -> &[&str] {
        &["quit"]
    }
    async fn run(&self, _ix: &mut Interaction, _args: &str) -> anyhow::Result<Reply> {
        Ok(Reply::none().effect(Effect::Exit))
    }
}
