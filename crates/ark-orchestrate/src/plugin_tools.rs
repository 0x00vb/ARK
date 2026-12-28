//! Plugins an agent writes for the person (ADR 0174): read how, and offer one. An offer runs
//! nothing and changes nothing. Trying it and adding it are the person's, and no action does
//! either.

use std::sync::Weak;

use ark_core::plugin::{suggest, Access, Plugin, Table};
use ark_core::section::Section;
use ark_core::{ActionDescriptor, ArtifactId, RiskTier};
use ark_store::plugins::{Installed, PluginOffer};
use ark_tools::{ActionOutput, Adapter, AdapterError, RunCtx};
use serde::Deserialize;
use serde_json::{json, Value as Json};

use crate::orchestrator::Inner;
use crate::section_tools::{describe, named_link};
use crate::{OrchError, Orchestrator};

pub const PLUGINS_GUIDE: &str = "plugins.guide";
pub const PLUGINS_OFFER: &str = "plugins.offer";

/// The example is run by a page test, so what a model copies works.
const GUIDE: &str = include_str!("plugin_guide/guide.md");
const EXAMPLE: &str = include_str!("plugin_guide/example.json");
const EXAMPLE_CODE: &str = include_str!("plugin_guide/example.js");

pub(crate) struct PluginTools {
    pub orch: Weak<Inner>,
    /// Who the person is told it comes from: `chat`, or an agent's name.
    pub by: String,
    /// What only this one has: `chat`, or the agent's scope. Its plugins are its own.
    pub source: String,
    /// An agent's turn, which has to be the person's own.
    pub task: Option<String>,
}

#[derive(Deserialize)]
struct GuideInput {
    #[serde(default)]
    plugin: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfferInput {
    name: String,
    #[serde(default)]
    icon: String,
    tables: Vec<Table>,
    code: String,
}

/// What to look at again: a list the code only reads, that the person does not have, would be
/// made empty.
fn unknown_list(plugin: &Plugin, sections: &[Section]) -> Option<String> {
    let found = suggest(plugin, sections);
    let mut tables = plugin.tables.iter();
    let table = tables.find(|t| t.access == Access::Read && !found.contains_key(&t.role))?;
    let shown = sections.iter().filter(|s| !s.removed);
    let have: Vec<String> = shown.map(|s| format!("`{}`", s.title)).collect();
    (!have.is_empty()).then(|| {
        format!(
            "the person has no list `{}`, so it would be a new, empty one. They have {}. If one of these is what they mean, offer it again now with that title and its field names, letter by letter",
            table.title,
            have.join(", ")
        )
    })
}

impl PluginTools {
    /// The same name from the same author is another version, and nobody else can take the id.
    fn id(&self, name: &str) -> String {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let words = format!("made\n{}\n{}", self.source, name.to_lowercase());
        format!("made-{}", &ArtifactId::of_bytes(words.as_bytes()).0[..24])
    }

    fn run_now(&self, action: &str, input: Json) -> Result<Json, OrchError> {
        let inner = self.orch.upgrade();
        let inner = inner.ok_or_else(|| OrchError::NotAllowed("the project is closing".into()))?;
        if let Some(task) = &self.task {
            if !inner.is_own_turn_of(task, &self.by) {
                let why = "only when the person asks you in your chat";
                return Err(OrchError::NotAllowed(why.into()));
            }
        }
        let orch = Orchestrator { inner };
        let (store, scope) = (&orch.inner.engine.store, orch.inner.project.id.as_str());
        let installed = store.plugins(scope)?;
        let offers = store.plugin_offers(scope)?;
        // What waits is newer than what is in use.
        let waiting = offers.into_iter().map(|offer| (offer.plugin, "waiting"));
        let used = installed
            .into_iter()
            .map(|Installed { now, .. }| (now.plugin, "in use"));
        let mine: Vec<(Plugin, &str)> = waiting
            .chain(used)
            .filter(|(plugin, _)| plugin.source == self.source)
            .collect();
        if action == PLUGINS_GUIDE {
            let input: GuideInput = serde_json::from_value(input)?;
            if let Some(name) = input.plugin {
                let id = self.id(&name);
                let found = mine.into_iter().find(|(plugin, _)| plugin.id == id);
                let (plugin, state) = found.ok_or_else(|| {
                    OrchError::NotAllowed(format!("you made no plugin called `{name}`"))
                })?;
                return Ok(
                    json!({ "name": plugin.name, "icon": plugin.icon, "state": state,
                    "tables": plugin.tables, "code": plugin.code }),
                );
            }
            let yours: Vec<&str> = mine
                .iter()
                .map(|(plugin, _)| plugin.name.as_str())
                .collect();
            let guide = format!("{GUIDE}{EXAMPLE}\ncode:\n{EXAMPLE_CODE}");
            // The lists come last: a long answer is cut at its end, never in the guide.
            let sections = store.sections(scope)?;
            let lists: Vec<Json> = sections.iter().map(|s| describe(s, &sections)).collect();
            return Ok(json!({ "guide": guide, "yours": yours, "lists": lists }));
        }
        let OfferInput {
            name,
            icon,
            tables,
            code,
        } = serde_json::from_value(input)?;
        let id = self.id(&name);
        let before = mine.iter().filter(|(plugin, _)| plugin.id == id);
        let before = before.filter_map(|(plugin, _)| plugin.version.parse::<u32>().ok());
        let version = before.max().unwrap_or(0).saturating_add(1).to_string();
        let offer = PluginOffer {
            by: self.by.clone(),
            at: ark_os::time::now_ms(),
            plugin: Plugin {
                id,
                name,
                icon,
                version,
                source: self.source.clone(),
                tables,
                code,
            },
        };
        store.offer_plugin(scope, &offer)?;
        let check = unknown_list(&offer.plugin, &store.sections(scope)?);
        // An open window lists the plugins again after this too.
        orch.change_sections(&self.by, |_, _| Ok(()))?;
        let place = format!("plugins/{}", offer.plugin.id);
        Ok(json!({
            "state": "waiting for the person to try it and add it",
            "link": named_link(&offer.plugin.name, &place),
            "check": check,
        }))
    }
}

#[async_trait::async_trait]
impl Adapter for PluginTools {
    fn name(&self) -> &str {
        "plugins"
    }

    fn summary(&self) -> Option<&str> {
        Some("a screen, form, button or small app the person asks for, in their sidebar, over their sections: a till, a booking desk, a counter. Use it, not a web page or a section alone; plugins.guide first")
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![
            ActionDescriptor::new(
                PLUGINS_GUIDE,
                "how to write a plugin, with a whole example, and the names of those you made. Read it before plugins.offer",
                RiskTier::Read,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object",
                "properties": {
                    "plugin": { "type": "string", "description": "one you made: answers what it is now, to change it" }
                }
            })),
            ActionDescriptor::new(
                PLUGINS_OFFER,
                "propose a plugin you wrote, or with the same name another version of it. They try it on a copy of their lists and add it; until then nothing changes. Put `link` in your answer",
                RiskTier::Observe,
            )
            .with_input_schema(json!({
                "type": "object",
                "required": ["name", "tables", "code"],
                "properties": {
                    "name": { "type": "string" },
                    "icon": { "type": "string", "enum": ["box", "users", "schedule", "file", "sheet", "folder", "gauge", "check", "home", "phone", "clock", "bolt"] },
                    "tables": { "type": "array", "items": { "type": "object" }, "description": "as in the guide" },
                    "code": { "type": "string", "description": "all of it" }
                }
            })),
        ]
    }

    async fn run(
        &self,
        action: &str,
        input: Json,
        _ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        if ![PLUGINS_GUIDE, PLUGINS_OFFER].contains(&action) {
            return Err(AdapterError::UnknownAction(action.to_string()));
        }
        self.run_now(action, input)
            .map(ActionOutput::json)
            .map_err(|e| AdapterError::bad_input(action, e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_it_reads_that_the_person_does_not_have_is_said() {
        let plugin = |title: &str, access: &str| -> Plugin {
            serde_json::from_value(json!({
                "id": "p", "name": "Loans", "version": "1", "source": "chat", "code": "1",
                "tables": [{ "role": "things", "title": title, "access": access, "fields": [
                    { "name": "name", "label": "Nombre", "kind": "text" }] }] }))
            .unwrap()
        };
        let things: Section = serde_json::from_value(json!({
            "id": "s", "title": "Things", "fields": [{ "id": "n", "label": "Name", "kind": "text" }] }))
        .unwrap();
        let have = [things];
        let said = unknown_list(&plugin("Cosas", "read"), &have).unwrap();
        assert!(
            said.contains("`Cosas`") && said.contains("`Things`"),
            "{said}"
        );
        assert_eq!(unknown_list(&plugin("Things", "read"), &have), None);
        assert_eq!(unknown_list(&plugin("Cosas", "write"), &have), None);
        assert_eq!(unknown_list(&plugin("Cosas", "read"), &[]), None);
    }

    #[test]
    fn the_example_is_a_plugin_and_the_guide_reaches_the_model_whole() {
        let mut example: Json = serde_json::from_str(EXAMPLE).unwrap();
        example["code"] = json!(EXAMPLE_CODE);
        let OfferInput {
            name,
            icon,
            tables,
            code,
        } = serde_json::from_value(example).unwrap();
        let plugin = Plugin {
            id: "made-1".into(),
            name,
            icon,
            version: "1".into(),
            source: "chat".into(),
            tables,
            code,
        };
        plugin.check().unwrap();
        let guide = json!({ "guide": format!("{GUIDE}{EXAMPLE}{EXAMPLE_CODE}"), "yours": [] });
        let (shown, _) = crate::section_tools::distiller()(PLUGINS_GUIDE, &guide).unwrap();
        assert_eq!(shown, guide.to_string());
    }
}
