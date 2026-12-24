//! What an account needs once, when it becomes the active one, before its
//! plugins are read: turning its connectors and skills into plugins, and the
//! skills that come with the app.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use super::migrate::{self, Failed, Outcome};
use super::{PluginError, defaults};
use crate::connectors::model::ConnectorsFile;
use crate::skills::now_millis;

/// How long the migration waits for the window's texts before going on
/// without them.
const WAIT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Start {
    /// What the servers of the catalog are for, by address, in the user's
    /// language. `None` until the window sends them.
    descriptions: Mutex<Option<BTreeMap<String, String>>>,
    arrived: Condvar,
    /// The pieces without a plugin, by realm folder.
    failed: Mutex<BTreeMap<PathBuf, Vec<Failed>>>,
}

impl Start {
    pub fn describe(&self, texts: BTreeMap<String, String>) {
        *self
            .descriptions
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(texts);
        self.arrived.notify_all();
    }

    pub(super) fn descriptions(&self, wait: Duration) -> BTreeMap<String, String> {
        let texts = self
            .descriptions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (texts, _) = self
            .arrived
            .wait_timeout_while(texts, wait, |texts| texts.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        texts.clone().unwrap_or_default()
    }

    /// Get the account in `realm`, whose own connectors are `connectors`,
    /// ready. Blocks until the descriptions arrive if there are connectors.
    pub fn run(&self, realm: &Path, connectors: &ConnectorsFile) {
        let descriptions = match connectors.connectors.is_empty() {
            true => BTreeMap::new(),
            false => self.descriptions(WAIT),
        };
        let now = now_millis();
        let Outcome { failed, saved } = migrate::run(realm, connectors, &descriptions, now);
        if let Err(err) = saved {
            log("saving the migration", &err);
        }
        for piece in &failed {
            log(
                &format!("migrating {:?} {}", piece.piece, piece.id),
                &piece.reason,
            );
        }
        if let Err(err) = defaults::seed(realm, now) {
            log("default skills", &err);
        }
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(realm.to_owned(), failed);
    }

    /// The connectors and skills of `realm` that are not plugins yet. They
    /// are tried again the next time the app opens.
    pub fn failed(&self, realm: &Path) -> Vec<Failed> {
        let failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        failed.get(realm).cloned().unwrap_or_default()
    }
}

/// Only the code of the error: the rest can say names and paths.
fn log(what: &str, err: &PluginError) {
    let err = serde_json::to_value(err).unwrap_or_default();
    let code = err["code"].as_str().unwrap_or("unknown");
    eprintln!("plugins: {what} failed: {code}");
}
