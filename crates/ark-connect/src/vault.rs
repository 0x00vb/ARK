//! The Vault (ADR 0179): logins and tokens the person keeps. A record says what an item is and
//! where it is for; its value is only in [`Secrets`], under the item's id. Nothing here gives a
//! value back: it goes in, and later slices use it inside the host.
//!
//! An agent asks with `vault.ask`. The person answers on a card ARK draws; what they type goes
//! to the host by its own call, so the model hears only whether the item was saved.

use std::sync::Arc;

use ark_core::{ActionDescriptor, RiskTier};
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
        let site = Site::parse(&self.site)?;
        let within = |text: String, max: usize, what: &'static str| {
            let text = text.trim().to_string();
            match text.chars().count() > max {
                true => Err(VaultError::TooLong(what)),
                false => Ok(text),
            }
        };
        let name = within(self.name, MAX_NAME, "the name")?;
        Ok(Checked {
            kind: self.kind,
            name: if name.is_empty() {
                site.host().to_string()
            } else {
                name
            },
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

    /// Keep a new item. The same login (site and user) or token (site and name) is replaced, so
    /// giving it again never makes two.
    pub fn save(&self, fields: Fields, value: SecretValue) -> Result<Item, VaultError> {
        let c = fields.checked()?;
        let same = self.list()?.into_iter().find(|i| {
            i.kind == c.kind
                && i.site == c.site
                && match c.kind {
                    Kind::Login => i.user == c.user,
                    Kind::Token => i.name == c.name,
                }
        });
        let new = same.is_none();
        let item = Item {
            id: same.map_or_else(|| format!("{ID_PREFIX}{}", uuid::Uuid::new_v4()), |i| i.id),
            kind: c.kind,
            name: c.name,
            site: c.site,
            user: c.user,
            note: c.note,
            updated_ms: ark_os::time::now_ms(),
            needs_value: false,
        };
        self.secrets.set(&item.id, &value.0)?;
        if let Err(e) = self.put(&item) {
            // A value with no record would stay for ever.
            if new {
                self.secrets.delete(&item.id)?;
            }
            return Err(e);
        }
        Ok(item)
    }

    /// Change what an item says about itself; its value stays.
    pub fn edit(&self, id: &str, fields: Fields) -> Result<Item, VaultError> {
        let old = self.get(id)?;
        let c = fields.checked()?;
        // A value given for one site is not moved to another.
        if c.site != old.site || c.kind != old.kind {
            return Err(VaultError::Site("make a new item for another site"));
        }
        let item = Item {
            name: c.name,
            user: c.user,
            note: c.note,
            updated_ms: ark_os::time::now_ms(),
            ..old
        };
        self.put(&item)?;
        Ok(item)
    }

    /// Give an item a new value.
    pub fn replace(&self, id: &str, value: SecretValue) -> Result<Item, VaultError> {
        let mut item = self.get(id)?;
        self.secrets.set(&item.id, &value.0)?;
        item.updated_ms = ark_os::time::now_ms();
        item.needs_value = false;
        self.put(&item)?;
        Ok(item)
    }

    /// Remove an item. Its value goes first and at once.
    pub fn delete(&self, id: &str) -> Result<Item, VaultError> {
        let item = self.get(id)?;
        self.secrets.delete(&item.id)?;
        self.store.delete_record(RECORD, &item.id)?;
        Ok(item)
    }

    /// Undo a delete: the item without its value, which it says it needs.
    pub fn restore(&self, mut item: Item) -> Result<Item, VaultError> {
        let ours = item
            .id
            .strip_prefix(ID_PREFIX)
            .is_some_and(|u| uuid::Uuid::parse_str(u).is_ok());
        if !ours {
            return Err(VaultError::Missing);
        }
        if self.store.get_record(RECORD, &item.id)?.is_some() {
            return Err(VaultError::Exists);
        }
        let c = Fields {
            kind: item.kind,
            site: item.site.host().into(),
            name: item.name,
            user: item.user,
            note: item.note,
        }
        .checked()?;
        item = Item {
            name: c.name,
            user: c.user,
            note: c.note,
            needs_value: true,
            ..item
        };
        self.put(&item)?;
        Ok(item)
    }
}

/// `vault.ask`.
pub struct VaultTool(pub Vault);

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
            "ask the person to keep a login or a token in ARK's Vault. They answer on a card in this chat; you never see the value, and you must not ask for it in a message. No action can use a saved value yet",
            RiskTier::Mutate,
        )
        .person_only()
        .when_declined(NOT_GIVEN)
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
        Ok(Some(Prepared {
            input: json!({
                "site": ask.site,
                "kind": ask.kind,
                "why": ark_os::text::clip(ask.why.trim(), MAX_WHY),
                "asked_ms": ark_os::time::now_ms(),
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
            .save(login("https://Example.com/login", "ana"), value("first"))
            .unwrap();
        assert_eq!(
            (item.site.host(), item.name.as_str()),
            ("example.com", "example.com")
        );
        assert_eq!(secrets.get(&item.id).unwrap().as_deref(), Some("first"));
        // The same login again is the same item.
        let again = vault
            .save(login("example.com", "ana"), value("second"))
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
    fn restore_cannot_take_another_secrets_key() {
        let (_dir, vault, _) = vault();
        let mut item = vault.save(login("example.com", "ana"), value("v")).unwrap();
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
}
