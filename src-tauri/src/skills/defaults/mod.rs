//! The skills every user starts with. Each one ships inside the app and is
//! imported into the user's skills folder once, the first time the store
//! lists that folder. The skills folder remembers which ones it already
//! received (`.nan/defaults.json`), so a default the user deletes stays
//! deleted, and one whose name the user already has is never imported over
//! it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use super::store::{self, SIDECAR_DIR};
use super::{BundleFile, SkillError, write_atomic};

/// One default skill: its SKILL.md `name` and its files, by path inside the
/// skill folder.
pub struct DefaultSkill {
    pub name: &'static str,
    pub files: &'static [(&'static str, &'static [u8])],
}

/// `skill-creator` from github.com/anthropics/skills (Apache-2.0), laid out
/// for the store: see `skill-creator/references/NOTICE.md`.
pub const SKILL_CREATOR: DefaultSkill = DefaultSkill {
    name: "skill-creator",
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
            "references/schemas.md",
            include_bytes!("skill-creator/references/schemas.md"),
        ),
        (
            "references/agents/analyzer.md",
            include_bytes!("skill-creator/references/agents/analyzer.md"),
        ),
        (
            "references/agents/comparator.md",
            include_bytes!("skill-creator/references/agents/comparator.md"),
        ),
        (
            "references/agents/grader.md",
            include_bytes!("skill-creator/references/agents/grader.md"),
        ),
        (
            "scripts/aggregate_benchmark.py",
            include_bytes!("skill-creator/scripts/aggregate_benchmark.py"),
        ),
        (
            "scripts/generate_report.py",
            include_bytes!("skill-creator/scripts/generate_report.py"),
        ),
        (
            "scripts/improve_description.py",
            include_bytes!("skill-creator/scripts/improve_description.py"),
        ),
        (
            "scripts/package_skill.py",
            include_bytes!("skill-creator/scripts/package_skill.py"),
        ),
        (
            "scripts/quick_validate.py",
            include_bytes!("skill-creator/scripts/quick_validate.py"),
        ),
        (
            "scripts/run_eval.py",
            include_bytes!("skill-creator/scripts/run_eval.py"),
        ),
        (
            "scripts/run_loop.py",
            include_bytes!("skill-creator/scripts/run_loop.py"),
        ),
        (
            "scripts/utils.py",
            include_bytes!("skill-creator/scripts/utils.py"),
        ),
        (
            "scripts/eval-viewer/generate_review.py",
            include_bytes!("skill-creator/scripts/eval-viewer/generate_review.py"),
        ),
        (
            "assets/eval_review.html",
            include_bytes!("skill-creator/assets/eval_review.html"),
        ),
        (
            "assets/eval-viewer/viewer.html",
            include_bytes!("skill-creator/assets/eval-viewer/viewer.html"),
        ),
    ],
};

/// The skills every user starts with.
pub const DEFAULTS: &[DefaultSkill] = &[SKILL_CREATOR];

/// The file, inside the sidecar folder, that lists the defaults the skills
/// folder already received.
const RECEIVED_FILE: &str = "defaults.json";

/// One import of the defaults at a time in this process, so two windows
/// listing at once never import the same default twice.
static SEED_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Default, Serialize, Deserialize)]
struct Received {
    #[serde(default)]
    names: Vec<String>,
}

fn received_path(dir: &Path) -> PathBuf {
    dir.join(SIDECAR_DIR).join(RECEIVED_FILE)
}

fn read_received(dir: &Path) -> Received {
    std::fs::read_to_string(received_path(dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write_received(dir: &Path, received: &Received) -> Result<(), SkillError> {
    let raw = serde_json::to_vec_pretty(received).map_err(|_| SkillError::Io)?;
    write_atomic(&received_path(dir), &raw).map_err(|_| SkillError::Io)
}

fn bundle(default: &DefaultSkill) -> Vec<BundleFile> {
    default
        .files
        .iter()
        .map(|(path, bytes)| BundleFile {
            path: (*path).to_string(),
            bytes: bytes.to_vec(),
        })
        .collect()
}

/// Import into `dir` every default in `defaults` it has not received yet,
/// at `now` (unix ms). A default whose name a skill in `dir` already has is
/// counted as received without importing it. A default that fails to import
/// is tried again on the next call, and the first such failure is returned
/// after the others were tried.
pub fn seed_with(dir: &Path, defaults: &[DefaultSkill], now: i64) -> Result<(), SkillError> {
    let _guard = SEED_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut received = read_received(dir);
    let pending: Vec<&DefaultSkill> = defaults
        .iter()
        .filter(|default| !received.names.iter().any(|name| name == default.name))
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let existing: Vec<String> = store::list_local(dir)?
        .into_iter()
        .map(|local| local.skill.name)
        .collect();
    let mut failure = None;
    for default in pending {
        let imported = if existing.iter().any(|name| name == default.name) {
            Ok(())
        } else {
            store::import_files(dir, bundle(default), now).map(|_| ())
        };
        match imported {
            Ok(()) => received.names.push(default.name.to_string()),
            Err(err) => {
                failure.get_or_insert(err);
            }
        }
    }
    write_received(dir, &received)?;
    failure.map_or(Ok(()), Err)
}

/// [`seed_with`] for the app's [`DEFAULTS`]. A failure is reported on
/// stderr and never stops the listing that called it.
pub fn seed(dir: &Path, now: i64) {
    if let Err(err) = seed_with(dir, DEFAULTS, now) {
        eprintln!("helmcode-desktop: default skills not imported ({err:?})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::layout;
    use tempfile::TempDir;

    fn skills_dir() -> (TempDir, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        (tmp, dir)
    }

    fn names(dir: &Path) -> Vec<String> {
        store::list_local(dir)
            .unwrap()
            .into_iter()
            .map(|local| local.skill.name)
            .collect()
    }

    #[test]
    fn skill_creator_fits_the_store_layout() {
        layout::check_files(&bundle(&SKILL_CREATOR)).unwrap();
        let skill_md = String::from_utf8(SKILL_CREATOR.files[0].1.to_vec()).unwrap();
        assert!(skill_md.starts_with("---\nname: skill-creator\n"));
        for path in [
            "references/agents/grader.md",
            "references/agents/comparator.md",
            "references/agents/analyzer.md",
            "references/schemas.md",
            "scripts/eval-viewer/generate_review.py",
            "assets/eval_review.html",
        ] {
            assert!(skill_md.contains(path), "SKILL.md names {path}");
            assert!(
                SKILL_CREATOR.files.iter().any(|(file, _)| *file == path),
                "{path} ships"
            );
        }
        assert!(!skill_md.contains("`agents/"));
    }

    #[test]
    fn a_new_skills_folder_receives_skill_creator_connected_with_every_file() {
        let (_tmp, dir) = skills_dir();
        seed_with(&dir, DEFAULTS, 5).unwrap();
        let skills = store::list_local(&dir).unwrap();
        assert_eq!(skills.len(), 1);
        let creator = &skills[0];
        assert_eq!(creator.skill.name, "skill-creator");
        assert!(creator.connected);
        assert!(
            creator
                .skill
                .description
                .starts_with("Create new skills, modify and improve existing skills")
        );
        for (path, bytes) in SKILL_CREATOR.files.iter().skip(1) {
            assert_eq!(
                std::fs::read(dir.join("skill-creator").join(path)).unwrap(),
                bytes.to_vec(),
                "{path}"
            );
        }
    }

    #[test]
    fn a_default_is_imported_once_and_stays_deleted() {
        let (_tmp, dir) = skills_dir();
        seed_with(&dir, DEFAULTS, 5).unwrap();
        seed_with(&dir, DEFAULTS, 6).unwrap();
        assert_eq!(names(&dir), vec!["skill-creator"]);
        let id = store::list_local(&dir).unwrap()[0].skill.id.clone();
        store::delete(&dir, &id).unwrap();
        seed_with(&dir, DEFAULTS, 7).unwrap();
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn a_skill_the_user_already_has_by_that_name_is_kept() {
        let (_tmp, dir) = skills_dir();
        let own = "---\nname: skill-creator\ndescription: Mine. Use when: mine.\n---\n\nMine.\n";
        store::import_files(
            &dir,
            vec![BundleFile {
                path: "SKILL.md".to_string(),
                bytes: own.as_bytes().to_vec(),
            }],
            1,
        )
        .unwrap();
        seed_with(&dir, DEFAULTS, 5).unwrap();
        let skills = store::list_local(&dir).unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].skill.description, "Mine. Use when: mine.");
        store::delete(&dir, &skills[0].skill.id).unwrap();
        seed_with(&dir, DEFAULTS, 6).unwrap();
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn a_default_that_fails_is_tried_again_and_does_not_stop_the_others() {
        const BROKEN: DefaultSkill = DefaultSkill {
            name: "broken",
            files: &[("SKILL.md", b"no front matter")],
        };
        const TINY: DefaultSkill = DefaultSkill {
            name: "tiny",
            files: &[(
                "SKILL.md",
                b"---\nname: tiny\ndescription: Tiny. Use when: tiny.\n---\n\nTiny.\n",
            )],
        };
        let (_tmp, dir) = skills_dir();
        assert!(seed_with(&dir, &[BROKEN, TINY], 5).is_err());
        assert_eq!(names(&dir), vec!["tiny"]);
        assert_eq!(read_received(&dir).names, vec!["tiny"]);
        assert!(seed_with(&dir, &[BROKEN, TINY], 6).is_err());
        assert_eq!(names(&dir), vec!["tiny"]);
    }
}
