//! Ship one copy per account and update only a verified previous release.
//! A deleted default stays deleted, including across version upgrades.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::store::{self, SIDECAR_DIR};
use super::{BundleFile, SkillError, write_atomic};

/// One default skill: its SKILL.md `name` and its files, by path inside the
/// skill folder.
pub struct DefaultSkill {
    pub name: &'static str,
    pub version: u32,
    pub previous: &'static [&'static str],
    pub files: &'static [(&'static str, &'static [u8])],
}

/// `skill-creator` from github.com/anthropics/skills (Apache-2.0), laid out
/// for the store: see `skill-creator/references/NOTICE.md`.
pub const SKILL_CREATOR: DefaultSkill = DefaultSkill {
    name: "skill-creator",
    version: 2,
    // v1 as installed in 0.2.28, including the store-normalized front matter.
    previous: &["65457e1c1bbb3d9b1851d94918d9826748d3cdb5acfd4a1f69698a0ad749f166"],
    files: &[
        ("SKILL.md", include_bytes!("skill-creator/SKILL.md")),
        (
            "references/LICENSE.txt",
            include_bytes!("skill-creator/references/LICENSE.txt"),
        ),
        (
            "references/NOTICE.md",
            include_bytes!("skill-creator/references/NOTICE.md"),
        ),
        (
            "references/evaluation.md",
            include_bytes!("skill-creator/references/evaluation.md"),
        ),
        (
            "assets/eval_review.html",
            include_bytes!("skill-creator/assets/eval_review.html"),
        ),
    ],
};

/// The skills every user starts with.
pub const DEFAULTS: &[DefaultSkill] = &[SKILL_CREATOR];

/// The file, inside the sidecar folder, that lists the defaults the skills
/// folder already received.
const RECEIVED_FILE: &str = "defaults.json";

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Received {
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub versions: BTreeMap<String, u32>,
}

pub(crate) fn received_path(dir: &Path) -> PathBuf {
    dir.join(SIDECAR_DIR).join(RECEIVED_FILE)
}

pub(crate) fn read_received(dir: &Path) -> Result<Received, SkillError> {
    match std::fs::read_to_string(received_path(dir)) {
        Ok(raw) => serde_json::from_str(&raw).map_err(store::io),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Received::default()),
        Err(_) => Err(SkillError::Io),
    }
}

pub(crate) fn write_received(dir: &Path, received: &Received) -> Result<(), SkillError> {
    let raw = serde_json::to_vec_pretty(received).map_err(|_| SkillError::Io)?;
    write_atomic(&received_path(dir), &raw).map_err(|_| SkillError::Io)
}

pub(crate) fn bundle(default: &DefaultSkill) -> Vec<BundleFile> {
    default
        .files
        .iter()
        .map(|(path, bytes)| BundleFile {
            path: (*path).to_string(),
            bytes: bytes.to_vec(),
        })
        .collect()
}

// Before versioning the receipt had names only. Distinguish that legacy
// case from a same-name user skill, even on the next launch.
pub(crate) const UNVERIFIED: u32 = 0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::layout;

    #[test]
    fn skill_creator_fits_the_store_layout() {
        layout::check_files(&bundle(&SKILL_CREATOR)).unwrap();
        let skill_md = String::from_utf8(SKILL_CREATOR.files[0].1.to_vec()).unwrap();
        assert!(skill_md.starts_with("---\nname: skill-creator\n"));
        for path in ["references/evaluation.md", "assets/eval_review.html"] {
            assert!(skill_md.contains(path), "SKILL.md names {path}");
            assert!(SKILL_CREATOR.files.iter().any(|(file, _)| *file == path));
        }
        assert!(
            SKILL_CREATOR
                .files
                .iter()
                .all(|(name, _)| !name.starts_with("scripts/"))
        );
        let template = include_str!("skill-creator/assets/eval_review.html");
        for external in [
            "<script", "http:", "https:", "<form", "<iframe", "src=", "href=",
        ] {
            assert!(!template.contains(external));
        }
    }
}
