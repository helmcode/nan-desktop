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

use super::folder::Edit;
use super::manifest::{ConnectorSpec, Manifest};
use crate::skills::BundleFile;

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
