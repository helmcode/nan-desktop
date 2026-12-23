//! What a Claude Code plugin becomes here (`docs/PLUGINS.md`): its skills and
//! the servers that have a web address. The rest is left out and said so.
//! The values of the headers of a server are never read into the plugin.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Map, Value};

use super::folder::Edit;
use super::manifest::{ConnectorSpec, Manifest, OAuthSpec};
use super::{MAX_CONNECTORS, MAX_SKILLS, PluginError, invalid};
use crate::connectors::model::AuthKind;
use crate::connectors::validate::is_reserved_header;
use crate::skills::{BundleFile, SKILL_MD, SkillError, edit as skill, layout};

pub(super) const CLAUDE_JSON: &str = ".claude-plugin/plugin.json";
pub(super) const MCP_JSON: &str = ".mcp.json";
pub(super) const SKILLS: &str = "skills";

/// What a plugin can have and this app has not: how it is called here, the
/// file or folder it is in, and its key in the manifest.
const PARTS: [(&str, &str, &str); 10] = [
    ("commands", "commands", "commands"),
    ("agents", "agents", "agents"),
    ("hooks", "hooks", "hooks"),
    ("lsp", ".lsp.json", "lspServers"),
    ("output_styles", "output-styles", "outputStyles"),
    ("workflows", "workflows", "workflows"),
    ("bin", "bin", "bin"),
    ("themes", "themes", "themes"),
    ("monitors", "monitors", "monitors"),
    ("channels", "channels", "channels"),
];

/// The parts that are counted, one by `.md` file.
const COUNTED: [&str; 2] = ["commands", "agents"];

/// Texts of a skill that only mean something inside Claude Code.
const ONLY_THERE: [&str; 3] = [
    "${CLAUDE_PLUGIN_ROOT}",
    "${CLAUDE_PLUGIN_DATA}",
    "${user_config.",
];

/// Something of the plugin that is not added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LeftOut {
    Part {
        part: &'static str,
        count: usize,
    },
    Server {
        name: String,
        reason: ServerReason,
    },
    Skill {
        name: String,
        error: SkillError,
    },
    /// The skills after the most a plugin can have.
    TooManySkills {
        names: Vec<String>,
    },
    /// Files of a skill that is added.
    Files {
        skill: String,
        paths: Vec<String>,
    },
    /// The settings the plugin asks for.
    Settings {
        names: Vec<String>,
    },
    /// Other plugins it needs.
    Dependencies {
        names: Vec<String>,
    },
    /// A path of the manifest.
    Path {
        path: String,
        reason: PathReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerReason {
    Local,
    Transport,
    /// Its headers come from a command.
    Command,
    /// Its address needs a setting.
    Setting,
    /// It is a file with a server inside.
    Bundle,
    Invalid,
    /// Its address has a credential.
    Secret,
    TooMany,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PathReason {
    Outside,
    Missing,
    Unreadable,
}

/// Something to know about a piece that is added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    /// The skill uses files or settings that are not added.
    SkillNeedsMore { skill: String },
    /// Part of how the server signs in is not used.
    SignIn { connector: String },
}

pub(super) struct Converted {
    pub edit: Edit,
    /// The skills that do not say when to use them.
    pub undescribed: Vec<String>,
    pub left_out: Vec<LeftOut>,
    pub notices: Vec<Notice>,
    /// The files that say how to reach the servers. They can have credentials,
    /// so none is copied, not even as a file of a skill.
    servers: BTreeSet<String>,
}

impl Converted {
    /// A plugin with nothing to say about it.
    pub fn whole(edit: Edit) -> Self {
        Self {
            edit,
            undescribed: Vec::new(),
            left_out: Vec::new(),
            notices: Vec::new(),
            servers: BTreeSet::new(),
        }
    }
}

/// Convert the plugin with these `files`, found in a folder called `folder`.
pub(super) fn convert(files: &[BundleFile], folder: &str) -> Result<Converted, PluginError> {
    let manifest = match find(files, CLAUDE_JSON) {
        Some(bytes) => json_object(bytes).ok_or_else(|| invalid("source", "manifest"))?,
        None => Map::new(),
    };
    let text = |key: &str| manifest.get(key).and_then(Value::as_str);
    let named = [text("displayName"), text("name"), Some(folder)];
    let name = named
        .into_iter()
        .flatten()
        .find(|name| !Manifest::for_piece(name, None).name.is_empty())
        .unwrap_or("Plugin");
    let mut made = Converted::whole(Edit::new(Manifest::for_piece(name, text("description"))));
    made.add_servers(files, &manifest);
    made.add_skills(files, &manifest, folder);
    made.leave_parts(files, &manifest);
    Ok(made)
}

fn find<'a>(files: &'a [BundleFile], path: &str) -> Option<&'a [u8]> {
    let file = files.iter().find(|file| file.path == path)?;
    Some(&file.bytes)
}

fn json_object(bytes: &[u8]) -> Option<Map<String, Value>> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    }
}

/// The path that a manifest gives, from the root of the plugin and blank for
/// the root itself. `None` if it leaves the plugin.
fn inside(path: &str) -> Option<String> {
    if path.contains(['\\', ':']) || path.starts_with(['/', '~']) {
        return None;
    }
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect();
    (!parts.contains(&"..")).then(|| parts.join("/"))
}

/// Whether `path` is `root`, or is in it.
fn is_in(path: &str, root: &str) -> bool {
    root.is_empty()
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `value`, or each of its values if it is a list.
fn each(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(values)) => values,
        Some(value) => std::slice::from_ref(value),
        None => &[],
    }
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(values) => values.is_empty(),
        Value::Object(values) => values.is_empty(),
        _ => false,
    }
}

impl Converted {
    fn leave_path(&mut self, path: &str, reason: PathReason) {
        let path = path.to_owned();
        self.left_out.push(LeftOut::Path { path, reason });
    }

    // ---------------------------------------------------------- servers --

    fn add_servers(&mut self, files: &[BundleFile], manifest: &Map<String, Value>) {
        let mut servers = Map::new();
        if let Some(bytes) = find(files, MCP_JSON) {
            self.servers.insert(MCP_JSON.to_owned());
            self.read_servers(MCP_JSON, json_object(bytes), &mut servers);
        }
        for source in each(manifest.get("mcpServers")) {
            match source {
                Value::Object(inline) => {
                    self.read_servers(CLAUDE_JSON, Some(inline.clone()), &mut servers);
                }
                Value::String(path) if is_bundle(path) => {
                    self.left_out.push(LeftOut::Server {
                        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                        reason: ServerReason::Bundle,
                    });
                }
                Value::String(path) => match inside(path) {
                    None => self.leave_path(path, PathReason::Outside),
                    Some(at) => match find(files, &at) {
                        None => self.leave_path(path, PathReason::Missing),
                        Some(bytes) => {
                            self.read_servers(path, json_object(bytes), &mut servers);
                            self.servers.insert(at);
                        }
                    },
                },
                Value::Null => {}
                _ => self.leave_path(CLAUDE_JSON, PathReason::Unreadable),
            }
        }
        for (name, server) in servers {
            let added = connector(&name, &server).and_then(|(spec, partial)| {
                let manifest = with(&self.edit.manifest, spec)?;
                Ok((manifest, partial))
            });
            match added {
                Ok((manifest, partial)) => {
                    self.edit.manifest = manifest;
                    if partial {
                        self.notices.push(Notice::SignIn { connector: name });
                    }
                }
                Err(reason) => self.left_out.push(LeftOut::Server { name, reason }),
            }
        }
    }

    /// Add to `servers` the ones that `path` has.
    fn read_servers(
        &mut self,
        path: &str,
        has: Option<Map<String, Value>>,
        servers: &mut Map<String, Value>,
    ) {
        match has.and_then(servers_in) {
            Some(found) => servers.extend(found),
            None => self.leave_path(path, PathReason::Unreadable),
        }
    }

    // ----------------------------------------------------------- skills --

    fn add_skills(&mut self, files: &[BundleFile], manifest: &Map<String, Value>, folder: &str) {
        let mut roots = skills_under(files, SKILLS);
        let has_folder = files.iter().any(|file| is_in(&file.path, SKILLS));
        if !has_folder && find(files, SKILL_MD).is_some() {
            roots.insert(String::new());
        }
        for path in each(manifest.get("skills"))
            .iter()
            .filter_map(Value::as_str)
        {
            let Some(at) = inside(path) else {
                self.leave_path(path, PathReason::Outside);
                continue;
            };
            let found = match find(files, &under(&at, SKILL_MD)) {
                Some(_) => BTreeSet::from([at]),
                None => skills_under(files, &at),
            };
            if found.is_empty() {
                self.leave_path(path, PathReason::Missing);
            }
            roots.extend(found);
        }
        let mut names = Vec::new();
        let mut too_many = Vec::new();
        for root in &roots {
            let called = match root.rsplit('/').next() {
                Some(name) if !name.is_empty() => name,
                _ => folder,
            };
            if names.len() == MAX_SKILLS {
                too_many.push(called.to_owned());
                continue;
            }
            match self.add_skill(files, root, called, &names) {
                Ok(name) => names.push(name),
                Err(error) => self.left_out.push(LeftOut::Skill {
                    name: called.to_owned(),
                    error,
                }),
            }
        }
        if !too_many.is_empty() {
            let names = too_many;
            self.left_out.push(LeftOut::TooManySkills { names });
        }
    }

    /// Add the skill in the folder `root`, under a name that is not `taken`.
    fn add_skill(
        &mut self,
        files: &[BundleFile],
        root: &str,
        folder: &str,
        taken: &[String],
    ) -> Result<String, SkillError> {
        // Its text could have a credential, like any file with servers.
        if self.servers.contains(&under(root, SKILL_MD)) {
            return Err(SkillError::FrontMatterInvalid);
        }
        let mut kept = Vec::new();
        let mut paths = Vec::new();
        let mut described = true;
        for file in files.iter().filter(|file| is_in(&file.path, root)) {
            let path = file.path.strip_prefix(root).unwrap_or(&file.path);
            let path = path.trim_start_matches('/');
            let bytes = if path == SKILL_MD {
                let text = std::str::from_utf8(&file.bytes);
                let text = text.map_err(|_| SkillError::NotUtf8 {
                    path: SKILL_MD.to_owned(),
                })?;
                let adapted = skill::adapt(text, folder, None)?;
                described = adapted.described;
                adapted.text.into_bytes()
            } else if layout::ROOTS.iter().any(|root| is_in(path, root))
                && !self.servers.contains(&file.path)
            {
                file.bytes.clone()
            } else {
                if !root.is_empty() || !is_of_the_plugin(path) {
                    paths.push(path.to_owned());
                }
                continue;
            };
            let path = path.to_owned();
            kept.push(BundleFile { path, bytes });
        }
        let needs_more = kept.iter().any(|file| {
            std::str::from_utf8(&file.bytes)
                .is_ok_and(|text| ONLY_THERE.iter().any(|only| text.contains(only)))
        });
        let made = skill::from_import(kept, taken)?;
        self.edit.set_skill(&made.name, made.files);
        let skill = made.name.clone();
        if !described {
            self.undescribed.push(made.name.clone());
        }
        if !paths.is_empty() {
            let skill = skill.clone();
            self.left_out.push(LeftOut::Files { skill, paths });
        }
        if needs_more {
            self.notices.push(Notice::SkillNeedsMore { skill });
        }
        Ok(made.name)
    }

    // --------------------------------------------------------- the rest --

    fn leave_parts(&mut self, files: &[BundleFile], manifest: &Map<String, Value>) {
        for (part, folder, key) in PARTS {
            let experimental = manifest.get("experimental").and_then(|more| more.get(key));
            let values: Vec<&Value> = [manifest.get(key), experimental]
                .into_iter()
                .flatten()
                .filter(|value| !is_blank(value))
                .collect();
            let mut roots = vec![folder.to_owned()];
            let mut inline = 0;
            for value in values.iter().flat_map(|value| each(Some(value))) {
                match value {
                    Value::String(path) => match inside(path) {
                        Some(at) => roots.push(at),
                        None => self.leave_path(path, PathReason::Outside),
                    },
                    Value::Object(entries) => inline += entries.len(),
                    _ => {}
                }
            }
            let is_one = |path: &str| roots.iter().any(|root| is_in(path, root));
            let found = files.iter().filter(|file| is_one(&file.path));
            let count = if COUNTED.contains(&part) {
                found.filter(|file| file.path.ends_with(".md")).count() + inline
            } else {
                usize::from(!values.is_empty() || found.count() > 0)
            };
            if count > 0 {
                self.left_out.push(LeftOut::Part { part, count });
            }
        }
        let settings = manifest.get("userConfig").and_then(Value::as_object);
        let names: Vec<String> = settings.into_iter().flat_map(Map::keys).cloned().collect();
        if !names.is_empty() {
            self.left_out.push(LeftOut::Settings { names });
        }
        let names: Vec<String> = each(manifest.get("dependencies"))
            .iter()
            .filter_map(|one| one.as_str().or_else(|| one.get("name")?.as_str()))
            .map(str::to_owned)
            .collect();
        if !names.is_empty() {
            self.left_out.push(LeftOut::Dependencies { names });
        }
    }
}

/// Whether `path`, at the root of a plugin that is also a skill, is not a file
/// of the skill.
fn is_of_the_plugin(path: &str) -> bool {
    path.starts_with('.') || PARTS.iter().any(|(_, folder, _)| is_in(path, folder))
}

fn under(root: &str, name: &str) -> String {
    match root {
        "" => name.to_owned(),
        root => format!("{root}/{name}"),
    }
}

/// The folders directly in `root` that have a SKILL.md.
fn skills_under(files: &[BundleFile], root: &str) -> BTreeSet<String> {
    let found = files.iter().filter_map(|file| {
        let folder = file.path.strip_suffix(SKILL_MD)?.strip_suffix('/')?;
        let parent = folder.rsplit_once('/').map_or("", |(parent, _)| parent);
        (parent == root).then(|| folder.to_owned())
    });
    found.collect()
}

fn is_bundle(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".mcpb") || path.ends_with(".dxt")
}

/// The servers of a file: under `mcpServers`, or the whole file. `None` if
/// what is there is not a list of servers.
fn servers_in(mut file: Map<String, Value>) -> Option<Map<String, Value>> {
    match file.remove("mcpServers") {
        Some(Value::Object(servers)) => Some(servers),
        Some(_) => None,
        None => Some(file),
    }
}

/// `manifest` with the connector `spec`, if it takes it.
fn with(manifest: &Manifest, spec: ConnectorSpec) -> Result<Manifest, ServerReason> {
    if manifest.connectors.len() == MAX_CONNECTORS {
        return Err(ServerReason::TooMany);
    }
    let mut manifest = manifest.clone();
    manifest.add_connector(spec);
    manifest.to_bytes().map_err(|_| ServerReason::Invalid)?;
    let safe = manifest.refuse_secrets();
    safe.map_err(|_| ServerReason::Secret).map(|()| manifest)
}

/// The connector for a server, and whether part of how it signs in is lost.
fn connector(name: &str, server: &Value) -> Result<(ConnectorSpec, bool), ServerReason> {
    let has = |key: &str| server.get(key).is_some_and(|value| !is_blank(value));
    let url = server.get("url").and_then(Value::as_str);
    if has("command") {
        return Err(ServerReason::Local);
    }
    match server.get("type").and_then(Value::as_str) {
        Some("http" | "streamable-http" | "sse") => {}
        None if url.is_some() => {}
        Some("stdio") => return Err(ServerReason::Local),
        Some(_) => return Err(ServerReason::Transport),
        None => return Err(ServerReason::Invalid),
    }
    if has("headersHelper") {
        return Err(ServerReason::Command);
    }
    let url = url.ok_or(ServerReason::Invalid)?;
    let url = expand(url).ok_or(ServerReason::Setting)?;
    let mut spec = ConnectorSpec::default();
    spec.name = name.to_owned();
    spec.url = url;
    let headers = server.get("headers").and_then(Value::as_object);
    // The app sets the reserved ones itself.
    let headers: BTreeMap<String, &Value> = headers
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.to_ascii_lowercase(), value))
        .filter(|(name, _)| !is_reserved_header(name))
        .collect();
    let mut partial = false;
    let oauth = server.get("oauth").and_then(Value::as_object);
    if !headers.is_empty() {
        let is_bearer = |(name, value): (&String, &&Value)| {
            let scheme = value.as_str().and_then(|value| value.get(..7));
            name == "authorization"
                && scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("bearer "))
        };
        if headers.len() == 1 && headers.iter().all(is_bearer) {
            spec.auth = AuthKind::Bearer;
        } else {
            spec.auth = AuthKind::Headers;
            spec.header_names = headers.into_keys().collect();
        }
        partial = oauth.is_some_and(|oauth| !oauth.is_empty());
    } else if let Some(oauth) = oauth {
        let read = |key: &str| oauth.get(key).and_then(Value::as_str).and_then(expand);
        let mut made = OAuthSpec::default();
        made.client_id = read("clientId");
        let scopes = read("scopes").unwrap_or_default();
        made.scopes = scopes.split_whitespace().map(str::to_owned).collect();
        let used = |key: &str| match key {
            "clientId" => made.client_id.is_some(),
            "scopes" => read("scopes").is_some(),
            _ => false,
        };
        partial = oauth.keys().any(|key| !used(key));
        spec.oauth = (made != OAuthSpec::default()).then_some(made);
    }
    Ok((spec, partial))
}

/// `text` with the default of each `${NAME:-default}`. `None` if it needs a
/// value that only Claude Code or the user's computer has.
fn expand(text: &str) -> Option<String> {
    let mut made = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${") {
        let (inner, tail) = after.split_once('}')?;
        let (name, default) = inner.split_once(":-")?;
        let is_plain = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !is_plain || name.starts_with("CLAUDE_") || default.contains("${") {
            return None;
        }
        made.push_str(before);
        made.push_str(default);
        rest = tail;
    }
    made.push_str(rest);
    Some(made)
}
