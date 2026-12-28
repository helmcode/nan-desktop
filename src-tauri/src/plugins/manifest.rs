//! `plugin.json`: parsing, validation and writing. Keys the app does not know
//! are kept, so rewriting a file made by another tool loses nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{MAX_CONNECTORS, PluginError, invalid};
use crate::connectors::model::{AuthKind, ConnectorDef, OAuthSettings, Origin};
use crate::connectors::validate::check_def;
use crate::skills::{
    MAX_DESCRIPTION_CHARS, is_valid_name, one_line, refuse_secret, slug_or, to_nfc, unique_name,
};

pub const PLUGIN_JSON: &str = "plugin.json";
/// The `format` this version writes, and the newest it reads.
pub const FORMAT: u64 = 1;
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
pub const MAX_PLUGIN_NAME_CHARS: usize = 120;

type Extra = BTreeMap<String, Value>;

/// Any JSON where no object has the same key twice.
struct NoRepeats;

impl<'de> Deserialize<'de> for NoRepeats {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for NoRepeats {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON without repeated keys")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Self, A::Error> {
        while items.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut items: A) -> Result<Self, A::Error> {
        let mut seen = BTreeSet::new();
        while let Some((key, _)) = items.next_entry::<String, Self>()? {
            if !seen.insert(key) {
                return Err(A::Error::custom("repeated key"));
            }
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    format: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// By slug. A slug is set when the connector is added and survives a
    /// rename: the sidecar finds the connector's id by it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub connectors: BTreeMap<String, ConnectorSpec>,
    #[serde(flatten)]
    extra: Extra,
}

/// A connector as the plugin describes it: no id and no credentials.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorSpec {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub auth: AuthKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<OAuthSpec>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    #[serde(flatten)]
    extra: Extra,
}

impl ConnectorSpec {
    pub fn from_def(def: &ConnectorDef) -> Self {
        let mut spec = Self::default();
        spec.apply(def);
        spec
    }

    /// Take the settings of `def`, keeping the keys the app does not know.
    pub fn apply(&mut self, def: &ConnectorDef) {
        self.name = def.name.clone();
        self.url = def.url.clone();
        self.auth = def.auth;
        self.header_names = def.header_names.clone();
        let mut oauth = self.oauth.take().unwrap_or_default();
        oauth.client_id = def.oauth.client_id.clone();
        oauth.scopes = def.oauth.scopes.clone();
        self.oauth = (oauth != OAuthSpec::default()).then_some(oauth);
    }

    /// The connector this describes, as this person has it: `id` and
    /// `has_secret` come from their sidecar.
    pub fn to_def(&self, id: &str, has_secret: bool) -> ConnectorDef {
        let oauth = self.oauth.clone().unwrap_or_default();
        ConnectorDef {
            id: id.to_owned(),
            name: self.name.trim().to_owned(),
            url: self.url.trim().to_owned(),
            origin: Origin::Mine,
            auth: self.auth,
            header_names: self
                .header_names
                .iter()
                .map(|name| name.trim().to_ascii_lowercase())
                .collect(),
            oauth: OAuthSettings {
                client_id: oauth.client_id,
                scopes: oauth.scopes,
                has_secret,
            },
        }
    }
}

impl Manifest {
    pub fn new(name: &str, description: Option<&str>) -> Self {
        let mut manifest = Self {
            format: FORMAT,
            name: String::new(),
            description: None,
            connectors: BTreeMap::new(),
            extra: Extra::new(),
        };
        manifest.describe(name, description);
        manifest
    }

    /// The manifest of a plugin made from a piece called `name`, with both
    /// texts cut to what a manifest takes.
    pub fn for_piece(name: &str, description: Option<&str>) -> Self {
        let cut = |text: &str, max: usize| -> String {
            let text: String = one_line(text).chars().filter(|c| !c.is_control()).collect();
            text.chars().take(max).collect()
        };
        let name = cut(name, MAX_PLUGIN_NAME_CHARS);
        let description = description.map(|text| cut(text, MAX_DESCRIPTION_CHARS));
        Self::new(&name, description.as_deref())
    }

    /// Set the name and the description, each on one line. A blank
    /// description is none.
    pub fn describe(&mut self, name: &str, description: Option<&str>) {
        self.name = to_nfc(&one_line(name));
        self.description = description
            .map(|text| to_nfc(&one_line(text)))
            .filter(|text| !text.is_empty());
    }

    /// Add a connector under a free slug of its name, which is returned.
    pub fn add_connector(&mut self, spec: ConnectorSpec) -> String {
        let taken: Vec<String> = self.connectors.keys().cloned().collect();
        let slug = unique_name(&slug_or(&spec.name, "connector"), &taken);
        self.connectors.insert(slug.clone(), spec);
        slug
    }

    /// Read and validate the bytes of a `plugin.json`.
    pub fn parse(bytes: &[u8]) -> Result<Self, PluginError> {
        check_size(bytes)?;
        let unreadable = || invalid(PLUGIN_JSON, "invalid");
        // The number is read on its own first: a newer format may not have
        // the shape this version knows.
        let value: Value = serde_json::from_slice(bytes).map_err(|_| unreadable())?;
        match value.get("format").and_then(Value::as_u64) {
            Some(FORMAT) => {}
            Some(newer) if newer > FORMAT => return Err(PluginError::NewerFormat),
            _ => return Err(invalid("format", "invalid")),
        }
        // Every check is made on what was read, and of a repeated key only the
        // last value is.
        serde_json::from_slice::<NoRepeats>(bytes).map_err(|_| unreadable())?;
        let manifest: Self = serde_json::from_value(value).map_err(|_| unreadable())?;
        manifest.check()?;
        Ok(manifest)
    }

    /// The validated file: two spaces, sorted connectors, a final newline.
    pub fn to_bytes(&self) -> Result<Vec<u8>, PluginError> {
        self.check()?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|_| PluginError::Io)?;
        bytes.push(b'\n');
        check_size(&bytes)?;
        Ok(bytes)
    }

    fn check(&self) -> Result<(), PluginError> {
        check_text("name", &self.name, MAX_PLUGIN_NAME_CHARS)?;
        if self.name.trim().is_empty() {
            return Err(invalid("name", "required"));
        }
        if let Some(description) = &self.description {
            check_text("description", description, MAX_DESCRIPTION_CHARS)?;
        }
        if self.connectors.len() > MAX_CONNECTORS {
            return Err(invalid("connectors", "too_many"));
        }
        let mut seen: Vec<ConnectorDef> = Vec::with_capacity(self.connectors.len());
        for (slug, spec) in &self.connectors {
            let field = |field: &str| format!("connectors.{slug}.{field}");
            if !is_valid_name(slug) {
                return Err(invalid(format!("connectors.{slug}"), "invalid"));
            }
            check_text(&field("name"), &spec.name, usize::MAX)?;
            if spec.auth != AuthKind::Headers && !spec.header_names.is_empty() {
                return Err(invalid(field("header_names"), "invalid"));
            }
            if spec.auth != AuthKind::Automatic && spec.oauth.is_some() {
                return Err(invalid(field("oauth"), "invalid"));
            }
            let def = spec.to_def("", false);
            check_def(&def, &seen).map_err(|error| invalid(field(&error.field), error.code))?;
            seen.push(def);
        }
        Ok(())
    }

    /// The manifest with no connector URL: the only place where a plugin of
    /// the app may keep a credential.
    pub fn without_urls(&self) -> Self {
        let mut manifest = self.clone();
        for spec in manifest.connectors.values_mut() {
            spec.url.clear();
        }
        manifest
    }

    /// Refuse a credential anywhere in the file.
    pub fn refuse_secrets(&self) -> Result<(), PluginError> {
        let found = || PluginError::SecretDetected {
            path: PLUGIN_JSON.to_owned(),
        };
        let text = serde_json::to_string(self).map_err(|_| PluginError::Io)?;
        refuse_secret(&text, PLUGIN_JSON).map_err(|_| found())?;
        let specs = self.connectors.values();
        let extras = specs.clone().flat_map(|spec| {
            let oauth = spec.oauth.iter().map(|oauth| &oauth.extra);
            std::iter::once(&spec.extra).chain(oauth)
        });
        let named = std::iter::once(&self.extra)
            .chain(extras)
            .flatten()
            .any(|(key, value)| names_a_secret(key, value));
        if named || specs.into_iter().any(|spec| url_has_secret(&spec.url)) {
            return Err(found());
        }
        Ok(())
    }
}

fn check_size(bytes: &[u8]) -> Result<(), PluginError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(PluginError::TooLarge {
            path: PLUGIN_JSON.to_owned(),
        });
    }
    Ok(())
}

fn check_text(field: &str, text: &str, max: usize) -> Result<(), PluginError> {
    if text.chars().count() > max {
        return Err(invalid(field, "too_long"));
    }
    if text.chars().any(char::is_control) {
        return Err(invalid(field, "invalid"));
    }
    Ok(())
}

/// Whether a key or query parameter called `name` holds a credential.
fn is_secret_name(name: &str) -> bool {
    let name: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    matches!(
        name.as_str(),
        "auth" | "authorization" | "bearer" | "jwt" | "key" | "pwd" | "sig" | "signature"
    ) || [
        "accesskey",
        "apikey",
        "credential",
        "credentials",
        "passwd",
        "password",
        "secret",
        "token",
    ]
    .iter()
    .any(|end| name.ends_with(end))
}

/// Whether `value`, stored under `key`, is or contains a named credential.
fn names_a_secret(key: &str, value: &Value) -> bool {
    match value {
        Value::String(text) => is_secret_name(key) && !text.trim().is_empty(),
        Value::Array(items) => items.iter().any(|item| names_a_secret(key, item)),
        Value::Object(map) => map.iter().any(|(key, value)| names_a_secret(key, value)),
        _ => false,
    }
}

/// Whether the query or the fragment of `raw` carries a credential.
fn url_has_secret(raw: &str) -> bool {
    let Ok(mut url) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    let in_query = |url: &reqwest::Url| {
        url.query_pairs()
            .any(|(name, value)| is_secret_name(&name) && !value.is_empty())
    };
    if in_query(&url) {
        return true;
    }
    let fragment = url.fragment().map(str::to_owned);
    url.set_query(fragment.as_deref());
    in_query(&url)
}
