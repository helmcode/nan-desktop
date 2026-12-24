//! The files of a skill as an editor or an import leaves them. Nothing here
//! reads or writes a folder: the callers do.

use super::layout;
use super::store::{
    KeptFrontMatter, kept_front_matter, renamed_import, safe_segment, skill_files, skill_md_extras,
    stored_front_matter,
};
use super::{
    BODY_ORDER_HEADING, BundleFile, MAX_DESCRIPTION_CHARS, MAX_SKILL_MD_BYTES, MAX_TITLE_CHARS,
    SKILL_MD, Skill, SkillError, SkillInput, build_with_name, front_scalars, is_valid_name,
    name_kept, one_line, ordered_body, parse_skill_md_strict, refuse_secret, slug_or, slugify,
    split_skill_md, to_nfc, unique_name,
};

/// A skill ready to be stored in a folder called `name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    pub name: String,
    pub files: Vec<BundleFile>,
}

fn skill_md_of(files: &[BundleFile]) -> Result<&str, SkillError> {
    let file = files
        .iter()
        .find(|file| file.path == SKILL_MD)
        .ok_or_else(|| SkillError::PathInvalid {
            path: SKILL_MD.to_owned(),
        })?;
    std::str::from_utf8(&file.bytes).map_err(|_| SkillError::NotUtf8 {
        path: SKILL_MD.to_owned(),
    })
}

/// The skill that the form `input` describes. `current` is the one being
/// edited, with its folder name and all its files: the front matter that the
/// form does not show and the other files stay as they are, and so does its
/// name while the title still gives it. `taken` are the other skills' names.
pub fn from_form(
    input: &SkillInput,
    current: Option<(&str, Vec<BundleFile>)>,
    taken: &[String],
) -> Result<Edited, SkillError> {
    let own = current.as_ref().map(|(name, _)| *name);
    let keep = own.and_then(|own| name_kept(own, &slugify(&input.title)));
    let skill = build_with_name(input, "", taken, 0, 0, keep.as_deref())?;
    let (kept, ordered, others) = match current {
        None => (KeptFrontMatter::default(), true, Vec::new()),
        Some((_, mut files)) => {
            let text = skill_md_of(&files)?;
            let (_, _, body) = parse_skill_md_strict(text)?;
            let ordered = body.trim().starts_with(BODY_ORDER_HEADING);
            let kept = kept_front_matter(text);
            files.retain(|file| file.path != SKILL_MD);
            (kept, ordered, files)
        }
    };
    let body = match ordered {
        true => ordered_body(&skill.instructions),
        false => skill.instructions.clone(),
    };
    Ok(Edited {
        files: skill_files(&skill, &kept, &body, others)?,
        name: skill.name,
    })
}

/// The picked files of a form, as they are stored.
pub struct Placed {
    pub files: Vec<BundleFile>,
    /// `(picked name, stored name)` of those stored under another name.
    renames: Vec<(String, String)>,
}

impl Placed {
    /// `text` naming the files as they are stored.
    pub fn named_in(&self, text: &str) -> String {
        renamed_in(text, &self.renames)
    }
}

/// Where `picked` (`(file name, bytes)`) goes next to the files in `current`:
/// each to the root folder that `folder_of` gives for its name, under one the
/// layout accepts.
pub fn place_files(
    current: &[BundleFile],
    picked: Vec<(String, Vec<u8>)>,
    folder_of: impl Fn(&str) -> Option<&'static str>,
) -> Result<Placed, SkillError> {
    let mut files: Vec<BundleFile> = Vec::new();
    let mut renames = Vec::new();
    for (file_name, bytes) in picked {
        let folder = folder_of(&file_name).ok_or_else(|| SkillError::ExtensionNotAllowed {
            path: file_name.clone(),
        })?;
        let mut taken: Vec<String> = current
            .iter()
            .chain(&files)
            .filter_map(|file| file.path.strip_prefix(&format!("{folder}/")))
            .map(str::to_string)
            .collect();
        // The text may already name the file that has this name.
        let in_use = taken.contains(&file_name);
        let segment = safe_segment(&to_nfc(&file_name), &mut taken);
        files.push(BundleFile {
            path: format!("{folder}/{segment}"),
            bytes,
        });
        if !in_use && segment != file_name {
            renames.push((file_name, segment));
        }
    }
    Ok(Placed { files, renames })
}

/// `text` with every exact occurrence of an old name replaced by its new
/// name, in a single left-to-right pass (the longest old name wins).
fn renamed_in(text: &str, renames: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let hit = renames
            .iter()
            .filter(|(old, _)| !old.is_empty() && rest.starts_with(old.as_str()))
            .max_by_key(|(old, _)| old.len());
        match hit {
            Some((old, new)) => {
                out.push_str(new);
                rest = rest.get(old.len()..).unwrap_or_default();
            }
            None => {
                let mut chars = rest.chars();
                if let Some(c) = chars.next() {
                    out.push(c);
                }
                rest = chars.as_str();
            }
        }
    }
    out
}

/// A SKILL.md written for another tool, as this app takes it.
pub(crate) struct Adapted {
    pub text: String,
    /// Whether it says when to use the skill. If not, `text` has a stand-in.
    pub described: bool,
}

/// `text` with a valid name, from its own or from `folder`, and with
/// `description`, or else its own and what it says of when to use it.
pub(crate) fn adapt(
    text: &str,
    folder: &str,
    description: Option<&str>,
) -> Result<Adapted, SkillError> {
    let plain = text.trim_start_matches('\u{feff}');
    let (front, body) = match split_skill_md(text) {
        Err(_) if !plain.starts_with("---") => (String::new(), plain.to_owned()),
        split => split?,
    };
    let [name, own, when] = front_scalars(&front, ["name", "description", "when_to_use"])?;
    let called = [name.as_str(), folder]
        .into_iter()
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    let (own, when) = (one_line(&own), one_line(&when));
    let description = match description {
        Some(description) => one_line(description),
        None if own.contains(&when) => own,
        None => one_line(&format!("{own} {when}")),
    };
    let described = !description.is_empty();
    let title = skill_md_extras(text).title;
    let skill = Skill {
        id: String::new(),
        name: match is_valid_name(called) {
            true => called.to_owned(),
            false => slug_or(called, "skill"),
        },
        title: title.unwrap_or_else(|| one_line(called)),
        description: if described { description } else { "-".into() },
        instructions: String::new(),
        references: Vec::new(),
        created_at: 0,
        updated_at: 0,
    };
    let front = stored_front_matter(&skill, &kept_front_matter(text))?;
    let text = format!("{front}{body}");
    Ok(Adapted { text, described })
}

/// The skill in the `files` of a picked folder or zip. SKILL.md keeps its
/// body and every front-matter key as written; only `name` (made free among
/// `taken`), `description` and `metadata.title` are written by the app.
pub fn from_import(mut files: Vec<BundleFile>, taken: &[String]) -> Result<Edited, SkillError> {
    layout::check_files(&files)?;
    let text = skill_md_of(&files)?;
    let (original_name, description, body) = parse_skill_md_strict(text)?;
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SkillError::DescriptionTooLong);
    }
    let extras = skill_md_extras(text);
    let name = unique_name(&original_name, taken);
    let original_title = extras.title.as_deref().unwrap_or(&name);
    // Escaped scalars can hide credentials from the source text check.
    refuse_secret(&description, SKILL_MD)?;
    refuse_secret(original_title, SKILL_MD)?;
    let title = to_nfc(original_title)
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect::<String>()
        .trim()
        .to_string();
    let skill = Skill {
        id: String::new(),
        name: name.clone(),
        title,
        description: to_nfc(&description),
        instructions: String::new(),
        references: Vec::new(),
        created_at: 0,
        updated_at: 0,
    };
    let front = stored_front_matter(&skill, &kept_front_matter(text))?;
    let compact_len = front.len() + body.len();
    // Omit optional newlines before falling back to the source spelling.
    // Required field changes still have to pass the size check of the store.
    let written = if compact_len + 2 <= MAX_SKILL_MD_BYTES {
        Some(format!("{front}\n{body}\n"))
    } else if compact_len <= MAX_SKILL_MD_BYTES
        || skill.title != original_title
        || skill.description != description
    {
        Some(format!("{front}{body}"))
    } else if name != original_name {
        Some(renamed_import(text, &name, &body)?)
    } else {
        None
    };
    if let (Some(written), Some(file)) =
        (written, files.iter_mut().find(|file| file.path == SKILL_MD))
    {
        file.bytes = written.into_bytes();
    }
    layout::check_files(&files)?;
    Ok(Edited { name, files })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(title: &str) -> SkillInput {
        SkillInput {
            title: title.into(),
            description: "When a release goes out".into(),
            instructions: "Write the notes.".into(),
            references: Vec::new(),
        }
    }

    fn file(path: &str, text: &str) -> BundleFile {
        BundleFile {
            path: path.into(),
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn text(edited: &Edited) -> &str {
        skill_md_of(&edited.files).unwrap()
    }

    #[test]
    fn a_new_skill_gets_a_free_name_and_the_working_order() {
        let taken = ["release-notes".to_owned()];
        let made = from_form(&input("Release notes"), None, &taken).unwrap();
        assert_eq!(made.name, "release-notes-2");
        assert_eq!(made.files.len(), 1);
        assert!(text(&made).contains("name: release-notes-2"));
        assert!(text(&made).contains(BODY_ORDER_HEADING));
    }

    #[test]
    fn an_edit_keeps_what_the_form_does_not_show() {
        let skill_md = "---\nname: release-notes-2\ndescription: Old\nlicense: MIT\n\
                        disable-model-invocation: true\n---\nPlain body\n";
        let files = vec![
            file(SKILL_MD, skill_md),
            file("scripts/a.py", "1"),
            file("LICENSE", "MIT"),
        ];
        let current = Some(("release-notes-2", files));
        let made = from_form(&input("Release notes"), current, &[]).unwrap();
        assert_eq!(made.name, "release-notes-2");
        let text = text(&made);
        assert!(text.contains("license: MIT") && text.contains("disable-model-invocation: true"));
        assert!(text.contains("When a release goes out") && !text.contains("Old"));
        assert!(text.contains("Write the notes.") && !text.contains(BODY_ORDER_HEADING));
        let others = made.files.iter().filter(|file| file.path != SKILL_MD);
        let others: Vec<_> = others.map(|file| file.path.as_str()).collect();
        assert_eq!(others, ["scripts/a.py", "LICENSE"]);
    }

    #[test]
    fn an_edit_needs_the_skill_md() {
        let current = Some(("notes", vec![file("scripts/a.py", "1")]));
        assert!(matches!(
            from_form(&input("Notes"), current, &[]),
            Err(SkillError::PathInvalid { .. })
        ));
    }

    #[test]
    fn an_import_at_the_byte_limit_keeps_its_text() {
        let taken = ["notes".to_owned()];
        for (prefix, description, taken, name, expected) in [
            ("", "Write notes.", &[][..], "notes", "Write notes."),
            (
                "",
                "\"Write notes.\"",
                &taken[..],
                "notes-2",
                "Write notes.",
            ),
            (
                " #\n",
                "Write notes.",
                &taken[..],
                "notes-2",
                "Write notes.",
            ),
            ("", "Cafe\u{301}", &[][..], "notes", "Café"),
            ("", "\"Cafe\u{301}\"", &taken[..], "notes-2", "Café"),
            ("", r"Read a\b.", &[][..], "notes", r"Read a\b."),
            ("", r"Read a\b.", &taken[..], "notes-2", r"Read a\b."),
        ] {
            let front = format!(
                "---\n{prefix}name: notes\ndescription: {description}\nmetadata:\n  title: \"Notes\"\n---\n\n"
            );
            let body = "x".repeat(MAX_SKILL_MD_BYTES - front.len() - 1);
            let source = format!("{front}{body}\n");
            let made = from_import(vec![file(SKILL_MD, &source)], taken).unwrap();
            assert_eq!(made.name, name);
            assert!(text(&made).len() <= MAX_SKILL_MD_BYTES);
            assert_eq!(
                parse_skill_md_strict(text(&made)).unwrap(),
                (name.into(), expected.into(), body)
            );
            assert_eq!(skill_md_extras(text(&made)).title.as_deref(), Some("Notes"));
            assert!(matches!(
                from_import(vec![file(SKILL_MD, &format!("{source}x"))], taken),
                Err(SkillError::FileTooLarge { .. })
            ));
        }
    }

    #[test]
    fn an_escaped_secret_in_an_import_at_the_byte_limit_is_refused() {
        let escaped = format!(r#""\u0073k-{}""#, "x".repeat(12));
        // Quoting the other field makes the file longer even without the
        // optional newlines.
        let path = r"one\two\three\four\five\six\seven\eight";
        for (description, title) in [(escaped.as_str(), path), (path, escaped.as_str())] {
            let front = format!(
                "---\nname: notes\ndescription: {description}\nmetadata:\n  title: {title}\n---\n\n"
            );
            let body = "x".repeat(MAX_SKILL_MD_BYTES - front.len() - 1);
            let files = vec![file(SKILL_MD, &format!("{front}{body}\n"))];
            layout::check_files(&files).unwrap();
            assert!(matches!(
                from_import(files, &[]),
                Err(SkillError::SecretDetected { path }) if path == SKILL_MD
            ));
        }
    }

    #[test]
    fn a_file_with_a_name_in_use_gets_another() {
        let current = [file("references/a.md", "1")];
        let picked = vec![("a.md".to_owned(), b"2".to_vec())];
        let placed = place_files(&current, picked, layout::folder_for).unwrap();
        assert_eq!(placed.files.len(), 1);
        assert_ne!(placed.files[0].path, current[0].path);
        // The text goes on naming the file that was there.
        assert_eq!(placed.named_in("Read a.md."), "Read a.md.");
        let picked = vec![("run.exe".to_owned(), Vec::new())];
        assert!(matches!(
            place_files(&current, picked, layout::folder_for),
            Err(SkillError::ExtensionNotAllowed { .. })
        ));
    }

    #[test]
    fn the_text_names_the_files_as_they_are_stored() {
        let picked = ["my notes.md", "guía.md"].map(|name| (name.to_owned(), b"x".to_vec()));
        let placed = place_files(&[], picked.into(), layout::folder_for).unwrap();
        assert_eq!(placed.files[0].path, "references/my-notes.md");
        assert_eq!(
            placed.named_in("Read references/my notes.md, then guía.md."),
            "Read references/my-notes.md, then guia.md."
        );
    }
}
