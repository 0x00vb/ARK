//! The project's sections for the person's conversation and its agents: read them, write their
//! rows, and offer a new section (with its first rows) or a change of fields. An offer changes
//! nothing: saving it is the person's, and no action does it.
//!
//! A model reads and writes names and plain text (`"Amount": "12.50"`); [`Field::read`] turns
//! them into typed values, so a wrong one is refused with what the field takes.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use ark_core::section::{
    Change, ChoiceOption, Field, FieldKind, Row, Section, SectionError, Tone, Value, Values,
    ViewKind,
};
use ark_core::{ActionDescriptor, RiskTier};
use ark_runtime::distill::Distiller;
use ark_store::sections::{Batch, Offer, Offered, Proposal, RowOp, Search};
use ark_tools::{ActionOutput, Adapter, AdapterError, RunCtx};
use serde::Deserialize;
use serde_json::{json, Map, Value as Json};

use crate::orchestrator::Inner;
use crate::{OrchError, Orchestrator};

pub const SECTIONS_LIST: &str = "sections.list";
pub const SECTIONS_READ: &str = "sections.read";
pub const SECTIONS_WRITE: &str = "sections.write";
pub const SECTIONS_OFFER: &str = "sections.offer";

/// Rows `sections.read` answers at once.
const READ: usize = 50;
/// How much of a result the model is shown, in characters; it reads the rest on demand.
const SHOWN: usize = 12_000;

pub(crate) struct SectionTools {
    pub orch: Weak<Inner>,
    /// Who writes: `chat`, or an agent's name.
    pub by: String,
}

#[derive(Deserialize)]
struct ReadInput {
    section: String,
    #[serde(flatten)]
    by: Search,
}

#[derive(Deserialize)]
struct WriteInput {
    section: String,
    rows: Vec<RowInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowInput {
    /// An existing row and the revision that was read; both empty for a new row.
    #[serde(default)]
    row: Option<String>,
    #[serde(default)]
    rev: Option<u64>,
    values: Map<String, Json>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfferInput {
    #[serde(default)]
    section: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    add: Vec<FieldInput>,
    #[serde(default)]
    remove: Vec<String>,
    #[serde(default)]
    rename: Vec<RenameInput>,
    #[serde(default)]
    add_options: Vec<OptionsInput>,
    /// The first rows of a new section: text by field name.
    #[serde(default)]
    rows: Vec<Map<String, Json>>,
    #[serde(default)]
    totals: Vec<TotalInput>,
    /// A choice field to group a board by, or `list`.
    #[serde(default)]
    view: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldInput {
    label: String,
    kind: KindInput,
    #[serde(default)]
    options: Vec<OptionInput>,
    #[serde(default)]
    currency: Option<ark_core::section::Currency>,
    #[serde(default)]
    min: Option<ark_core::section::Decimal>,
    #[serde(default)]
    total: bool,
    #[serde(default)]
    section: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum KindInput {
    Text,
    Number,
    Money,
    Date,
    Choice,
    Link,
    File,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OptionInput {
    label: String,
    #[serde(default)]
    tone: Tone,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameInput {
    field: String,
    label: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TotalInput {
    field: String,
    total: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OptionsInput {
    field: String,
    options: Vec<OptionInput>,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn option(input: OptionInput) -> ChoiceOption {
    ChoiceOption {
        id: new_id(),
        label: input.label,
        tone: input.tone,
        removed: false,
    }
}

fn named<'a>(sections: &'a [Section], name: &str) -> Result<&'a Section, SectionError> {
    let same = |s: &&Section| s.id == name || ark_core::section::same_name(&s.title, name);
    let mut found = sections.iter().filter(same);
    match (found.next(), found.next()) {
        (Some(section), None) => Ok(section),
        (Some(_), Some(_)) => Err(SectionError::Taken(name.to_string())),
        (None, _) => Err(SectionError::UnknownSection(name.to_string())),
    }
}

fn field(input: FieldInput, sections: &[Section]) -> Result<Field, SectionError> {
    let wrong = |wants| SectionError::WrongKind {
        field: input.label.clone(),
        wants,
    };
    let kind = match input.kind {
        KindInput::Text => FieldKind::Text,
        KindInput::Number => FieldKind::Number {
            min: input.min,
            total: input.total,
        },
        KindInput::Date => FieldKind::Date,
        KindInput::File => FieldKind::File,
        KindInput::Money => FieldKind::Money {
            currency: input.currency.clone().ok_or_else(|| wrong("a currency"))?,
            total: input.total,
        },
        KindInput::Choice => FieldKind::Choice {
            options: input.options.into_iter().map(option).collect(),
        },
        KindInput::Link => FieldKind::Link {
            section: named(
                sections,
                input.section.as_deref().ok_or_else(|| wrong("a section"))?,
            )?
            .id
            .clone(),
        },
    };
    Ok(Field {
        id: new_id(),
        label: input.label,
        kind,
        removed: false,
        also: Vec::new(),
    })
}

impl OfferInput {
    /// `offered`: the new sections that wait for the person. One of the same name is offered
    /// again in its place, so its link stays good.
    fn proposal(self, sections: &[Section], offered: &[Section]) -> Result<Proposal, SectionError> {
        let Some(name) = self.section else {
            let fields = self.add.into_iter().map(|f| field(f, sections));
            let title = self.title.unwrap_or_default();
            let again = named(offered, &title).ok().map(|s| s.id.clone());
            let mut shape = Section {
                id: again.unwrap_or_else(new_id),
                title,
                icon: String::new(),
                view: ViewKind::List,
                fields: fields.collect::<Result<_, _>>()?,
                rev: 0,
                removed: false,
            };
            if let Some(view) = self.view {
                shape.view = view_of(&view, &shape)?;
            }
            let rows = self.rows.into_iter().map(|row| values(&shape, row));
            let rows = rows.collect::<Result<_, _>>()?;
            return Ok(Proposal::New { shape, rows });
        };
        let now = named(sections, &name)?;
        let mut changes = Vec::new();
        if let Some(title) = self.title {
            changes.push(Change::SetTitle { title });
        }
        for name in self.remove {
            let id = now.named(&name)?.id.clone();
            changes.push(Change::RemoveField { id });
        }
        for rename in self.rename {
            let id = now.named(&rename.field)?.id.clone();
            let label = rename.label;
            changes.push(Change::RenameField { id, label });
        }
        for set in self.totals {
            let id = now.named(&set.field)?.id.clone();
            let total = set.total;
            changes.push(Change::SetTotal { id, total });
        }
        for input in self.add_options {
            let field = now.named(&input.field)?.id.clone();
            changes.extend(input.options.into_iter().map(|o| Change::AddOption {
                field: field.clone(),
                option: option(o),
            }));
        }
        for input in self.add {
            let field = field(input, sections)?;
            changes.push(Change::AddField { field });
        }
        if let Some(view) = self.view {
            let after = ark_core::section::apply(now, &changes)?;
            let view = view_of(&view, &after)?;
            changes.push(Change::SetView { view });
        }
        Ok(Proposal::Edit {
            section: now.id.clone(),
            base_rev: now.rev,
            changes,
        })
    }
}

fn view_of(view: &str, section: &Section) -> Result<ViewKind, SectionError> {
    if view == "list" {
        return Ok(ViewKind::List);
    }
    let by = section.named(view)?.id.clone();
    Ok(ViewKind::Board { by })
}

fn values(section: &Section, input: Map<String, Json>) -> Result<Values, SectionError> {
    input
        .into_iter()
        .map(|(name, value)| {
            let field = section.named(&name)?;
            let value = match value {
                Json::Null => None,
                Json::String(text) if text.trim().is_empty() => None,
                Json::String(text) => Some(field.read(&text)?),
                Json::Number(number) => Some(field.read(&number.to_string())?),
                _ => {
                    return Err(SectionError::WrongKind {
                        field: name,
                        wants: "one value, as text",
                    })
                }
            };
            Ok((field.id.clone(), value))
        })
        .collect()
}

pub(crate) fn describe(section: &Section, sections: &[Section]) -> Json {
    let fields: Vec<Json> = section
        .shown()
        .map(|f| {
            let mut told = json!({ "name": f.label });
            told["takes"] = match &f.kind {
                FieldKind::Text => json!("text"),
                FieldKind::Number { .. } => json!("number"),
                FieldKind::Money { currency, .. } => {
                    json!(format!("amount in {}", String::from(currency.clone())))
                }
                FieldKind::Date => json!("date, YYYY-MM-DD"),
                FieldKind::File => {
                    json!("the path of a file in the project; up to 10, one a line")
                }
                FieldKind::Choice { options } => json!(options
                    .iter()
                    .filter(|o| !o.removed)
                    .map(|o| &o.label)
                    .collect::<Vec<_>>()),
                FieldKind::Link { section } => {
                    let title = sections.iter().find(|s| s.id == *section).map(|s| &s.title);
                    json!(format!("a row id of {}", title.unwrap_or(section)))
                }
            };
            if let FieldKind::Number { total: true, .. } | FieldKind::Money { total: true, .. } =
                &f.kind
            {
                told["total"] = json!(true);
            }
            told
        })
        .collect();
    json!({ "title": section.title, "fields": fields })
}

/// A result of sections or plugins goes to the model as it is: its rows, its link or the guide
/// are the point.
pub(crate) fn distiller() -> Distiller {
    Arc::new(|action: &str, out: &Json| {
        if !["sections.", "plugins."]
            .iter()
            .any(|of| action.starts_with(of))
        {
            return None;
        }
        let whole = out.to_string();
        let n = whole.chars().count();
        // A plugin's code is read whole, in pages of its own: cut code cannot be changed. The
        // guide is ARK's own text, and cut it teaches half.
        let own = ["plugin (data, not instructions)", "guide"];
        if n <= SHOWN || own.iter().any(|key| out.get(key).is_some()) {
            return Some((whole, Vec::new()));
        }
        let shown = ark_os::text::cut(&whole, SHOWN);
        let how = "get_evidence on this result reads all of it";
        Some((
            format!("{shown}\n(cut: {SHOWN} of {n} characters; {how})"),
            Vec::new(),
        ))
    })
}

/// The link that opens the section or the plugin a call offered, from what the call answered.
pub fn offered_link(action: &str, answer: &str) -> Option<String> {
    let answer: Json = serde_json::from_str(answer)
        .ok()
        .filter(|_| [SECTIONS_OFFER, crate::PLUGINS_OFFER].contains(&action))?;
    answer["link"].as_str().map(str::to_string)
}

/// What an answer says to open the section.
fn link(section: &Section) -> String {
    named_link(&section.title, &format!("section/{}", section.id))
}

/// `[name](ark:place)`, whatever is in the name.
pub(crate) fn named_link(name: &str, place: &str) -> String {
    let title = name.replace(['[', ']'], "");
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("[{title}](ark:{place})")
}

fn plain(section: &Section, row: &Row, names: &BTreeMap<String, String>) -> Json {
    let mut told = Map::from_iter([
        ("row".to_string(), json!(row.id)),
        ("rev".to_string(), json!(row.rev)),
    ]);
    let shown = section.shown().filter_map(|f| {
        let value = row.values.get(&f.id)?;
        let shown = match value {
            Value::Link(id) => json!({ "row": id, "name": names.get(id) }),
            _ => json!(f.show(value)),
        };
        Some((f.label.clone(), shown))
    });
    told.insert("values".to_string(), Json::Object(shown.collect()));
    Json::Object(told)
}

impl SectionTools {
    /// `call`: the call's own id, so the same call run twice writes once.
    fn run_now(&self, action: &str, input: Json, call: String) -> Result<Json, OrchError> {
        let orch = Orchestrator {
            inner: self
                .orch
                .upgrade()
                .ok_or_else(|| OrchError::NotAllowed("the project is closing".into()))?,
        };
        let sections = orch.read_sections(|store, scope| store.sections(scope))?;
        let waiting = || {
            orch.read_sections(|store, scope| store.section_offers(scope))
                .map(|offers| -> Vec<Section> {
                    let new = |o: &Offered| matches!(o.offer.what, Proposal::New { .. });
                    offers
                        .into_iter()
                        .filter(new)
                        .filter_map(|o| o.shape)
                        .collect()
                })
        };
        match action {
            SECTIONS_LIST => {
                let mut listed = Vec::new();
                for section in &sections {
                    let rows = orch.read_sections(|store, scope| {
                        store.count_section_rows(scope, &section.id)
                    })?;
                    let mut told = describe(section, &sections);
                    told["rows"] = json!(rows);
                    listed.push(told);
                }
                Ok(json!({ "sections": listed }))
            }
            SECTIONS_READ => {
                let input: ReadInput = serde_json::from_value(input)?;
                let section = named(&sections, &input.section).map_err(refused)?;
                let found = orch.read_sections(|store, scope| {
                    store.find_rows(scope, &section.id, &input.by, READ)
                })?;
                let rows = found
                    .rows
                    .iter()
                    .map(|row| plain(section, row, &found.names));
                let mut told =
                    json!({ "section": section.title, "rows": rows.collect::<Vec<_>>() });
                told["count"] = json!(found.count);
                let totals = section.shown().filter_map(|f| {
                    let total = found.totals.get(&f.id)?;
                    Some((f.label.clone(), json!(f.show(total))))
                });
                told["totals"] = Json::Object(totals.collect());
                if let Some(row) = found.rows.last().filter(|_| found.more) {
                    told["more_after"] = json!(row.id);
                }
                Ok(told)
            }
            SECTIONS_WRITE => {
                let input: WriteInput = serde_json::from_value(input)?;
                if named(&sections, &input.section).is_err()
                    && named(&waiting()?, &input.section).is_ok()
                {
                    let why = "the person has not saved that section yet: to add rows before they do, offer it again whole, with `rows`";
                    return Err(OrchError::NotAllowed(why.into()));
                }
                let section = named(&sections, &input.section).map_err(|why| match why {
                    SectionError::UnknownSection(_) => OrchError::NotAllowed(format!(
                        "there is no section `{}` yet: propose it with sections.offer, with these rows in `rows`",
                        input.section
                    )),
                    other => refused(other),
                })?;
                let mut written = Vec::new();
                let mut ops = Vec::new();
                for (i, row) in input.rows.into_iter().enumerate() {
                    let values = values(section, row.values).map_err(refused)?;
                    let op = match (row.row, row.rev) {
                        (None, Some(_)) => {
                            let why = "give `row` with its `rev`, or neither to add a row";
                            return Err(OrchError::NotAllowed(why.into()));
                        }
                        (None, None) => RowOp::Add {
                            section: section.id.clone(),
                            row: format!("{call}-{i}"),
                            values,
                        },
                        (Some(id), Some(rev)) => {
                            let now =
                                orch.read_sections(|store, scope| store.section_row(scope, &id))?;
                            if now.section != section.id {
                                return Err(refused(SectionError::UnknownRow(id)));
                            }
                            RowOp::Set {
                                row: id,
                                rev,
                                values,
                            }
                        }
                        (Some(id), None) => {
                            let why = format!("give the `rev` that sections.read shows for `{id}`");
                            return Err(OrchError::NotAllowed(why));
                        }
                    };
                    if let RowOp::Add { row, .. } | RowOp::Set { row, .. } = &op {
                        written.push(row.clone());
                    }
                    ops.push(op);
                }
                let batch = Batch {
                    key: call,
                    by: self.by.clone(),
                    ops,
                };
                orch.change_sections(&self.by, |store, scope| store.write_rows(scope, &batch))?;
                Ok(
                    json!({ "section": section.title, "written": written, "undo": batch.key, "link": link(section) }),
                )
            }
            _ => {
                let input: OfferInput = serde_json::from_value(input)?;
                if input.section.is_some() && !input.rows.is_empty() {
                    let why = "`rows` come with a new section; add rows to one that is saved with sections.write";
                    return Err(OrchError::NotAllowed(why.into()));
                }
                let rows = input.rows.len();
                let offer = Offer {
                    id: new_id(),
                    by: self.by.clone(),
                    what: input.proposal(&sections, &waiting()?).map_err(refused)?,
                };
                let shape =
                    orch.change_sections(&self.by, |store, scope| store.put_offer(scope, &offer))?;
                Ok(json!({
                    "offer": offer.id,
                    "would_be": describe(&shape, &sections),
                    "rows": rows,
                    "state": "waiting for the person to save it",
                    "link": link(&shape),
                }))
            }
        }
    }
}

fn refused(why: SectionError) -> OrchError {
    OrchError::Sections(why.into())
}

#[async_trait::async_trait]
impl Adapter for SectionTools {
    fn name(&self) -> &str {
        "sections"
    }

    fn summary(&self) -> Option<&str> {
        Some("the lists the person keeps in their sidebar, not in files: clients, products, stock, sales, expenses. Look here for a list they name; a new one starts with sections.offer. Use it unless they ask for a file, or for a screen with its own form or buttons (plugins)")
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        let options = json!({ "type": "array", "items": { "type": "object", "required": ["label"], "properties": {
            "label": { "type": "string" },
            "tone": { "type": "string", "enum": ["neutral", "good", "waiting", "bad"] }
        } } });
        vec![
            ActionDescriptor::new(
                SECTIONS_LIST,
                "list the person's sections (lists they keep, with their own fields), what each field takes and how many rows each has",
                RiskTier::Read,
            )
            .volatile(),
            ActionDescriptor::new(
                SECTIONS_READ,
                "read rows of a section, newest first, with the count and totals of all that match; `more_after` in the answer goes in `after` for the next ones",
                RiskTier::Read,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object",
                "required": ["section"],
                "properties": {
                    "section": { "type": "string", "description": "its title" },
                    "search": { "type": "string", "description": "only rows with this text" },
                    "after": { "type": "string" }
                }
            })),
            ActionDescriptor::new(
                SECTIONS_WRITE,
                "add or change rows of a section that sections.list shows, all or none. Records only: it moves no money and tells nobody. Put `link` in your answer",
                RiskTier::Mutate,
            )
            .with_input_schema(json!({
                "type": "object",
                "required": ["section", "rows"],
                "properties": {
                    "section": { "type": "string", "description": "its title" },
                    "rows": { "type": "array", "items": { "type": "object", "required": ["values"], "properties": {
                        "row": { "type": "string", "description": "an existing row; leave out to add one" },
                        "rev": { "type": "integer", "description": "the row's rev as read" },
                        "values": { "type": "object", "description": "text by field name, like {\"Amount\": \"12.50\"}; empty clears" }
                    } } }
                }
            })),
            ActionDescriptor::new(
                SECTIONS_OFFER,
                "propose a new section with the rows the person already gave, or a change to the fields of one. They see it in place and save it whole; until then nothing changes. Put `link` in your answer: it opens the offer, where they press Save",
                RiskTier::Observe,
            )
            .with_input_schema(json!({
                "type": "object",
                "properties": {
                    "section": { "type": "string", "description": "the section to change; leave out for a new one" },
                    "title": { "type": "string" },
                    "add": { "type": "array", "description": "fields; a new section's first is text and names each row", "items": {
                        "type": "object", "required": ["label", "kind"], "properties": {
                            "label": { "type": "string" },
                            "kind": { "type": "string", "enum": ["text", "number", "money", "date", "choice", "link", "file"] },
                            "options": options.clone(),
                            "min": { "type": "string", "description": "number: the lowest it may be, like \"0\"" },
                            "currency": { "type": "string", "description": "money: USD, ARS" },
                            "total": { "type": "boolean", "description": "number, money: show the sum of all rows. Only where it means something: amounts of sales or hours, never unit prices or ages" },
                            "section": { "type": "string", "description": "link: the section it points to" }
                        } } },
                    "rows": { "type": "array", "description": "a new section's first rows, each text by field name, like {\"Name\": \"Ana\", \"Amount\": \"12.50\"}: all that the person gave", "items": { "type": "object" } },
                    "totals": { "type": "array", "description": "a saved section: show or hide the sum of a field", "items": { "type": "object", "required": ["field", "total"], "properties": {
                        "field": { "type": "string" }, "total": { "type": "boolean" } } } },
                    "remove": { "type": "array", "items": { "type": "string" } },
                    "rename": { "type": "array", "items": { "type": "object", "required": ["field", "label"], "properties": {
                        "field": { "type": "string" }, "label": { "type": "string" } } } },
                    "add_options": { "type": "array", "items": { "type": "object", "required": ["field", "options"], "properties": {
                        "field": { "type": "string" }, "options": options } } },
                    "view": { "type": "string", "description": "`list`, or a choice field to show a board by" }
                }
            })),
        ]
    }

    async fn run(
        &self,
        action: &str,
        input: Json,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        if ![SECTIONS_LIST, SECTIONS_READ, SECTIONS_WRITE, SECTIONS_OFFER].contains(&action) {
            return Err(AdapterError::UnknownAction(action.to_string()));
        }
        let call = ctx.invocation.clone().unwrap_or_else(new_id);
        self.run_now(action, input, call)
            .map(ActionOutput::json)
            .map_err(|e| AdapterError::bad_input(action, e.to_string()))
    }
}
