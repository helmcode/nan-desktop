mod defaults;
mod diff;
mod editor;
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
