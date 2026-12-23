//! Connectors supplied in sets: which sessions start, stay and stop.

use super::*;

fn project(name: &str) -> Scope {
    Scope::Project(name.into())
}

/// A definition with the id `id`.
fn def(id: &str, server: &MockServer) -> ConnectorDef {
    validate::to_def(&draft(id, &server.sse_url()), id.into(), None)
}

/// The given connectors, all on.
fn set(defs: &[ConnectorDef]) -> ConnectorsFile {
    let mut file = ConnectorsFile {
        connectors: defs.to_vec(),
        ..ConnectorsFile::default()
    };
    for def in defs {
        let prefs = file.prefs.entry(def.id.clone()).or_default();
        prefs.enabled = true;
    }
    file
}

/// Over the older transport, whose streams tell when a session ends.
fn server() -> MockServer {
    MockServer::start(MockConfig::new(MockMode::LegacySse).tools(&["search"]))
}

/// The sessions started with `server`. Each one asks twice: with the current
/// transport, which this server refuses, and then with the older one.
fn started(server: &MockServer) -> usize {
    server.received("initialize") / 2
}

impl Harness {
    async fn supply(&self, scope: Scope, connectors: ConnectorsFile) {
        let realm = self.active.lock().unwrap().clone().unwrap();
        self.manager.supply(&realm, scope, connectors).await;
    }

    async fn connected(&self, ids: &[&str]) {
        self.wait_for(|snapshot| {
            snapshot.connectors.len() == ids.len()
                && ids.iter().all(|id| {
                    snapshot
                        .connectors
                        .iter()
                        .any(|c| c.id == *id && c.status == Status::Connected)
                })
        })
        .await;
    }
}

#[test]
fn a_connector_in_two_sets_runs_once_until_the_last_one_leaves_it() {
    let (shared, other) = (server(), server());
    let h = Harness::new();
    run(async {
        let (a, b) = (def("a", &shared), def("b", &other));
        h.supply(Scope::App, set(std::slice::from_ref(&a))).await;
        h.connected(&["a"]).await;
        h.supply(project("p"), set(&[a, b.clone()])).await;
        h.connected(&["a", "b"]).await;
        assert_eq!(started(&shared), 1);

        h.supply(Scope::App, set(&[])).await;
        h.connected(&["a", "b"]).await;
        assert_eq!(shared.streams_closed(), 0);

        h.supply(project("p"), set(&[b])).await;
        h.connected(&["b"]).await;
        eventually(|| shared.streams_closed() == 1).await;
        assert_eq!(started(&shared), 1);
        assert_eq!(started(&other), 1);
    });
}

#[test]
fn supplying_a_set_again_restarts_only_what_changed() {
    let (kept, renamed) = (server(), server());
    let h = Harness::new();
    run(async {
        let (a, mut b) = (def("a", &kept), def("b", &renamed));
        h.supply(project("p"), set(&[a.clone(), b.clone()])).await;
        h.connected(&["a", "b"]).await;
        b.name = "Renamed".into();
        h.supply(project("p"), set(&[a, b])).await;
        eventually(|| renamed.streams_closed() == 1).await;
        h.connected(&["a", "b"]).await;
        assert_eq!(started(&kept), 1);
        assert_eq!(started(&renamed), 2);
    });
}

#[test]
fn a_known_id_never_takes_its_credentials_to_another_server() {
    let (own, other) = (server(), server());
    let h = Harness::new();
    run(async {
        let a = validate::to_def(&bearer("a", &own.sse_url(), "tok"), "a".into(), None);
        h.vault.set("connector:realmA:a:bearer", "tok").unwrap();
        h.supply(project("p"), set(std::slice::from_ref(&a))).await;
        h.connected(&["a"]).await;
        let mut moved = a.clone();
        moved.url = other.sse_url();
        for _ in 0..2 {
            h.supply(project("p"), set(&[moved.clone()])).await;
            h.supply(Scope::App, set(&[moved.clone()])).await;
        }
        h.change(Change::Reconnect { id: "a".into() }).await;
        h.connected(&["a"]).await;
        assert_eq!(started(&own), 2);
        assert_eq!(other.received("initialize"), 0);
    });
}

#[test]
fn a_connector_added_in_the_dialog_is_in_no_plugin_and_a_deleted_one_leaves_every_set() {
    let (added, shared) = (server(), server());
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Added", &added.sse_url()), false).await);
        h.connected(&[&id]).await;
        h.supply(Scope::Own, set(&[])).await;
        h.connected(&[]).await;
        assert_eq!(h.written.lock().unwrap().last(), Some(&id));

        let b = def("b", &shared);
        h.supply(Scope::Own, set(std::slice::from_ref(&b))).await;
        h.supply(project("p"), set(&[b])).await;
        h.connected(&["b"]).await;
        let snapshot = h.change(Change::Delete { id: "b".into() }).await;
        assert!(snapshot.connectors.is_empty());
        assert_eq!(h.written.lock().unwrap().last().unwrap(), "b");
        let state = h.manager.inner.state.lock().await;
        assert!(state.sets.values().all(|set| set.is_empty()));
    });
}

#[test]
fn a_connector_that_is_off_stops_and_starts_again() {
    let server = server();
    let h = Harness::new();
    run(async {
        let on = set(&[def("a", &server)]);
        let mut off = on.clone();
        off.prefs.get_mut("a").unwrap().enabled = false;
        h.supply(project("p"), on.clone()).await;
        h.connected(&["a"]).await;
        h.supply(project("p"), off).await;
        eventually(|| server.streams_closed() == 1).await;
        let snapshot = h.all().await;
        assert!(!snapshot.connectors[0].enabled);
        h.supply(project("p"), on).await;
        h.connected(&["a"]).await;
        assert_eq!(started(&server), 2);
    });
}

#[test]
fn a_set_for_another_account_is_ignored_and_none_survives_a_switch() {
    let server = server();
    let h = Harness::new();
    run(async {
        let old = h.active.lock().unwrap().clone().unwrap();
        h.supply(project("p"), set(&[def("a", &server)])).await;
        h.connected(&["a"]).await;
        h.use_realm_b();
        let late = set(&[def("a", &server)]);
        h.manager.supply(&old, project("p"), late).await;
        assert!(h.all().await.connectors.is_empty());
        eventually(|| server.streams_closed() == 1).await;
        assert_eq!(started(&server), 1);
    });
}

#[test]
fn an_account_left_while_its_connectors_start_connects_nothing() {
    for loaded in [false, true] {
        let (left, current) = (server(), server());
        let h = Harness::new();
        run(async {
            let old = h.active.lock().unwrap().clone().unwrap();
            let new = h.realm_b();
            store::save(&new.dir, &set(&[def("b", &current)])).unwrap();
            if loaded {
                h.manager.sync().await;
            }
            let active = Arc::clone(&h.active);
            *h.after_realm.lock().unwrap() = Some(Box::new(move || {
                *active.lock().unwrap() = Some(new);
            }));
            let supplied = set(&[def("a", &left)]);
            h.manager.supply(&old, project("p"), supplied).await;
            if loaded {
                h.wait_for(|snapshot| {
                    let status = snapshot.connectors.first().map(|c| &c.status);
                    matches!(status, Some(Status::Error { .. }))
                })
                .await;
            }
            h.manager.sync().await;
            h.connected(&["b"]).await;
            assert_eq!(left.received("initialize"), 0);
        });
    }
}

#[test]
fn a_reply_gets_the_tools_of_its_connectors_only() {
    let (mine, other, own, drafted) = (server(), server(), server(), server());
    let down = MockServer::start(MockConfig::new(MockMode::Streamable).require("x-key", "k"));
    let h = Harness::new();
    let locked = Draft {
        auth: AuthKind::Automatic,
        ..draft("p2", &down.url)
    };
    let locked = validate::to_def(&locked, "p2".into(), None);
    run(async {
        h.supply(Scope::App, set(&[def("app", &mine)])).await;
        h.supply(project("p"), set(&[def("p1", &other), locked]))
            .await;
        h.supply(Scope::Draft("d".into()), set(&[def("d1", &drafted)]))
            .await;
        h.supply(Scope::Own, set(&[def("own", &own)])).await;
        h.wait_for(|s| s.enabled_tools == 4 && status_of(s, 2) == Some(Status::NeedsAuthorization))
            .await;
        let offer = async |only: Option<&[&str]>| {
            let ids = only.map(|ids| ids.iter().map(|id| id.to_string()).collect());
            let offer = h.manager.reply_tools(ids.as_ref()).await;
            let from: Vec<String> = offer.tools.into_iter().map(|t| t.connector_id).collect();
            (from, offer.unavailable)
        };
        let of = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(offer(None).await, (of(&["own"]), of(&[])));
        let shown = h.manager.snapshot().await;
        assert_eq!(shown.connectors.len(), 1);
        assert_eq!((&*shown.connectors[0].id, shown.enabled_tools), ("own", 1));
        assert_eq!(offer(Some(&["app"])).await, (of(&["app"]), of(&[])));
        assert_eq!(offer(Some(&["p1", "p2"])).await, (of(&["p1"]), of(&["p2"])));
        assert_eq!(offer(Some(&[])).await, (of(&[]), of(&[])));
    });
}

#[test]
fn a_project_plugin_opens_no_connection_until_its_files_are_approved() {
    use crate::plugins::folder::{Audience, Edit};
    use crate::plugins::manifest::{ConnectorSpec, Manifest};
    use crate::plugins::project::{Place, approve, approved, inspect};
    use crate::plugins::runtime::Installed;

    let (first, moved) = (server(), server());
    let h = Harness::new();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let place = Place {
        project: "p".into(),
        root: base.join("web"),
        legacy: Default::default(),
    };
    let write = |server: &MockServer| {
        let mut manifest = Manifest::new("Notes", None);
        manifest.add_connector(ConnectorSpec::from_def(&def("a", server)));
        let contents = Edit::new(manifest).build(Audience::Shared).unwrap();
        let dir = place.root.join(".nan/plugins/notes");
        std::fs::create_dir_all(&dir).unwrap();
        for file in contents.files() {
            std::fs::write(dir.join(&file.path), &file.bytes).unwrap();
        }
    };
    let read = || {
        let (plugins, incomplete) = approved(&base, &place, 1).unwrap();
        let installed = Installed {
            plugins,
            incomplete,
        };
        installed.connectors()
    };
    let accept = || {
        let found = inspect(&base, &place, "notes", 1).unwrap();
        let record = approve(&base, &place, "notes", &found.sha256, 1).unwrap();
        let mut connectors = record.state.connectors.into_values();
        connectors.next().unwrap().id
    };
    run(async {
        write(&first);
        h.supply(project("p"), read()).await;
        h.connected(&[]).await;
        assert_eq!(first.received("initialize"), 0);

        let id = accept();
        h.supply(project("p"), read()).await;
        h.connected(&[&id]).await;
        assert_eq!(started(&first), 1);

        // Its address changes in the folder: it stops, and the new one is not
        // contacted.
        write(&moved);
        h.supply(project("p"), read()).await;
        h.connected(&[]).await;
        eventually(|| first.streams_closed() == 1).await;
        assert_eq!(moved.received("initialize"), 0);

        let new = accept();
        assert_ne!(new, id);
        h.supply(project("p"), read()).await;
        h.connected(&[&new]).await;
        assert_eq!((started(&first), started(&moved)), (1, 1));
    });
}

#[test]
fn reading_the_same_set_again_announces_nothing() {
    let server = server();
    let h = Harness::new();
    run(async {
        let connectors = set(&[def("a", &server)]);
        h.supply(Scope::App, connectors.clone()).await;
        h.connected(&["a"]).await;
        let before = h.notified.load(Ordering::SeqCst);
        h.supply(Scope::App, connectors).await;
        assert_eq!(h.notified.load(Ordering::SeqCst), before);
    });
}

#[test]
fn the_old_dialog_does_not_touch_the_connectors_of_a_plugin() {
    let server = server();
    let h = Harness::new();
    run(async {
        h.supply(Scope::App, set(&[def("a", &server)])).await;
        h.connected(&["a"]).await;
        let id = || "a".to_owned();
        for change in [
            Change::Delete { id: id() },
            Change::SetEnabled {
                id: id(),
                enabled: false,
            },
        ] {
            assert!(h.manager.change(change).await.is_err());
        }
        let edited = Draft {
            id: Some(id()),
            ..draft("Other", &server.sse_url())
        };
        let save = SaveRequest {
            draft: edited,
            force: true,
        };
        assert!(h.manager.save(save).await.is_err());
        h.connected(&["a"]).await;
        assert!(h.written.lock().unwrap().is_empty());
    });
}
