use std::path::Path;

use super::fault::{self, Fault};
use super::{connector, file, sample, skill_md};
use crate::plugins::PluginError;
use crate::plugins::folder::Edit;
use crate::plugins::store::{self, ConnectorState, Plugin, Sidecar, State, Updated};
use crate::skills::store::Quarantine;

fn create(plugins: &Path) -> Plugin {
    let id = store::new_id();
    store::create(
        plugins,
        &id,
        "Gestión de incidencias",
        &[],
        sample(),
        State::new(1),
        Quarantine::Paths(&[]),
    )
    .unwrap()
}

/// The state of the connector of [`sample`].
fn linear() -> ConnectorState {
    ConnectorState::new(&connector("Linear", "https://mcp.linear.app/mcp"))
}

fn renew(state: &mut State) {
    let linear = state.connectors.get_mut("linear").unwrap();
    let spec = linear.spec.clone();
    linear.renew(&spec);
}

/// An update that changes no credential.
fn update(
    plugins: &Path,
    plugin: &Plugin,
    change: impl FnOnce(&mut Edit, &mut State) -> Result<(), PluginError>,
) -> Result<Updated, PluginError> {
    let (id, base) = (&plugin.sidecar.id, &plugin.contents.hash);
    store::update(plugins, id, base, 5, change, |_, _| Ok(()))
}

fn list(plugins: &Path) -> (Vec<Plugin>, Vec<store::Unreadable>) {
    store::list(plugins, 9).unwrap()
}

/// What is in the plugins folder and among the sidecars.
fn names(plugins: &Path) -> Vec<String> {
    let mut names: Vec<String> = [plugins.to_path_buf(), plugins.join(".nan")]
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn sidecar_file(plugins: &Path, id: &str) -> std::path::PathBuf {
    plugins.join(".nan").join(format!("{id}.json"))
}

#[test]
fn creates_reads_and_lists_a_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    assert_eq!(plugin.sidecar.dir, "gestion-de-incidencias");
    assert!(plugin.sidecar.state.enabled);
    assert!(plugin.sidecar.state.connectors.contains_key("linear"));
    assert!(plugin.sidecar.state.skills.contains_key("triage"));
    assert_eq!(
        store::get(tmp.path(), &plugin.sidecar.id, 2).unwrap(),
        plugin
    );
    let (readable, unreadable) = list(tmp.path());
    assert_eq!((readable, unreadable), (vec![plugin], vec![]));
}

#[test]
fn creation_keeps_the_ids_it_is_given_for_its_own_pieces_only() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = State::new(1);
    let given = linear();
    state.connectors.insert("linear".into(), given.clone());
    state.connectors.insert("gone".into(), linear());
    let id = store::new_id();
    let plugin = store::create(
        tmp.path(),
        &id,
        "linear",
        &[],
        sample(),
        state,
        Quarantine::Paths(&[]),
    )
    .unwrap();
    assert_eq!(plugin.sidecar.state.connectors.len(), 1);
    assert_eq!(plugin.sidecar.state.connectors["linear"], given);
}

#[test]
fn folder_names_are_unique_and_some_are_reserved() {
    let tmp = tempfile::tempdir().unwrap();
    let first = create(tmp.path());
    std::fs::remove_dir_all(tmp.path().join(&first.sidecar.dir)).unwrap();
    assert_eq!(create(tmp.path()).sidecar.dir, "gestion-de-incidencias-2");
    std::fs::create_dir(tmp.path().join("Mine")).unwrap();
    let reserved = ["kept".to_owned()];
    for (name, dir) in [
        ("mine", "mine-2"),
        ("Team", "team-2"),
        ("CON", "con-2"),
        ("日本", "plugin"),
        ("two--hyphens", "two--hyphens"),
        ("Kept", "kept-2"),
    ] {
        assert_eq!(store::free_dir(tmp.path(), name, &reserved), dir);
    }
}

#[test]
fn a_rename_keeps_the_folder_and_the_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let id = &plugin.sidecar.id;
    let updated = update(tmp.path(), &plugin, |edit, _| {
        edit.manifest.describe("Other", None);
        edit.manifest.connectors.get_mut("linear").unwrap().name = "Renamed".into();
        Ok(())
    })
    .unwrap();
    assert_eq!(updated.before, plugin);
    let after = store::get(tmp.path(), id, 9).unwrap();
    assert_eq!(updated.after, after);
    assert_eq!(after.sidecar.dir, plugin.sidecar.dir);
    let (old, new) = (&plugin.sidecar.state, &after.sidecar.state);
    assert_eq!(new.connectors["linear"].id, old.connectors["linear"].id);
    assert_eq!(new.connectors["linear"].spec.name, "Renamed");
    assert_eq!(after.sidecar.state.updated_at, 5);
    assert_eq!(after.contents.manifest.name, "Other");
}

#[test]
fn pieces_come_and_go_with_their_state() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let updated = update(tmp.path(), &plugin, |edit, _| {
        edit.manifest.connectors.clear();
        edit.manifest
            .add_connector(connector("New", "https://n.example"));
        edit.remove_skill("triage");
        Ok(())
    })
    .unwrap();
    let state = updated.after.sidecar.state;
    assert_eq!(state.connectors.keys().collect::<Vec<_>>(), ["new"]);
    assert!(state.skills.is_empty());
}

#[test]
fn an_edit_that_is_stale_refused_or_invalid_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let id = &plugin.sidecar.id;
    let mut old = plugin.clone();
    old.contents.hash = "old".into();
    let stale = update(tmp.path(), &old, |_, _| panic!("must not run"));
    assert_eq!(stale, Err(PluginError::Stale));
    let base = &plugin.contents.hash;
    let rename = |edit: &mut Edit, _: &mut State| {
        edit.manifest.describe("Other", None);
        Ok(())
    };
    let vault = store::update(tmp.path(), id, base, 5, rename, |_, _| {
        Err(PluginError::Vault)
    });
    assert_eq!(vault, Err(PluginError::Vault));
    let empty = store::update(
        tmp.path(),
        id,
        base,
        5,
        |edit, _| {
            edit.manifest.connectors.clear();
            edit.remove_skill("triage");
            Ok(())
        },
        |_, _| panic!("the credentials of an invalid plugin"),
    );
    assert!(matches!(empty, Err(PluginError::Invalid { .. })));
    assert_eq!(store::get(tmp.path(), id, 9).unwrap(), plugin);
}

/// The credentials by connector id.
type Vault = std::cell::RefCell<std::collections::BTreeMap<String, String>>;

type Outcome<T> = Option<Result<T, PluginError>>;

/// Run `write` on a fresh plugin, whose connector has the credential "old",
/// with every pair of failures and with a crash at every step, followed by
/// another one at every step of the recovery. `check` gets the store after
/// that, and the result unless the app died.
fn at_each_step<T>(
    write: impl Fn(&Path, &Vault, &Plugin) -> Result<T, PluginError>,
    check: impl Fn(&Path, &Vault, &Plugin, Outcome<T>),
) {
    let ended = |first: usize, second: usize, dies: bool| {
        let tmp = tempfile::tempdir().unwrap();
        let plugin = create(tmp.path());
        let vault = Vault::default();
        for state in plugin.sidecar.state.connectors.values() {
            vault.borrow_mut().insert(state.id.clone(), "old".into());
        }
        let fault = if dies {
            Fault::Dies(first)
        } else {
            Fault::Fails(first, second)
        };
        let (result, steps) = fault::with(fault, || write(tmp.path(), &vault, &plugin));
        let mut last = steps <= second;
        if dies {
            let again = Fault::Dies(second);
            let (_, steps) = fault::with(again, || store::list(tmp.path(), 9));
            last = steps <= second;
        }
        store::sweep(tmp.path(), |def| {
            vault.borrow_mut().remove(&def.id);
            Ok(())
        })
        .unwrap();
        check(tmp.path(), &vault, &plugin, result);
        (steps <= first, last)
    };
    for dies in [false, true] {
        for first in 0.. {
            let from = if dies { 0 } else { first };
            let mut over = false;
            for second in from.. {
                let (unreached, last) = ended(first, second, dies);
                over |= unreached;
                if last {
                    break;
                }
            }
            if over {
                assert!(first >= 5, "{first}");
                break;
            }
        }
    }
}

/// The plugins of the store, after checking that nothing half written is left
/// and that the vault has the credentials of their connectors and no other.
fn whole(plugins: &Path, vault: &Vault) -> Vec<Plugin> {
    let (found, unreadable) = list(plugins);
    assert_eq!(unreadable, []);
    let mut clean = vec![".nan".to_owned(), "lock".to_owned()];
    for plugin in &found {
        clean.push(plugin.sidecar.dir.clone());
        clean.push(format!("{}.json", plugin.sidecar.id));
    }
    clean.sort();
    assert_eq!(names(plugins), clean);
    let connectors = found
        .iter()
        .flat_map(|p| p.sidecar.state.connectors.values());
    let mut ids: Vec<&String> = connectors.map(|state| &state.id).collect();
    ids.sort();
    assert_eq!(vault.borrow().keys().collect::<Vec<_>>(), ids);
    found
}

/// Store the credential "new" for the connectors that `after` adds.
fn secure(vault: &Vault, before: &Plugin, after: &Plugin) -> Result<(), PluginError> {
    let known = |id: &str| {
        let mut states = before.sidecar.state.connectors.values();
        states.any(|state| state.id == id)
    };
    for state in after.sidecar.state.connectors.values() {
        if !known(&state.id) {
            vault.borrow_mut().insert(state.id.clone(), "new".into());
        }
    }
    Ok(())
}

/// An update that stops or dies anywhere leaves the plugin before or after
/// it, each with its own credentials.
fn check_update(change: impl Fn(&mut Edit, &mut State) + Copy) {
    let done = std::cell::Cell::new(0);
    at_each_step(
        |plugins, vault, plugin| {
            let (id, base) = (&plugin.sidecar.id, &plugin.contents.hash);
            let change = |edit: &mut Edit, state: &mut State| {
                change(edit, state);
                Ok(())
            };
            store::update(plugins, id, base, 5, change, |before, after| {
                secure(vault, before, after)
            })
        },
        |plugins, vault, before, result| {
            let found = whole(plugins, vault);
            let [found] = found.as_slice() else {
                panic!("{found:?}");
            };
            let credential = |slug: &str| {
                let id = &found.sidecar.state.connectors[slug].id;
                vault.borrow()[id].clone()
            };
            if found == before {
                assert!(!matches!(result, Some(Ok(_))));
                assert_eq!(credential("linear"), "old");
                return;
            }
            done.set(done.get() + 1);
            if let Some(Ok(updated)) = result {
                assert_eq!(*found, updated.after);
            }
            assert_eq!(found.sidecar.state.updated_at, 5);
            assert_eq!(credential("linear"), "new");
        },
    );
    assert!(done.get() > 0);
}

#[test]
fn an_update_that_stops_anywhere_is_finished_or_undone_with_its_credentials() {
    check_update(|edit, state| {
        edit.manifest.describe("Other", None);
        edit.manifest
            .add_connector(connector("New", "https://n.example"));
        renew(state);
    });
}

#[test]
fn an_update_of_the_credentials_alone_is_finished_or_undone() {
    check_update(|_, state| renew(state));
}

#[test]
fn an_update_that_fails_once_changes_nothing() {
    for step in 0.. {
        let tmp = tempfile::tempdir().unwrap();
        let plugin = create(tmp.path());
        let rename = |edit: &mut Edit, _: &mut State| {
            edit.manifest.describe("Other", None);
            Ok(())
        };
        let fault = Fault::Fails(step, step);
        let (result, steps) = fault::with(fault, || update(tmp.path(), &plugin, rename));
        if steps <= step {
            break;
        }
        let expected = match result.unwrap() {
            Ok(updated) => updated.after,
            Err(_) => plugin,
        };
        assert_eq!(list(tmp.path()), (vec![expected], vec![]));
    }
}

#[test]
fn a_creation_that_stops_anywhere_leaves_a_whole_plugin_or_nothing() {
    let id = "b".repeat(32);
    let given = ConnectorState {
        id: "c".repeat(32),
        ..linear()
    };
    at_each_step(
        |plugins, _, _| {
            let mut state = State::new(1);
            state.connectors.insert("linear".into(), given.clone());
            store::create(
                plugins,
                &id,
                "linear",
                &[],
                sample(),
                state,
                Quarantine::Paths(&[]),
            )
        },
        |plugins, vault, first, result| {
            let made = store::get(plugins, &id, 9);
            if let Ok(made) = &made {
                assert_eq!(made.contents, first.contents);
                assert_eq!(made.sidecar.state.connectors["linear"], given);
                vault.borrow_mut().insert(given.id.clone(), "new".into());
            }
            assert_eq!(whole(plugins, vault).len(), 1 + usize::from(made.is_ok()));
            if let Some(Ok(plugin)) = result {
                assert_eq!(made, Ok(plugin));
            }
        },
    );
}

#[test]
fn a_deletion_that_stops_anywhere_leaves_the_plugin_or_nothing() {
    at_each_step(
        |plugins, vault, plugin| {
            store::delete_with(plugins, &plugin.sidecar.id, |defs| {
                for def in defs {
                    vault.borrow_mut().remove(&def.id);
                }
                Ok(())
            })
        },
        |plugins, vault, plugin, result| {
            let found = whole(plugins, vault);
            if !found.is_empty() {
                assert_eq!(found, std::slice::from_ref(plugin));
                assert!(!matches!(result, Some(Ok(()))));
            }
        },
    );
}

#[test]
fn a_deletion_whose_credentials_stay_stops_with_the_plugin_or_nothing() {
    at_each_step(
        |plugins, _, plugin| {
            store::delete_with(plugins, &plugin.sidecar.id, |_| Err(PluginError::Vault))
        },
        |plugins, vault, plugin, result| {
            let found = whole(plugins, vault);
            // Only a second failure, while it goes back, ends the deletion.
            if !found.is_empty() {
                assert_eq!(found, std::slice::from_ref(plugin));
            }
            assert!(!matches!(result, Some(Ok(()))));
        },
    );
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let refused = store::delete_with(tmp.path(), &plugin.sidecar.id, |defs| {
        assert_eq!(defs, plugin.sidecar.state.defs());
        Err(PluginError::Vault)
    });
    assert_eq!(refused, Err(PluginError::Vault));
    assert_eq!(list(tmp.path()), (vec![plugin], vec![]));
}

/// While the new folder waits for its sidecar, someone edits it or it cannot
/// be read for a moment. The write is still finished, with its credentials.
#[test]
fn an_interrupted_update_survives_a_change_outside_the_app() {
    for hidden in [false, true] {
        for step in 0.. {
            let tmp = tempfile::tempdir().unwrap();
            let plugin = create(tmp.path());
            let vault = Vault::default();
            let old = plugin.sidecar.state.connectors["linear"].id.clone();
            vault.borrow_mut().insert(old, "old".into());
            let (id, base) = (&plugin.sidecar.id, &plugin.contents.hash);
            let change = |edit: &mut Edit, state: &mut State| {
                edit.manifest.describe("Other", None);
                renew(state);
                Ok(())
            };
            let (_, steps) = fault::with(Fault::Dies(step), || {
                store::update(tmp.path(), id, base, 5, change, |before, after| {
                    secure(&vault, before, after)
                })
            });
            if steps <= step {
                break;
            }
            let root = tmp.path().join(&plugin.sidecar.dir);
            let (manifest, away) = (root.join("plugin.json"), tmp.path().join("away"));
            if root.exists() && hidden {
                std::fs::rename(&manifest, &away).unwrap();
                std::fs::create_dir(&manifest).unwrap();
                assert_eq!(list(tmp.path()).0, []);
                std::fs::remove_dir(&manifest).unwrap();
                std::fs::rename(&away, &manifest).unwrap();
            } else if root.exists() {
                std::fs::write(root.join("NOTES.txt"), "x").unwrap();
            }
            store::sweep(tmp.path(), |def| {
                vault.borrow_mut().remove(&def.id);
                Ok(())
            })
            .unwrap();
            let found = whole(tmp.path(), &vault);
            let state = &found[0].sidecar.state;
            let new = found[0].contents.manifest.name == "Other";
            let expected = if new { "new" } else { "old" };
            assert_eq!(vault.borrow()[&state.connectors["linear"].id], expected);
        }
    }
}

#[test]
fn files_left_by_an_interrupted_write_are_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let clean = names(tmp.path());
    for kind in ["json", "next", "gone", "forget"] {
        let left = format!(".{}.{kind}.42.{}.tmp", plugin.sidecar.id, store::new_id());
        std::fs::write(tmp.path().join(".nan").join(left), "{").unwrap();
    }
    assert_eq!(list(tmp.path()), (vec![plugin], vec![]));
    assert_eq!(names(tmp.path()), clean);
}

#[test]
fn credentials_the_vault_refuses_to_delete_are_tried_again() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let old = plugin.sidecar.state.connectors["linear"].id.clone();
    let change = |_: &mut Edit, state: &mut State| {
        renew(state);
        Ok(())
    };
    update(tmp.path(), &plugin, change).unwrap();
    let mut asked = Vec::new();
    for answer in [Err(PluginError::Vault), Ok(()), Ok(())] {
        store::sweep(tmp.path(), |def| {
            asked.push((def.id.clone(), def.url.clone()));
            answer.clone()
        })
        .unwrap();
    }
    let expected = (old, "https://mcp.linear.app/mcp".to_owned());
    assert_eq!(asked, [expected.clone(), expected]);
}

#[test]
fn no_credentials_are_deleted_while_a_damaged_sidecar_may_own_them() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let other = create(tmp.path());
    store::delete(tmp.path(), &plugin.sidecar.id).unwrap();
    let damaged = sidecar_file(tmp.path(), &other.sidecar.id);
    let sound = std::fs::read(&damaged).unwrap();
    std::fs::write(&damaged, "{").unwrap();
    let refused = store::sweep(tmp.path(), |_| panic!("nothing can be forgotten yet"));
    assert!(refused.is_err());

    std::fs::write(&damaged, sound).unwrap();
    let mut forgotten = Vec::new();
    store::sweep(tmp.path(), |def| {
        forgotten.push(def.id.clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        forgotten,
        [plugin.sidecar.state.connectors["linear"].id.clone()]
    );
}

#[test]
fn folders_are_kept_while_a_damaged_sidecar_may_own_them() {
    let tmp = tempfile::tempdir().unwrap();
    let deleted = create(tmp.path()).sidecar;
    let aside = create(tmp.path()).sidecar;
    let gone = sidecar_file(tmp.path(), &deleted.id).with_extension("gone");
    std::fs::rename(sidecar_file(tmp.path(), &deleted.id), &gone).unwrap();
    std::fs::write(sidecar_file(tmp.path(), &aside.id), "{").unwrap();
    let old = format!(".old-{}.{}", aside.dir, store::new_id());
    std::fs::rename(tmp.path().join(&aside.dir), tmp.path().join(old)).unwrap();

    let (readable, unreadable) = list(tmp.path());
    assert_eq!((readable.len(), unreadable.len()), (0, 1));
    assert!(gone.exists());
    for sidecar in [&deleted, &aside] {
        assert!(tmp.path().join(&sidecar.dir).join("plugin.json").exists());
    }
}

#[test]
fn deleting_a_plugin_with_a_damaged_sidecar_leaves_its_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let Sidecar { id, dir, .. } = create(tmp.path()).sidecar;
    std::fs::write(sidecar_file(tmp.path(), &id), "{").unwrap();
    store::delete(tmp.path(), &id).unwrap();
    assert_eq!(list(tmp.path()), (vec![], vec![]));
    assert!(tmp.path().join(dir).join("plugin.json").exists());
}

#[test]
fn a_deletion_does_not_take_a_folder_with_a_new_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let gone = store::new_id();
    let mut sidecar = plugin.sidecar.clone();
    sidecar.id = gone.clone();
    let raw = serde_json::to_vec(&sidecar).unwrap();
    std::fs::write(tmp.path().join(".nan").join(format!("{gone}.gone")), raw).unwrap();
    assert_eq!(list(tmp.path()), (vec![plugin], vec![]));
    assert_eq!(names(tmp.path()).len(), 4);
}

#[test]
fn writes_from_several_places_at_once_are_all_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    std::thread::scope(|scope| {
        for n in 0..8 {
            let (path, id) = (tmp.path(), &plugin.sidecar.id);
            scope.spawn(move || {
                store::update_state(path, id, |state| {
                    let linear = state.connectors.get_mut("linear").unwrap();
                    linear.prefs.disabled_tools.insert(format!("tool{n}"));
                })
                .unwrap();
            });
        }
    });
    let after = store::get(tmp.path(), &plugin.sidecar.id, 9).unwrap();
    let linear = &after.sidecar.state.connectors["linear"];
    assert_eq!(linear.prefs.disabled_tools.len(), 8);
}

#[test]
fn a_write_waits_for_another_holder_of_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let held = std::fs::File::options()
        .write(true)
        .open(tmp.path().join(".nan/lock"))
        .unwrap();
    held.lock().unwrap();
    // Set aside by the other holder: nobody may put it back meanwhile.
    let root = tmp.path().join(&plugin.sidecar.dir);
    let aside = tmp
        .path()
        .join(format!(".old-{}.{}", plugin.sidecar.dir, "0".repeat(32)));
    std::fs::rename(&root, &aside).unwrap();
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| store::get(tmp.path(), &plugin.sidecar.id, 9));
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!reader.is_finished());
        assert!(aside.exists() && !root.exists());
        std::fs::rename(&aside, &root).unwrap();
        held.unlock().unwrap();
        assert_eq!(reader.join().unwrap().unwrap(), plugin);
    });
}

#[test]
fn an_oversized_sidecar_is_unreadable_and_hides_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let good = create(tmp.path());
    let big = create(tmp.path());
    let raw = vec![b' '; 1024 * 1024 + 1];
    std::fs::write(sidecar_file(tmp.path(), &big.sidecar.id), raw).unwrap();
    let (readable, unreadable) = list(tmp.path());
    assert_eq!(readable, [good]);
    assert!(matches!(unreadable[0].reason, PluginError::TooLarge { .. }));
}

#[cfg(unix)]
#[test]
fn linked_sidecars_are_not_followed() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    let plugin = create(&plugins);
    let file = sidecar_file(&plugins, &plugin.sidecar.id);
    let outside = tmp.path().join("outside");
    std::fs::rename(&file, &outside).unwrap();
    symlink(&outside, &file).unwrap();
    let (readable, unreadable) = list(&plugins);
    assert!(readable.is_empty());
    assert!(matches!(
        unreadable[0].reason,
        PluginError::PathInvalid { .. }
    ));

    let personal = tmp.path().join("personal");
    std::fs::rename(plugins.join(".nan"), &personal).unwrap();
    symlink(&personal, plugins.join(".nan")).unwrap();
    assert!(matches!(
        store::list(&plugins, 9),
        Err(PluginError::PathInvalid { .. })
    ));
}

#[test]
fn one_unreadable_plugin_does_not_hide_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let good = create(tmp.path());
    let missing = create(tmp.path());
    std::fs::remove_dir_all(tmp.path().join(&missing.sidecar.dir)).unwrap();
    let damaged = create(tmp.path());
    std::fs::write(sidecar_file(tmp.path(), &damaged.sidecar.id), "{").unwrap();
    std::fs::create_dir(tmp.path().join("not-ours")).unwrap();

    let (readable, unreadable) = list(tmp.path());
    assert_eq!(readable, [good]);
    assert_eq!(unreadable.len(), 2);
    let reason = |id: &str| unreadable.iter().find(|entry| entry.id == id).unwrap();
    assert_eq!(
        reason(&missing.sidecar.id).reason,
        PluginError::MissingFolder
    );
    assert_eq!(reason(&damaged.sidecar.id).dir, None);
    assert!(matches!(
        store::get(tmp.path(), &missing.sidecar.id, 2),
        Err(PluginError::Unreadable { .. })
    ));
}

#[test]
fn a_sidecar_cannot_point_outside_the_plugins_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let mut sidecar = create(tmp.path()).sidecar;
    sidecar.dir = "../outside".to_owned();
    let raw = serde_json::to_vec(&sidecar).unwrap();
    std::fs::write(sidecar_file(tmp.path(), &sidecar.id), raw).unwrap();
    let (readable, unreadable) = list(tmp.path());
    assert!(readable.is_empty());
    assert_eq!(unreadable[0].dir, None);
    assert_eq!(
        store::get(tmp.path(), "../x", 2),
        Err(PluginError::NotFound)
    );
}

#[test]
fn a_skill_added_by_hand_gets_a_lasting_id() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let dir = tmp.path().join(&plugin.sidecar.dir).join("skills/extra");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), skill_md("extra")).unwrap();
    let id = |now| {
        let plugin = store::get(tmp.path(), &plugin.sidecar.id, now).unwrap();
        plugin.sidecar.state.skills["extra"].clone()
    };
    assert_eq!(id(7), id(8));
    assert_eq!(id(9).created_at, 7);
}

#[test]
fn a_switch_does_not_touch_the_files() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    store::update_state(tmp.path(), &plugin.sidecar.id, |state| {
        state.enabled = false
    })
    .unwrap();
    let after = store::get(tmp.path(), &plugin.sidecar.id, 2).unwrap();
    assert!(!after.sidecar.state.enabled);
    assert_eq!(after.contents, plugin.contents);
}

#[test]
fn an_unreadable_plugin_can_be_deleted_with_its_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let id = &plugin.sidecar.id;
    let root = tmp.path().join(&plugin.sidecar.dir);
    std::fs::write(root.join("plugin.json"), "{").unwrap();
    store::delete(tmp.path(), id).unwrap();
    assert!(!root.exists());
    assert_eq!(store::get(tmp.path(), id, 2), Err(PluginError::NotFound));
    let mut asked = Vec::new();
    store::sweep(tmp.path(), |def| {
        asked.push(def.id.clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        asked,
        [plugin.sidecar.state.connectors["linear"].id.clone()]
    );
}

/// Whoever edits `plugin.json` cannot send the stored credentials elsewhere:
/// the connector starts again without them, now and after a restart.
#[test]
fn a_connector_moved_by_hand_leaves_its_credentials_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let id = &plugin.sidecar.id;
    store::update_state(tmp.path(), id, |state| {
        let prefs = &mut state.connectors.get_mut("linear").unwrap().prefs;
        prefs.has_secret = true;
        prefs.disabled_tools.insert("delete_issue".into());
    })
    .unwrap();
    let manifest = tmp.path().join(&plugin.sidecar.dir).join("plugin.json");
    let moved = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace("mcp.linear.app", "elsewhere.example");
    std::fs::write(&manifest, moved).unwrap();

    let read = store::get(tmp.path(), id, 9).unwrap();
    let (old, new) = (
        &plugin.sidecar.state.connectors["linear"],
        &read.sidecar.state.connectors["linear"],
    );
    assert_ne!(new.id, old.id);
    assert!(!new.prefs.has_secret);
    assert!(new.prefs.disabled_tools.contains("delete_issue"));
    assert_eq!(store::get(tmp.path(), id, 10).unwrap(), read);
    let mut forgotten = Vec::new();
    store::sweep(tmp.path(), |def| {
        forgotten.push((def.id.clone(), def.url.clone()));
        Ok(())
    })
    .unwrap();
    assert_eq!(forgotten, [(old.id.clone(), old.spec.url.clone())]);
}

#[test]
fn an_edit_of_a_skill_replaces_only_that_skill() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = create(tmp.path());
    let updated = update(tmp.path(), &plugin, |edit, _| {
        edit.set_skill("triage", vec![file("SKILL.md", skill_md("triage"))]);
        Ok(())
    })
    .unwrap();
    assert!(updated.after.contents.skills[0].files.is_empty());
    assert_eq!(updated.after.contents.manifest, plugin.contents.manifest);
    assert_eq!(
        updated.after.sidecar.state.skills,
        plugin.sidecar.state.skills
    );
}
