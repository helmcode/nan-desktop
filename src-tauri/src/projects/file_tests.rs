use super::files::*;
use std::error::Error;
use std::fs;

#[test]
fn copies_from_native_selection_without_overwriting_or_moving_sources() -> Result<(), Box<dyn Error>>
{
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let work = root.join("work");
    fs::create_dir(&work)?;
    let source = root.join("one.txt");
    let other = root.join("two.txt");
    fs::write(&source, "first")?;
    fs::write(&other, "second")?;
    let target = work.join("two.txt");
    fs::write(&target, "keep")?;
    let realm = root.join("realm");
    let selected = stage(&realm, vec![source.clone(), other])?;
    assert!(copy_batch(&realm, &work, &selected).is_err());
    assert_eq!(fs::read_to_string(&target)?, "keep");
    assert!(!work.join("one.txt").exists());
    copy_batch(&realm, &work, &selected[..1])?;
    assert_eq!(fs::read_to_string(&source)?, "first");
    assert_eq!(fs::read_to_string(work.join("one.txt"))?, "first");
    copy_batch(&realm, &work, &stage(&realm, vec![target])?)?;
    assert!(copy_batch(&root.join("other-realm"), &work, &selected).is_err());
    assert!(stage(&realm, vec![work]).is_err());
    Ok(())
}
