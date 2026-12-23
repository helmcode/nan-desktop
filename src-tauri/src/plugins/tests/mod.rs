mod defaults;
mod diff;
mod editor;
mod export;
pub mod fault;
mod folder;
mod import;
mod in_project;
mod manifest;
mod migrate;
mod project;
mod runtime;
mod share;
mod start;
mod store;

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::folder::Edit;
use super::manifest::{ConnectorSpec, Manifest};
use super::runtime::{Installed, ReplyPlugins};
use super::store::{self as plugin_store, State};
use crate::skills::BundleFile;
use crate::skills::session::ReplySkills;
use crate::skills::store::Quarantine;

/// The folder of the only skill of the app's plugin `name`.
pub fn app_skill_dir(realm: &Path, name: &str) -> PathBuf {
    plugin_store::dir_in(realm)
        .join(name)
        .join("skills")
        .join(name)
}

/// Add to the whole app a plugin whose only piece is the skill `name`, and
/// give the id of the skill.
pub fn install_skill(realm: &Path, name: &str, files: &[(&str, &str)]) -> String {
    let mut edit = Edit::new(Manifest::new(name, None));
    let files = files.iter().map(|(path, text)| file(path, text)).collect();
    edit.set_skill(name, files);
    let (id, none) = (plugin_store::new_id(), Quarantine::Paths(&[]));
    let (root, state) = (plugin_store::dir_in(realm), State::new(1));
    let plugin = plugin_store::create(&root, &id, name, &[], edit, state, none).unwrap();
    plugin.sidecar.state.skills[name].id.clone()
}

/// The skills of a reply outside any project, with the one the user picked.
pub fn app_skills(
    realm: &Path,
    conn: &Connection,
    profile_id: &str,
    conversation_id: i64,
    picked: Option<&str>,
) -> ReplySkills {
    let plugins = ReplyPlugins::of(&Installed::app(realm), None);
    let picked = picked.and_then(|id| plugins.pick(id));
    plugins.skills(realm, conn, profile_id, conversation_id, picked, None)
}

fn file(path: &str, bytes: impl AsRef<[u8]>) -> BundleFile {
    BundleFile {
        path: path.to_owned(),
        bytes: bytes.as_ref().to_vec(),
    }
}

fn skill_md(name: &str) -> String {
    format!("---\nname: {name}\ndescription: Use it for {name}\n---\n\nDo {name}.\n")
}

/// SKILL.md with a credential that YAML escapes, each in a different place of
/// their header, also where another value replaces it.
fn escaped_secrets(name: &str) -> [String; 6] {
    let secret = |escape: &str| format!(r#""{escape}k-{}""#, "x".repeat(12));
    let short = secret(r"\u0073");
    [
        format!("description: {short}\n"),
        format!("description: Good\nmetadata:\n  title: {short}\n"),
        format!("description: {short}\ndescription: Good\n"),
        format!("description: Good\nmetadata:\n  title: {short}\n  title: Good\n"),
        format!("description: Good\nauthor: {}\n", secret(r"\x73")),
        format!("description: Good\ntags: [{}]\n", secret(r"\U00000073")),
    ]
    .map(|header| format!("---\nname: {name}\n{header}---\n\nDo it.\n"))
}

fn connector(name: &str, url: &str) -> ConnectorSpec {
    let mut spec = ConnectorSpec::default();
    spec.name = name.to_owned();
    spec.url = url.to_owned();
    spec
}

/// A plugin with the connector `linear` and the skill `triage`.
fn sample() -> Edit {
    let mut manifest = Manifest::new("Gestión de incidencias", Some("Sorts the issues"));
    manifest.add_connector(connector("Linear", "https://mcp.linear.app/mcp"));
    let mut edit = Edit::new(manifest);
    edit.set_skill(
        "triage",
        vec![
            file("SKILL.md", skill_md("triage")),
            file("references/labels.md", "# Labels\n"),
        ],
    );
    edit
}
