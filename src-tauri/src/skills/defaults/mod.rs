//! Ship one copy per account and update only a verified previous release.
//! A deleted default stays deleted, including across version upgrades.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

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

/// One import of the defaults at a time in this process, so two windows
/// listing at once never import the same default twice.
static SEED_LOCK: Mutex<()> = Mutex::new(());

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

/// The installer only accepts names in this release, never filesystem paths.
pub(super) fn bundled(name: &str) -> Result<Vec<BundleFile>, SkillError> {
    DEFAULTS
        .iter()
        .find(|d| d.name == name)
        .map(bundle)
        .ok_or(SkillError::NotFound)
}

// Before versioning the receipt had names only. Distinguish that legacy
// case from a same-name user skill, even on the next launch.
pub(crate) const UNVERIFIED: u32 = 0;

fn upgrade(
    dir: &Path,
    current: &store::LocalSkill,
    default: &DefaultSkill,
    known: bool,
) -> Result<bool, SkillError> {
    let Ok(files) = super::install::snapshot(&dir.join(default.name), default.name) else {
        return Ok(false);
    };
    let mut next = bundle(default);
    next.sort_by(|a, b| a.path.cmp(&b.path));
    if files == next {
        return Ok(true);
    }
    if !known
        || !default
            .previous
            .contains(&store::fingerprint(&files, None).as_str())
    {
        return Ok(false);
    }
    let digest = store::fingerprint(&files, Some((current.skill.updated_at, current.connected)));
    let token = format!("{}@{digest}", current.skill.id);
    store::install_global(dir, default.name, &next, current.connected, Some(&token))
        .map(|_| true)
        .map_err(store::io)
}

/// Return the names left for optional review. A failed install is retried
/// later and never prevents the other defaults from being processed.
fn seed_with(dir: &Path, defaults: &[DefaultSkill], now: i64) -> Result<Vec<String>, SkillError> {
    let _guard = SEED_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if [dir, &dir.join(SIDECAR_DIR)]
        .iter()
        .any(|path| std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir()))
    {
        return Err(SkillError::Io);
    }
    let mut received = read_received(dir)?;
    let before = received.clone();
    let mut review = Vec::new();
    let mut failure = None;
    for default in defaults {
        let version = received.versions.get(default.name).copied();
        if version.is_some_and(|v| v >= default.version) {
            continue;
        }
        let known = received.names.iter().any(|n| n == default.name);
        let all = store::list_local(dir)?;
        let result = match all.iter().find(|s| s.skill.name == default.name) {
            Some(local) => upgrade(dir, local, default, known && version != Some(UNVERIFIED)),
            None if known || dir.join(default.name).exists() => Ok(true),
            None => store::import_files(dir, bundle(default), now).map(|_| true),
        };
        match result {
            Ok(installed) => {
                let name = default.name.to_owned();
                if !known {
                    received.names.push(name.clone());
                }
                let revision = if installed {
                    default.version
                } else {
                    review.push(name.clone());
                    UNVERIFIED
                };
                received.versions.insert(name, revision);
            }
            Err(err) => {
                failure.get_or_insert(err);
            }
        }
    }
    if received != before {
        write_received(dir, &received)?;
    }
    failure.map_or(Ok(review), Err)
}

#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    local: store::LocalSkill,
    default_update: bool,
}

pub fn list(dir: &Path, now: i64) -> Result<Vec<Listed>, SkillError> {
    let review = seed_with(dir, DEFAULTS, now).unwrap_or_else(|err| {
        eprintln!("helmcode-desktop: default skills not imported ({err:?})");
        Vec::new()
    });
    Ok(store::list_local(dir)?
        .into_iter()
        .map(|local| Listed {
            default_update: review.contains(&local.skill.name),
            local,
        })
        .collect())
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
        for path in ["references/evaluation.md", "assets/eval_review.html"] {
            assert!(skill_md.contains(path), "SKILL.md names {path}");
            assert!(SKILL_CREATOR.files.iter().any(|(file, _)| *file == path));
        }
        let exercise = bundled("skill-creator").map_err(|e| format!("{e:?}"));
        assert!(exercise.is_ok());
        assert!(bundled("../skill-creator").is_err());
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

    #[test]
    fn a_new_skills_folder_receives_skill_creator_connected_with_every_file() {
        let (_tmp, dir) = skills_dir();
        seed_with(&dir, DEFAULTS, 5).unwrap();
        let skills = store::list_local(&dir).unwrap();
        assert_eq!(skills.len(), 1);
        let creator = &skills[0];
        assert_eq!(creator.skill.name, "skill-creator");
        assert!(creator.connected);
        assert!(creator.skill.description.contains("evaluate"));
        for (path, bytes) in SKILL_CREATOR.files {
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
            version: 1,
            previous: &[],
            files: &[("SKILL.md", b"no front matter")],
        };
        const TINY: DefaultSkill = DefaultSkill {
            name: "tiny",
            version: 1,
            previous: &[],
            files: &[(
                "SKILL.md",
                b"---\nname: tiny\ndescription: Tiny. Use when: tiny.\n---\n\nTiny.\n",
            )],
        };
        let (_tmp, dir) = skills_dir();
        assert!(seed_with(&dir, &[BROKEN, TINY], 5).is_err());
        assert_eq!(names(&dir), vec!["tiny"]);
        assert_eq!(
            read_received(&dir)
                .ok()
                .map(|r| r.names)
                .unwrap_or_default(),
            vec!["tiny"]
        );
        assert!(seed_with(&dir, &[BROKEN, TINY], 6).is_err());
        assert_eq!(names(&dir), vec!["tiny"]);
    }

    const OLD: DefaultSkill = DefaultSkill {
        name: "skill-creator",
        version: 1,
        previous: &[],
        files: &[
            (
                "SKILL.md",
                b"---\nname: skill-creator\ndescription: Old.\n---\n\nOld.\n",
            ),
            ("references/old.md", b"old reference"),
        ],
    };

    fn replacement() -> DefaultSkill {
        DefaultSkill {
            previous: &["efd84b8c4330b93eb37956af213d54945c91a3e8d766d55a87ff54521b9e13d2"],
            ..SKILL_CREATOR
        }
    }

    #[test]
    fn only_a_known_original_is_upgraded_and_keeps_identity_and_preferences()
    -> Result<(), SkillError> {
        let (_tmp, dir) = skills_dir();
        seed_with(&dir, &[OLD], 1)?;
        let original = store::list_local(&dir)?.remove(0);
        let id = &original.skill.id;
        store::set_connected(&dir, id, false)?;
        std::fs::write(received_path(&dir), br#"{"names":["skill-creator"]}"#)
            .map_err(store::io)?;
        assert!(seed_with(&dir, &[replacement()], 2)?.is_empty());
        let next = store::get_local(&dir, id)?;
        assert!(!next.connected);
        assert_eq!(next.skill.created_at, 1);
        assert!(!dir.join("skill-creator/references/old.md").exists());
        assert!(dir.join("skill-creator/assets/eval_review.html").exists());
        assert_eq!(read_received(&dir)?.versions["skill-creator"], 2);
        store::delete(&dir, id)?;
        seed_with(&dir, DEFAULTS, 3)?;
        assert!(names(&dir).is_empty());
        Ok(())
    }

    #[test]
    fn keep_modified_resources_unknown_files_and_unverified_origins_for_review()
    -> Result<(), SkillError> {
        for extra in [Some("references/old.md"), Some("notes.txt"), None] {
            let (_tmp, dir) = skills_dir();
            seed_with(&dir, &[OLD], 1)?;
            if let Some(extra) = extra {
                std::fs::write(dir.join("skill-creator").join(extra), "personal")
                    .map_err(store::io)?;
            } else {
                std::fs::remove_file(received_path(&dir)).map_err(store::io)?;
            }
            assert_eq!(seed_with(&dir, &[replacement()], 2)?, ["skill-creator"]);
            assert_eq!(seed_with(&dir, &[replacement()], 3)?, ["skill-creator"]);
            assert_eq!(store::list_local(&dir)?[0].skill.description, "Old.");
            if let Some(extra) = extra {
                assert_eq!(
                    std::fs::read_to_string(dir.join("skill-creator").join(extra))
                        .map_err(store::io)?,
                    "personal"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn upgrade_and_corrupt_receipts_never_reinstall_a_recorded_deletion() -> Result<(), SkillError>
    {
        let (_tmp, dir) = skills_dir();
        seed_with(&dir, &[OLD], 1)?;
        let id = store::list_local(&dir)?.remove(0).skill.id;
        store::delete(&dir, &id)?;
        seed_with(&dir, DEFAULTS, 2)?;
        assert!(names(&dir).is_empty());
        std::fs::write(received_path(&dir), b"bad").map_err(store::io)?;
        assert!(seed_with(&dir, DEFAULTS, 3).is_err());
        assert!(names(&dir).is_empty());
        Ok(())
    }
}
