//! Which projects have their connectors running. They run while the project
//! is on screen or a reply uses it, and for a while after, so that going back
//! to it does not connect again.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::editor::blocking;
use super::runtime::Installed;
use crate::connectors::manager::{Manager, RealmRef, Scope};
use crate::connectors::model::ConnectorsFile;

const LINGER: Duration = Duration::from_secs(10 * 60);

/// The realm folder's name and the project.
type Key = (String, String);

#[derive(Default)]
struct Use {
    holders: usize,
    /// Goes up each time the last holder leaves, so that only the newest
    /// wait counts.
    left: u64,
    /// What each running reply started with, by its hold.
    kept: BTreeMap<u64, Vec<Kept>>,
}

/// The folder name of a plugin and the ids of its connectors.
type Kept = (String, Vec<String>);

#[derive(Default)]
pub struct OpenProjects {
    /// Held from reading the plugins of a project until its connectors are
    /// the ones that were read.
    pub running: tokio::sync::Mutex<()>,
    uses: Mutex<BTreeMap<Key, Use>>,
    /// The projects on screen.
    shown: Mutex<Vec<Hold>>,
    holds: AtomicU64,
}

/// Keeps the connectors of a project running until it is dropped.
pub struct Hold {
    open: Arc<OpenProjects>,
    manager: Manager,
    realm: RealmRef,
    project: String,
    number: u64,
}

impl OpenProjects {
    pub fn hold(open: &Arc<Self>, manager: &Manager, realm: &RealmRef, project: &str) -> Hold {
        let hold = Hold {
            open: Arc::clone(open),
            manager: manager.clone(),
            realm: realm.clone(),
            project: project.to_owned(),
            number: open.holds.fetch_add(1, Ordering::Relaxed),
        };
        open.uses().entry(hold.key()).or_default().holders += 1;
        hold
    }

    /// Make `holds` the ones of the projects on screen.
    pub fn show(&self, holds: Vec<Hold>) {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        let last = std::mem::replace(&mut *shown, holds);
        drop(shown);
        drop(last);
    }

    /// Stop the connectors of `project` whoever uses it.
    pub async fn close(&self, manager: &Manager, realm: &RealmRef, project: &str) {
        let _running = self.running.lock().await;
        if let Some(used) = self.uses().get_mut(&key(realm, project)) {
            used.kept.clear();
        }
        stop(manager, realm, project).await;
    }

    /// Run the connectors of the approved plugins of `project` as they are
    /// now, if it is in use.
    pub async fn refresh(&self, manager: &Manager, realm: &RealmRef, project: &str) {
        let _running = self.running.lock().await;
        if !self.uses().contains_key(&key(realm, project)) {
            return;
        }
        let (at, of) = (realm.dir.clone(), project.to_owned());
        let found = blocking(move || Ok(Installed::of_project(&at, &of))).await;
        let found = found.unwrap_or_else(|_| Installed::unavailable());
        self.supply(manager, realm, project, &found).await;
    }

    /// Run the connectors of `found`, the plugins of `project`, for who has
    /// `running`. The replies that are running keep the ones that they started
    /// with.
    pub async fn supply(
        &self,
        manager: &Manager,
        realm: &RealmRef,
        project: &str,
        found: &Installed,
    ) {
        let scope = Scope::Project(project.to_owned());
        let kept = self.kept(realm, project, found);
        let connectors = found.connectors();
        manager
            .supply_keeping(realm, scope, connectors, &kept)
            .await;
    }

    /// Have the reply with `hold` keep the connectors of `found`.
    pub fn keep(&self, hold: &Hold, found: &Installed) {
        let plugins = found.plugins.iter();
        let kept: Vec<Kept> = plugins
            .map(|(_, plugin)| {
                let defs = plugin.sidecar.state.defs();
                let ids: Vec<String> = defs.into_iter().map(|def| def.id).collect();
                (plugin.sidecar.dir.clone(), ids)
            })
            .filter(|(_, ids)| !ids.is_empty())
            .collect();
        if let Some(used) = self.uses().get_mut(&hold.key())
            && !kept.is_empty()
        {
            used.kept.insert(hold.number, kept);
        }
    }

    /// The user changed the plugin `dir`: no reply keeps what it was.
    pub fn let_go(&self, realm: &RealmRef, project: &str, dir: &str) {
        if let Some(used) = self.uses().get_mut(&key(realm, project)) {
            for kept in used.kept.values_mut() {
                kept.retain(|(of, _)| of != dir);
            }
        }
    }

    /// The connectors that the running replies keep of the plugins that are
    /// not in `found`.
    fn kept(&self, realm: &RealmRef, project: &str, found: &Installed) -> Vec<String> {
        let uses = self.uses();
        let used = uses.get(&key(realm, project));
        let kept = used.iter().flat_map(|used| used.kept.values()).flatten();
        kept.filter(|(dir, _)| found.plugins.iter().all(|(_, p)| p.sidecar.dir != *dir))
            .flat_map(|(_, ids)| ids.iter().cloned())
            .collect()
    }

    fn uses(&self) -> MutexGuard<'_, BTreeMap<Key, Use>> {
        self.uses.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drop what the reply with the hold `number` kept, if it kept anything.
    fn unkeep(&self, key: &Key, number: u64) -> bool {
        let mut uses = self.uses();
        uses.get_mut(key)
            .is_some_and(|used| used.kept.remove(&number).is_some())
    }

    /// Note that a holder of `key` left. Returns which wait starts now, if it
    /// was the last one.
    fn leave(&self, key: &Key) -> Option<u64> {
        let mut uses = self.uses();
        let used = uses.get_mut(key)?;
        used.holders = used.holders.saturating_sub(1);
        if used.holders > 0 {
            return None;
        }
        used.left += 1;
        Some(used.left)
    }

    /// Forget `key` if nobody has used it since the wait `left` started.
    fn expire(&self, key: &Key, left: u64) -> bool {
        let mut uses = self.uses();
        let idle = uses
            .get(key)
            .is_some_and(|used| used.holders == 0 && used.left == left);
        if idle {
            uses.remove(key);
        }
        idle
    }
}

fn key(realm: &RealmRef, project: &str) -> Key {
    (realm.hash.clone(), project.to_owned())
}

impl Hold {
    fn key(&self) -> Key {
        key(&self.realm, &self.project)
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let key = self.key();
        let kept = self.open.unkeep(&key, self.number);
        let left = self.open.leave(&key);
        if !kept && left.is_none() {
            return;
        }
        let open = Arc::clone(&self.open);
        let (manager, realm) = (self.manager.clone(), self.realm.clone());
        tauri::async_runtime::spawn(async move {
            if kept {
                open.refresh(&manager, &realm, &key.1).await;
            }
            let Some(left) = left else {
                return;
            };
            tokio::time::sleep(LINGER).await;
            let _running = open.running.lock().await;
            if open.expire(&key, left) {
                stop(&manager, &realm, &key.1).await;
            }
        });
    }
}

async fn stop(manager: &Manager, realm: &RealmRef, project: &str) {
    let scope = Scope::Project(project.to_owned());
    manager
        .supply(realm, scope, ConnectorsFile::default())
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        ("realm".into(), "web".into())
    }

    fn enter(open: &OpenProjects) {
        open.uses().entry(key()).or_default().holders += 1;
    }

    #[test]
    fn a_project_stops_only_after_the_last_use_and_its_wait() {
        let open = OpenProjects::default();
        enter(&open);
        enter(&open);
        assert_eq!(open.leave(&key()), None, "a reply still uses it");
        let left = open.leave(&key()).unwrap();
        assert!(open.expire(&key(), left));
        assert!(open.uses().is_empty());
    }

    #[test]
    fn coming_back_during_the_wait_keeps_it_running() {
        let open = OpenProjects::default();
        enter(&open);
        let first = open.leave(&key()).unwrap();
        enter(&open);
        assert!(!open.expire(&key(), first), "it is on screen again");
        let second = open.leave(&key()).unwrap();
        assert!(!open.expire(&key(), first), "the wait started again");
        assert!(open.expire(&key(), second));
    }
}
