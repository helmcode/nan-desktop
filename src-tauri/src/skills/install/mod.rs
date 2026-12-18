//! Install a validated draft in the account or an authorized project folder.
//! A confirmation identifies the reviewed destination and its exact bytes.

use super::{
    BundleFile, MAX_DESCRIPTION_CHARS, SKILL_MD, SkillError, SkillInput, import, is_valid_name,
    layout, parse_skill_md_strict, project, refuse_secret, skills_dir_in, store,
};
use crate::tools::grants;
use std::{fs, path::Path};

pub mod drafts;

#[cfg(test)]
mod tests;

pub fn from_input(input: &SkillInput) -> Result<Vec<BundleFile>, SkillError> {
    let files = store::form_files(input)?;
    layout::check_files(&files)?;
    Ok(files)
}

pub(super) fn check_replacement(
    current: Option<&str>,
    confirmed: Option<&str>,
) -> Result<(), String> {
    if current == confirmed {
        return Ok(());
    }
    Err(current.map_or_else(|| "stale".into(), |id| format!("conflict:{id}")))
}

struct Manifest<'a> {
    text: &'a str,
    name: String,
    title: String,
    description: String,
    body: String,
    disabled: bool,
}

fn manifest(files: &[BundleFile]) -> Result<Manifest<'_>, SkillError> {
    layout::check_files(files)?;
    let md = files
        .iter()
        .find(|f| f.path == SKILL_MD)
        .ok_or(SkillError::NotFound)?;
    let text = std::str::from_utf8(&md.bytes).map_err(store::io)?;
    let (name, description, body) = parse_skill_md_strict(text)?;
    let extras = store::skill_md_extras(text);
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SkillError::DescriptionTooLong);
    }
    let title = extras.title.unwrap_or_else(|| name.clone());
    refuse_secret(&description, SKILL_MD)?;
    refuse_secret(&title, SKILL_MD)?;
    Ok(Manifest {
        text,
        name,
        title,
        description,
        body,
        disabled: extras.disable_model_invocation,
    })
}

/// Folder imports intentionally ignore OS metadata and caches. Reject
/// replacement if an existing entry would be silently removed that way.
fn check_entries(dir: &Path, prefix: &str, files: &[BundleFile]) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|_| "unmanaged")? {
        let entry = entry.map_err(|_| "unmanaged")?;
        let name = entry.file_name().into_string().map_err(|_| "unmanaged")?;
        let path = format!("{prefix}{name}");
        let ty = entry.file_type().map_err(|_| "unmanaged")?;
        if ty.is_file() && files.iter().any(|file| file.path == path) {
            continue;
        }
        let child = format!("{path}/");
        if !ty.is_dir() || !files.iter().any(|file| file.path.starts_with(&child)) {
            return Err("unmanaged".into());
        }
        check_entries(&entry.path(), &child, files)?;
    }
    Ok(())
}

pub(super) fn validated_name(files: &[BundleFile]) -> Result<String, SkillError> {
    manifest(files).map(|parsed| parsed.name)
}

pub(super) fn snapshot(dir: &Path, name: &str) -> Result<Vec<BundleFile>, String> {
    let mut files = import::read_folder(dir).map_err(|_| "unmanaged")?;
    if validated_name(&files).map_err(|_| "unmanaged")? != name {
        return Err("unmanaged".into());
    }
    check_entries(dir, "", &files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

pub fn install(
    dir: &Path,
    files: Vec<BundleFile>,
    destination: Option<(&str, &Path)>,
    connected: bool,
    replace_id: Option<&str>,
    rename: Option<&str>,
) -> Result<store::LocalSkill, String> {
    install_checked(
        dir,
        files,
        destination,
        connected,
        replace_id,
        rename,
        |_| Ok(()),
    )
}

fn install_checked(
    dir: &Path,
    mut files: Vec<BundleFile>,
    destination: Option<(&str, &Path)>,
    connected: bool,
    replace_id: Option<&str>,
    rename: Option<&str>,
    authorize: impl Fn(&rusqlite::Connection) -> Result<(), String>,
) -> Result<store::LocalSkill, String> {
    let Manifest {
        text,
        name: original,
        body,
        disabled,
        ..
    } = manifest(&files).map_err(|e| e.to_string())?;
    let name = rename.unwrap_or(&original);
    if !is_valid_name(name) || !layout::is_valid_segment(name) {
        return Err("invalid_name".into());
    }
    if name != original {
        let bytes = store::renamed_import(text, name, &body)
            .map_err(|e| e.to_string())?
            .into_bytes();
        files
            .iter_mut()
            .find(|f| f.path == SKILL_MD)
            .ok_or("missing_manifest")?
            .bytes = bytes;
        if manifest(&files).map_err(|e| e.to_string())?.name != name {
            return Err("invalid_name".into());
        }
    }
    let enabled = connected && !disabled;
    let Some((id, root)) = destination else {
        return store::install_global(&skills_dir_in(dir), name, &files, enabled, replace_id);
    };
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let _guard = store::lock();
    let mut conn = crate::chat_store::open_db(dir)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| "project_unavailable")?;
    authorize(&tx)?;
    let folder = project::skills_dir(root);
    let target = folder.join(name);
    grants::verify_stable(root, root).map_err(|_| "folder_unavailable")?;
    grants::reject_symlink_components(&target).map_err(|_| "folder_unavailable")?;
    let current = project::list(&tx, id, root)?
        .into_iter()
        .find(|row| row.local.skill.name == name && row.approved);
    let previous = if target.try_exists().map_err(|_| "folder_unavailable")? {
        let row = current.ok_or("unmanaged")?;
        let old = snapshot(&target, name)?;
        if project::identity(id, root, name, &old) != row.local.skill.id {
            return Err("stale".into());
        }
        check_replacement(Some(&row.local.skill.id), replace_id)?;
        Some(old)
    } else {
        check_replacement(None, replace_id)?;
        None
    };
    let expected = project::identity(id, root, name, &files);
    grants::verify_writable(root, &folder).map_err(|_| "folder_unavailable")?;
    fs::create_dir_all(&folder).map_err(|_| "folder_unavailable")?;
    grants::verify_stable(root, &folder).map_err(|_| "folder_unavailable")?;
    let tmp = folder.join(format!(".tmp-{}", uuid::Uuid::new_v4().simple()));
    let old = folder.join(format!(".old-{}", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        store::write_tree(&tmp, &files, store::Quarantine::All).map_err(|_| "write_failed")?;
        grants::verify_stable(root, &folder).map_err(|_| "folder_unavailable")?;
        authorize(&tx)?;
        if let Some(before) = &previous {
            fs::rename(&target, &old).map_err(|_| "write_failed")?;
            if !snapshot(&old, name).is_ok_and(|actual| actual == *before) {
                return Err("stale".into());
            }
        }
        if fs::symlink_metadata(&target).is_ok() {
            return Err("stale".into());
        }
        fs::rename(&tmp, &target).map_err(|_| "write_failed")?;
        let result = (|| {
            project::approve(&tx, id, root, &expected, enabled)?;
            let row = project::list(&tx, id, root)?
                .into_iter()
                .find(|row| row.local.skill.id == expected && row.approved)
                .ok_or("stale")?;
            authorize(&tx)?;
            tx.commit().map_err(|_| "write_failed")?;
            Ok(row.local)
        })();
        if result.is_err() && snapshot(&target, name).is_ok_and(|actual| actual == files) {
            let _ = fs::rename(&target, &tmp);
        }
        result
    })();
    if grants::verify_stable(root, &folder).is_ok() {
        if result.is_err() {
            if previous.is_some() && fs::symlink_metadata(&target).is_err() {
                let _ = fs::rename(&old, &target);
            }
            let _ = fs::remove_dir_all(&tmp);
        } else if let Some(before) = previous
            && snapshot(&old, name).is_ok_and(|actual| actual == before)
        {
            let _ = fs::remove_dir_all(&old);
        }
        store::sync_dir(&folder);
    }
    result
}
