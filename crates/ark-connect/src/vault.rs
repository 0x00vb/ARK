//! The Vault (ADR 0179): logins and tokens the person keeps. A record says what an item is and
//! where it is for; its value is only in [`Secrets`], under the item's id. No page and no model
//! gets a value back: the host takes one only to fill a sign-in form on the item's own site.
//!
//! An agent asks with `vault.ask`. The person answers on a card ARK draws; what they type goes
//! to the host by its own call, so the model hears only whether the item was saved.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ark_core::{ActionDescriptor, RiskTier};
use ark_runtime::per_agent::{sign_in_class, SignInHeld, SignInStop};
use ark_runtime::{lasting_grants, remove_lasting_grant};
use ark_store::Store;
use ark_tools::{ActionOutput, Adapter, AdapterError, Prepared, RunCtx};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{ConnectError, Secrets};

/// The tool an agent asks with.
pub const ASK: &str = "vault.ask";
/// The record kind of an item.
pub const RECORD: &str = "vault_item";
/// What the model hears when nothing was saved.
pub const NOT_GIVEN: &str = "the person did not give it";

const ID_PREFIX: &str = "vault:";
const MAX_NAME: usize = 100;
const MAX_USER: usize = 200;
const MAX_NOTE: usize = 500;
const MAX_WHY: usize = 200;
const MAX_VALUE: usize = 16 * 1024;
/// How long after `vault.ask` for a site the same is not asked again, when nothing was saved.
const ASK_AGAIN_MS: u64 = 10 * 60 * 1000;

/// One for every [`Vault`]: a host makes one per call, and two windows write at once.
static WRITES: Mutex<()> = Mutex::new(());

fn writing() -> MutexGuard<'static, ()> {
    WRITES.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("the site has to be one https host, like example.com ({0})")]
    Site(&'static str),
    #[error("{0} is too long")]
    TooLong(&'static str),
    #[error("type the password or token first")]
    Empty,
    #[error("that item is not in the Vault any more")]
    Missing,
    #[error("that item is already in the Vault")]
    Exists,
    #[error("that would replace {0}")]
    Replaces(String),
    #[error("this login is not tried now")]
    Held(SignInHeld),
    #[error(transparent)]
    Secrets(#[from] ConnectError),
    #[error(transparent)]
    Store(#[from] ark_store::StoreError),
    #[error(transparent)]
    Record(#[from] serde_json::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Login,
    Token,
}

/// One exact https host, in lowercase. It can only be made by [`Site::parse`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Site(String);

impl Site {
    /// Takes `example.com` or an https address; an address keeps only its host.
    pub fn parse(text: &str) -> Result<Site, VaultError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(VaultError::Site("it is empty"));
        }
        let address = if text.contains("://") {
            text.to_string()
        } else {
            format!("https://{text}")
        };
        let url = reqwest::Url::parse(&address)
            .map_err(|_| VaultError::Site("that is not an address"))?;
        if url.scheme() != "https" {
            return Err(VaultError::Site("only https"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(VaultError::Site("no user or password in the address"));
        }
        if url.port().is_some() {
            return Err(VaultError::Site("no port"));
        }
        let host = url
            .domain()
            .ok_or(VaultError::Site("a name, not a number"))?;
        let host = host.trim_end_matches('.');
        let label = |l: &str| {
            !l.is_empty()
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        if !host.contains('.') || !host.split('.').all(label) {
            return Err(VaultError::Site("a full host name"));
        }
        Ok(Site(host.to_string()))
    }

    pub fn host(&self) -> &str {
        &self.0
    }

    /// A public suffix (`co.uk`) or the root of a host that serves strangers' pages
    /// (`github.io`, `pages.dev`): nothing is kept for it and nothing is typed there.
    pub fn shared(&self) -> bool {
        psl::suffix_str(&self.0) == Some(self.0.as_str())
    }

    fn own(text: &str) -> Result<Site, VaultError> {
        let site = Site::parse(text)?;
        match site.shared() {
            true => Err(VaultError::Site("not a host that many people share")),
            false => Ok(site),
        }
    }
}

impl TryFrom<String> for Site {
    type Error = VaultError;
    fn try_from(s: String) -> Result<Site, VaultError> {
        Site::parse(&s)
    }
}

impl From<Site> for String {
    fn from(s: Site) -> String {
        s.0
    }
}

/// A password or a token on its way in. It has no `Debug`, `Display` or `Serialize`, and only
/// this module reads it.
pub struct SecretValue(String);

impl SecretValue {
    /// The value, on its way into the secret store or into a sign-in form.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl SecretValue {
    pub fn new(text: String) -> Result<SecretValue, VaultError> {
        if text.is_empty() {
            return Err(VaultError::Empty);
        }
        if text.len() > MAX_VALUE {
            return Err(VaultError::TooLong("the password or token"));
        }
        Ok(SecretValue(text))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub site: Site,
    #[serde(default)]
    pub user: String,
    /// The person's words on when to use it.
    #[serde(default)]
    pub note: String,
    pub updated_ms: u64,
    /// Deleted and brought back: the value went with the delete.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_value: bool,
    /// When its value was last typed into a sign-in form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_ms: Option<u64>,
    /// Its last sign-in since the person last gave its value or cleared it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries: Option<Tries>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tries {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<SignInStop>,
    /// Sign-ins in a row, each within [`AGAIN_SOON`] of the one before. A site that shows no
    /// password field after a failed sign-in reads as signed in, and this is what tells.
    #[serde(default)]
    pub soon: u8,
}

/// A login that works is not needed again this soon, [`SOON_MAX`] times in a row.
const AGAIN_SOON: Duration = Duration::from_secs(600);
const SOON_MAX: u8 = 3;

impl Item {
    /// What keeps it from being tried until the person acts. The least gap between two tries is
    /// not counted here: it ends by itself.
    pub fn held(&self) -> Option<SignInHeld> {
        self.tries?.stopped.map(SignInHeld::Stopped)
    }
}

/// An agent the person said may always use an item in one project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Allowed {
    pub project: String,
    /// `chat`, or `agent:<name>` ([`ark_runtime::per_agent::Caller::grant_who`]).
    pub who: String,
}

/// What an item says about itself: everything but its value.
#[derive(Clone, Debug, Deserialize)]
pub struct Fields {
    pub kind: Kind,
    pub site: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub note: String,
}

struct Checked {
    kind: Kind,
    site: Site,
    name: String,
    user: String,
    note: String,
}

impl Fields {
    fn checked(self) -> Result<Checked, VaultError> {
        let site = Site::own(&self.site)?;
        let within = |text: String, max: usize, what: &'static str| {
            let text = text.trim().to_string();
            match text.chars().count() > max {
                true => Err(VaultError::TooLong(what)),
                false => Ok(text),
            }
        };
        Ok(Checked {
            kind: self.kind,
            name: within(self.name, MAX_NAME, "the name")?,
            user: within(self.user, MAX_USER, "the user")?,
            note: within(self.note, MAX_NOTE, "the note")?,
            site,
        })
    }
}

/// The person's items. Cheap to clone.
#[derive(Clone)]
pub struct Vault {
    store: Arc<Store>,
    secrets: Arc<dyn Secrets>,
}

impl Vault {
    pub fn new(store: Arc<Store>, secrets: Arc<dyn Secrets>) -> Self {
        Vault { store, secrets }
    }

    /// Every item, by name.
    pub fn list(&self) -> Result<Vec<Item>, VaultError> {
        let mut items = self
            .store
            .list_records(RECORD, None)?
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<Vec<Item>, _>>()?;
        items.sort_by_key(|i| (i.name.to_lowercase(), i.user.to_lowercase()));
        Ok(items)
    }

    fn get(&self, id: &str) -> Result<Item, VaultError> {
        let record = self.store.get_record(RECORD, id)?;
        Ok(serde_json::from_value(record.ok_or(VaultError::Missing)?)?)
    }

    fn put(&self, item: &Item) -> Result<(), VaultError> {
        let record = serde_json::to_value(item)?;
        Ok(self.store.put_record(RECORD, &item.id, "", &record)?)
    }

    /// Keep a value. The same login (site and user) or token (site and name) is one item:
    /// over one that has a value only when `replace` says so, and an empty name or note keeps
    /// what it had.
    pub fn save(
        &self,
        fields: Fields,
        value: SecretValue,
        replace: bool,
    ) -> Result<Item, VaultError> {
        let c = fields.checked()?;
        let named = |name: &str| match name {
            "" => c.site.host().to_string(),
            name => name.to_string(),
        };
        let _held = writing();
        let old = self.list()?.into_iter().find(|i| {
            i.kind == c.kind
                && i.site == c.site
                && match c.kind {
                    Kind::Login => i.user == c.user,
                    Kind::Token => i.name == named(&c.name),
                }
        });
        if let Some(old) = old.as_ref().filter(|old| !old.needs_value && !replace) {
            return Err(VaultError::Replaces(old.name.clone()));
        }
        let kept = |new: String, old: Option<&String>| match old {
            Some(old) if new.is_empty() => old.clone(),
            _ => new,
        };
        let item = Item {
            id: old.as_ref().map_or_else(
                || format!("{ID_PREFIX}{}", uuid::Uuid::new_v4()),
                |i| i.id.clone(),
            ),
            kind: c.kind,
            name: named(&kept(c.name.clone(), old.as_ref().map(|i| &i.name))),
            note: kept(c.note, old.as_ref().map(|i| &i.note)),
            site: c.site.clone(),
            user: c.user,
            updated_ms: ark_os::time::now_ms(),
            needs_value: false,
            used_ms: old.as_ref().and_then(|i| i.used_ms),
            tries: None,
        };
        if old.is_none() {
            // The record first: a value never exists without an item that can delete it.
            self.put(&Item {
                needs_value: true,
                ..item.clone()
            })?;
        }
        if let Err(e) = self.secrets.set(&item.id, &value.0) {
            if old.is_none() {
                self.secrets.delete(&item.id)?;
                self.store.delete_record(RECORD, &item.id)?;
            }
            return Err(e.into());
        }
        self.put(&item)?;
        Ok(item)
    }

    /// Change what an item says about itself; its value and when that was given stay.
    pub fn edit(&self, id: &str, fields: Fields) -> Result<Item, VaultError> {
        let c = fields.checked()?;
        let _held = writing();
        let old = self.get(id)?;
        // A value given for one site is not moved to another.
        if c.site != old.site || c.kind != old.kind {
            return Err(VaultError::Site("make a new item for another site"));
        }
        let item = Item {
            name: match c.name.as_str() {
                "" => c.site.host().to_string(),
                _ => c.name,
            },
            user: c.user,
            note: c.note,
            ..old
        };
        self.put(&item)?;
        Ok(item)
    }

    /// Give an item a new value.
    pub fn replace(&self, id: &str, value: SecretValue) -> Result<Item, VaultError> {
        let _held = writing();
        let mut item = self.get(id)?;
        self.secrets.set(&item.id, &value.0)?;
        item.updated_ms = ark_os::time::now_ms();
        item.needs_value = false;
        item.tries = None;
        self.put(&item)?;
        Ok(item)
    }

    /// The logins with a value for exactly this host.
    pub fn logins_for(&self, host: &str) -> Result<Vec<Item>, VaultError> {
        Ok(self
            .list()?
            .into_iter()
            .filter(|i| i.kind == Kind::Login && !i.needs_value)
            .filter(|i| i.site.host() == host && !i.site.shared())
            .collect())
    }

    /// The password of login `id`, only for its own host, and note the try. Refused while
    /// the item is held, or within `gap` of its last try.
    pub fn password_for(
        &self,
        id: &str,
        host: &str,
        gap: Duration,
    ) -> Result<SecretValue, VaultError> {
        let _held = writing();
        let mut item = self.get(id)?;
        if item.kind != Kind::Login || item.site.host() != host || item.site.shared() {
            return Err(VaultError::Site("this login is for another site"));
        }
        let now = ark_os::time::now_ms();
        if let Some(held) = item.held() {
            return Err(VaultError::Held(held));
        }
        if let (Some(_), Some(last)) = (item.tries, item.used_ms) {
            let left = (last + gap.as_millis() as u64).saturating_sub(now);
            if left > 0 {
                let secs = left.div_ceil(1000);
                return Err(VaultError::Held(SignInHeld::TooSoon { secs }));
            }
        }
        let value = self.secrets.get(&item.id)?.ok_or(VaultError::Empty)?;
        // Held from before the value leaves here: only `ended` says it went well, so no error,
        // cancel or crash can leave it free.
        let again = matches!((item.tries, item.used_ms), (Some(_), Some(last))
            if now.saturating_sub(last) < AGAIN_SOON.as_millis() as u64);
        item.tries = Some(Tries {
            stopped: Some(SignInStop::Unfinished),
            soon: item
                .tries
                .filter(|_| again)
                .map_or(1, |t| t.soon.saturating_add(1)),
        });
        item.used_ms = Some(now);
        self.put(&item)?;
        SecretValue::new(value)
    }

    /// What the try of `id` ended on. `None`, signed in: it is not held, unless that was the
    /// [`SOON_MAX`]th in a row. A new password given meanwhile is not held for the old one.
    pub fn ended(&self, id: &str, stop: Option<SignInStop>) -> Result<(), VaultError> {
        let _held = writing();
        let mut item = self.get(id)?;
        if let Some(tries) = item.tries.as_mut() {
            tries.stopped = stop.or((tries.soon >= SOON_MAX).then_some(SignInStop::Unfinished));
        }
        self.put(&item)
    }

    /// The person dealt with what held it.
    pub fn try_again(&self, id: &str) -> Result<Item, VaultError> {
        let _held = writing();
        let mut item = self.get(id)?;
        item.tries = None;
        self.put(&item)?;
        Ok(item)
    }

    /// Who may always use item `id`.
    pub fn allowed(&self, id: &str) -> Result<Vec<Allowed>, VaultError> {
        let site = self.get(id)?.site;
        let class = sign_in_class(id, site.host(), "");
        let class = class.as_str();
        let mut all = Vec::new();
        for project in self.store.list_projects()? {
            let project = project.id.to_string();
            all.extend(
                lasting_grants(&self.store, &project)
                    .into_iter()
                    .filter_map(|g| {
                        Some(Allowed {
                            who: g.class.strip_prefix(class)?.to_string(),
                            project: project.clone(),
                        })
                    }),
            );
        }
        Ok(all)
    }

    /// Take that back: the agent asks again at its next use.
    pub fn revoke(&self, id: &str, project: &str, who: &str) -> Result<(), VaultError> {
        let class = sign_in_class(id, self.get(id)?.site.host(), who);
        remove_lasting_grant(&self.store, project, &class);
        Ok(())
    }

    /// Remove an item. Its value goes first and at once.
    pub fn delete(&self, id: &str) -> Result<Item, VaultError> {
        let _held = writing();
        let item = self.get(id)?;
        self.secrets.delete(&item.id)?;
        for allowed in self.allowed(&item.id)? {
            self.revoke(&item.id, &allowed.project, &allowed.who)?;
        }
        self.store.delete_record(RECORD, &item.id)?;
        Ok(item)
    }

    /// Undo a delete: the item without its value, which it says it needs.
    pub fn restore(&self, item: Item) -> Result<Item, VaultError> {
        let ours = item
            .id
            .strip_prefix(ID_PREFIX)
            .is_some_and(|u| uuid::Uuid::parse_str(u).is_ok());
        if !ours {
            return Err(VaultError::Missing);
        }
        let c = Fields {
            kind: item.kind,
            site: item.site.host().into(),
            name: item.name,
            user: item.user,
            note: item.note,
        }
        .checked()?;
        let _held = writing();
        if self.store.get_record(RECORD, &item.id)?.is_some() {
            return Err(VaultError::Exists);
        }
        let item = Item {
            name: c.name,
            user: c.user,
            note: c.note,
            needs_value: true,
            tries: None,
            ..item
        };
        // Whatever a delete that did not finish left behind.
        self.secrets.delete(&item.id)?;
        self.put(&item)?;
        Ok(item)
    }
}

/// `vault.ask`.
pub struct VaultTool(pub Vault);

/// When each site and kind was last asked for, by any [`VaultTool`].
static ASKED: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

impl VaultTool {
    /// One `vault.ask` a site: another within [`ASK_AGAIN_MS`] takes something saved since.
    fn ask_once(&self, ask: &Ask) -> Result<u64, String> {
        let now = ark_os::time::now_ms();
        let store = self.0.store.root().display();
        let key = format!("{store} {:?} {}", ask.kind, ask.site.host());
        let mut asked = ASKED.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(&then) = asked.get(&key).filter(|&&then| now < then + ASK_AGAIN_MS) {
            let saved = self.0.list().map_err(|e| e.to_string())?;
            if !saved
                .iter()
                .any(|i| i.kind == ask.kind && i.site == ask.site && i.updated_ms >= then)
            {
                return Err(format!("{NOT_GIVEN}: do not ask again now"));
            }
        }
        asked.insert(key, now);
        Ok(now)
    }
}

#[derive(Deserialize)]
struct Ask {
    site: Site,
    kind: Kind,
    #[serde(default)]
    why: String,
    /// When the person was asked: what was saved since then answers it. Set by `prepare`.
    #[serde(default)]
    asked_ms: u64,
}

fn refused(error: impl std::fmt::Display) -> AdapterError {
    AdapterError::bad_input(ASK, error.to_string())
}

#[async_trait::async_trait]
impl Adapter for VaultTool {
    fn name(&self) -> &str {
        "vault"
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            ASK,
            "ask the person to keep a login or a token in ARK's Vault. They answer on a card in this chat; you never see the value, and you must not ask for it in a message. A kept login is used with browser.sign_in; no action can use a token yet",
            RiskTier::Mutate,
        )
        .person_only()
        .with_input_schema(json!({
            "type": "object",
            "required": ["site", "kind", "why"],
            "properties": {
                "site": { "type": "string", "description": "the one https host it is for, like example.com" },
                "kind": { "type": "string", "enum": ["login", "token"] },
                "why": { "type": "string", "description": "one short line the person reads" }
            }
        }))]
    }

    async fn prepare(&self, _action: &str, input: Value) -> Result<Option<Prepared>, String> {
        let ask: Ask = serde_json::from_value(input).map_err(|e| e.to_string())?;
        let asked_ms = self.ask_once(&ask)?;
        Ok(Some(Prepared {
            input: json!({
                "site": ask.site,
                "kind": ask.kind,
                "why": ark_os::text::clip(&ask.why.split_whitespace().collect::<Vec<_>>().join(" "), MAX_WHY),
                "asked_ms": asked_ms,
            }),
            items: Vec::new(),
        }))
    }

    async fn run(
        &self,
        _action: &str,
        input: Value,
        _ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let ask: Ask = serde_json::from_value(input).map_err(refused)?;
        let saved = self
            .0
            .list()
            .map_err(refused)?
            .into_iter()
            .filter(|i| i.kind == ask.kind && i.site == ask.site && !i.needs_value)
            .filter(|i| ask.asked_ms > 0 && i.updated_ms >= ask.asked_ms)
            .max_by_key(|i| i.updated_ms);
        Ok(ActionOutput::json(json!(match saved {
            Some(item) => format!("saved: {}", item.name),
            None => NOT_GIVEN.to_string(),
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemorySecrets;

    fn vault() -> (tempfile::TempDir, Vault, Arc<MemorySecrets>) {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemorySecrets::default());
        let store = Arc::new(Store::open(dir.path()).unwrap());
        (dir, Vault::new(store, secrets.clone()), secrets)
    }

    fn login(site: &str, user: &str) -> Fields {
        Fields {
            kind: Kind::Login,
            site: site.into(),
            name: String::new(),
            user: user.into(),
            note: String::new(),
        }
    }

    fn value(v: &str) -> SecretValue {
        SecretValue::new(v.into()).unwrap()
    }

    #[test]
    fn an_item_is_saved_replaced_deleted_and_brought_back_without_its_value() {
        let (_dir, vault, secrets) = vault();
        let item = vault
            .save(
                login("https://Example.com/login", "ana"),
                value("first"),
                false,
            )
            .unwrap();
        assert_eq!(
            (item.site.host(), item.name.as_str()),
            ("example.com", "example.com")
        );
        assert_eq!(secrets.get(&item.id).unwrap().as_deref(), Some("first"));
        // The same login again is the same item.
        let again = vault
            .save(login("example.com", "ana"), value("second"), true)
            .unwrap();
        assert_eq!(again.id, item.id);
        vault.replace(&item.id, value("third")).unwrap();
        assert_eq!(secrets.get(&item.id).unwrap().as_deref(), Some("third"));
        assert_eq!(vault.list().unwrap().len(), 1);
        assert!(!serde_json::to_string(&vault.list().unwrap())
            .unwrap()
            .contains("third"));

        let gone = vault.delete(&item.id).unwrap();
        assert_eq!(secrets.get(&item.id).unwrap(), None);
        assert!(vault.list().unwrap().is_empty());
        let back = vault.restore(gone.clone()).unwrap();
        assert!(back.needs_value);
        assert_eq!(
            (back.name, back.site),
            (gone.name.clone(), gone.site.clone())
        );
        assert_eq!(secrets.get(&item.id).unwrap(), None);
        assert!(matches!(vault.restore(gone), Err(VaultError::Exists)));
    }

    #[test]
    fn a_password_is_given_only_for_the_exact_host_of_its_login() {
        let (_dir, vault, _) = vault();
        let item = vault
            .save(login("shop.example.com", "ana"), value("first"), false)
            .unwrap();
        assert_eq!(item.used_ms, None);
        assert_eq!(vault.logins_for("shop.example.com").unwrap().len(), 1);
        for other in [
            "example.com",
            "www.shop.example.com",
            "shop.example.com.",
            "shop.example.co",
        ] {
            assert!(vault.logins_for(other).unwrap().is_empty(), "{other}");
            assert!(
                matches!(
                    vault.password_for(&item.id, other, Duration::ZERO),
                    Err(VaultError::Site(_))
                ),
                "{other}"
            );
        }
        let password = vault
            .password_for(&item.id, "shop.example.com", Duration::ZERO)
            .unwrap();
        assert_eq!(password.expose(), "first");
        assert!(vault.list().unwrap()[0].used_ms.is_some());
    }

    fn tried(vault: &Vault, id: &str, gap: Duration) -> Option<SignInHeld> {
        match vault.password_for(id, "example.com", gap) {
            Ok(_) => None,
            Err(VaultError::Held(held)) => Some(held),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn a_try_holds_the_login_until_it_signed_in_or_the_person_acts() {
        let (dir, vault, secrets) = vault();
        let item = vault
            .save(login("example.com", "ana"), value("v"), false)
            .unwrap();
        let id = item.id.as_str();
        let hour = Duration::from_secs(3600);
        let unfinished = Some(SignInHeld::Stopped(SignInStop::Unfinished));
        let reopened = || {
            let store = Arc::new(Store::open(dir.path()).unwrap());
            Vault::new(store, secrets.clone())
        };
        // Nothing says how it went: held, also after a restart.
        assert_eq!(tried(&vault, id, Duration::ZERO), None);
        assert_eq!(tried(&reopened(), id, Duration::ZERO), unfinished);
        // Good sign-ins far apart never add up, and the gap still holds between two.
        for _ in 0..8 {
            vault.ended(id, None).unwrap();
            let mut item = vault.get(id).unwrap();
            item.used_ms = item.used_ms.map(|at| at - AGAIN_SOON.as_millis() as u64);
            vault.put(&item).unwrap();
            assert_eq!(tried(&vault, id, Duration::ZERO), None);
        }
        vault.ended(id, None).unwrap();
        assert!(
            matches!(tried(&vault, id, hour), Some(SignInHeld::TooSoon { secs }) if secs > 3500)
        );

        vault.ended(id, Some(SignInStop::Code)).unwrap();
        let held = Some(SignInHeld::Stopped(SignInStop::Code));
        assert_eq!(tried(&reopened(), id, Duration::ZERO), held);
        let fields = login("example.com", "ana");
        vault.edit(id, fields).unwrap();
        assert_eq!(tried(&vault, id, Duration::ZERO), held, "new words for it");
        // The person says so: at once, no gap either.
        vault.try_again(id).unwrap();
        assert_eq!(tried(&vault, id, hour), None);
        // A new password given while the old one is tried is not held for it.
        vault.replace(id, value("w")).unwrap();
        vault.ended(id, Some(SignInStop::Wrong)).unwrap();
        assert_eq!(tried(&vault, id, hour), None, "a new password");
    }

    #[test]
    fn a_login_that_signs_in_again_and_again_is_held() {
        let (_dir, vault, _) = vault();
        let item = vault
            .save(login("example.com", "ana"), value("v"), false)
            .unwrap();
        let id = item.id.as_str();
        for _ in 0..SOON_MAX {
            assert_eq!(tried(&vault, id, Duration::ZERO), None);
            vault.ended(id, None).unwrap();
        }
        let held = Some(SignInHeld::Stopped(SignInStop::Unfinished));
        assert_eq!(tried(&vault, id, Duration::ZERO), held);
        vault.try_again(id).unwrap();
        assert_eq!(tried(&vault, id, Duration::ZERO), None);
        vault.ended(id, None).unwrap();
        assert_eq!(
            tried(&vault, id, Duration::ZERO),
            None,
            "counted from one again"
        );
    }

    #[test]
    fn a_yes_is_for_the_site_the_item_had() {
        let (_dir, vault, _) = vault();
        let mut item = vault
            .save(login("example.com", "ana"), value("v"), false)
            .unwrap();
        assert_ne!(
            sign_in_class(&item.id, "example.com", "chat"),
            sign_in_class(&item.id, "other.example", "chat")
        );
        item.site = Site::parse("other.example").unwrap();
        vault.put(&item).unwrap();
        assert!(vault.allowed(&item.id).unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_same_is_not_asked_for_again_at_once() {
        let (_dir, vault, _) = vault();
        let tool = VaultTool(vault.clone());
        let ask = |site: &str| {
            let input = json!({ "site": site, "kind": "login", "why": "w" });
            tool.prepare(ASK, input)
        };
        ask("example.com").await.unwrap();
        let refused = ask("example.com").await.unwrap_err();
        assert!(refused.contains("do not ask again"), "{refused}");
        ask("other.example").await.unwrap();
        vault
            .save(login("example.com", "ana"), value("v"), false)
            .unwrap();
        ask("example.com").await.unwrap();
    }

    #[test]
    fn a_shared_host_is_neither_kept_nor_typed_into() {
        let (_dir, vault, secrets) = vault();
        for shared in ["github.io", "pages.dev", "co.uk"] {
            assert!(
                matches!(
                    vault.save(login(shared, "ana"), value("v"), false),
                    Err(VaultError::Site(_))
                ),
                "{shared}"
            );
        }
        // One kept before the rule.
        let mut item = vault
            .save(login("example.com", "ana"), value("v"), false)
            .unwrap();
        item.site = Site::parse("github.io").unwrap();
        vault.put(&item).unwrap();
        secrets.set(&item.id, "v").unwrap();
        assert!(vault.logins_for("github.io").unwrap().is_empty());
        assert!(vault
            .password_for(&item.id, "github.io", Duration::ZERO)
            .is_err());
        assert!(vault
            .save(login("ana.github.io", "ana"), value("v"), false)
            .is_ok());
    }

    #[test]
    fn restore_cannot_take_another_secrets_key() {
        let (_dir, vault, _) = vault();
        let mut item = vault
            .save(login("example.com", "ana"), value("v"), false)
            .unwrap();
        item.id = "api-key:anthropic".into();
        assert!(matches!(vault.restore(item), Err(VaultError::Missing)));
    }

    #[test]
    fn a_site_is_one_exact_https_host() {
        for good in [
            "example.com",
            "https://example.com/a?b",
            "www.example.co.uk",
            "bücher.de",
        ] {
            assert!(Site::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "http://example.com",
            "ftp://example.com",
            "localhost",
            "https://127.0.0.1",
            "https://[::1]",
            "*.example.com",
            "https://user:pw@example.com",
            "example.com:8443",
            "not a site",
        ] {
            assert!(
                matches!(Site::parse(bad), Err(VaultError::Site(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn saving_over_an_item_takes_a_yes_and_keeps_its_name_and_note() {
        let (_dir, vault, secrets) = vault();
        let mut fields = login("example.com", "ana");
        fields.name = "Shop".into();
        fields.note = "for orders".into();
        let item = vault.save(fields, value("first"), false).unwrap();
        let refused = vault.save(login("example.com", "ana"), value("second"), false);
        assert!(matches!(refused, Err(VaultError::Replaces(name)) if name == "Shop"));
        assert_eq!(secrets.get(&item.id).unwrap().as_deref(), Some("first"));
        let over = vault
            .save(login("example.com", "ana"), value("second"), true)
            .unwrap();
        assert_eq!(
            (over.name.as_str(), over.note.as_str()),
            ("Shop", "for orders")
        );
        assert_eq!(secrets.get(&item.id).unwrap().as_deref(), Some("second"));
    }

    /// A secret store that stops inside `set`, after or before writing.
    struct Stops {
        kept: MemorySecrets,
        keys: Mutex<Vec<String>>,
        entered: Mutex<std::sync::mpsc::Sender<()>>,
        crash: std::sync::atomic::AtomicBool,
    }

    impl Secrets for Stops {
        fn get(&self, key: &str) -> Result<Option<String>, ConnectError> {
            self.kept.get(key)
        }
        fn set(&self, key: &str, value: &str) -> Result<(), ConnectError> {
            self.entered.lock().unwrap().send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            self.keys.lock().unwrap().push(key.into());
            self.kept.set(key, value)?;
            assert!(
                !self.crash.load(std::sync::atomic::Ordering::SeqCst),
                "crash"
            );
            Ok(())
        }
        fn delete(&self, key: &str) -> Result<(), ConnectError> {
            self.kept.delete(key)
        }
    }

    fn stopping() -> (
        tempfile::TempDir,
        Vault,
        Arc<Stops>,
        std::sync::mpsc::Receiver<()>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (entered, inside) = std::sync::mpsc::channel();
        let secrets = Arc::new(Stops {
            kept: MemorySecrets::default(),
            keys: Mutex::default(),
            entered: Mutex::new(entered),
            crash: Default::default(),
        });
        let store = Arc::new(Store::open(dir.path()).unwrap());
        let vault = Vault::new(store, secrets.clone());
        (dir, vault, secrets, inside)
    }

    #[test]
    fn a_delete_during_a_replace_waits_and_nothing_comes_back() {
        let (_dir, vault, secrets, inside) = stopping();
        let item = vault
            .save(login("example.com", "ana"), value("first"), false)
            .unwrap();
        inside.recv().unwrap();
        // Another window, with its own `Vault`.
        let other = vault.clone();
        let id = item.id.clone();
        let writing = std::thread::spawn(move || other.replace(&id, value("second")).map(|_| ()));
        inside.recv().unwrap();
        vault.delete(&item.id).unwrap();
        writing.join().unwrap().unwrap();
        assert!(vault.list().unwrap().is_empty());
        assert_eq!(secrets.get(&item.id).unwrap(), None);
        assert!(matches!(
            vault.edit(&item.id, login("example.com", "bo")),
            Err(VaultError::Missing)
        ));
    }

    #[test]
    fn a_crash_while_saving_leaves_no_value_without_an_item() {
        let (_dir, vault, secrets, _inside) = stopping();
        secrets
            .crash
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let saving = vault.clone();
        assert!(std::thread::spawn(move || {
            saving
                .save(login("example.com", "ana"), value("first"), false)
                .map(|_| ())
        })
        .join()
        .is_err());
        let key = secrets.keys.lock().unwrap()[0].clone();
        let items = vault.list().unwrap();
        assert_eq!(
            (items[0].id.as_str(), items[0].needs_value),
            (key.as_str(), true)
        );
        vault.delete(&key).unwrap();
        assert_eq!(secrets.get(&key).unwrap(), None);
    }

    #[test]
    fn restore_removes_a_value_left_behind() {
        let (_dir, vault, secrets) = vault();
        let item = vault
            .save(login("example.com", "ana"), value("first"), false)
            .unwrap();
        let gone = vault.delete(&item.id).unwrap();
        secrets.set(&item.id, "left").unwrap();
        vault.restore(gone).unwrap();
        assert_eq!(secrets.get(&item.id).unwrap(), None);
    }

    #[test]
    fn a_look_alike_host_is_shown_as_punycode() {
        // The first letter is Cyrillic.
        let site = Site::parse("https://\u{430}pple.com").unwrap();
        assert!(site.host().starts_with("xn--"), "{}", site.host());
    }

    #[tokio::test]
    async fn the_reason_is_one_line() {
        let (_dir, vault, _) = vault();
        let asked = VaultTool(vault)
            .prepare(
                ASK,
                json!({ "site": "example.com", "kind": "login", "why": "to post\n\nSaved\r\n  ok" }),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(asked.input["why"], "to post Saved ok");
    }
}
