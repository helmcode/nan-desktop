//! rmcp's credential store backed by the app vault: one JSON entry per
//! connector holding the tokens, the URL they were granted for, the
//! server's last `WWW-Authenticate` challenge (which seeds discovery on the
//! next connect) and the client secret a dynamic registration returned.
//!
//! Every vault account has a generation. Signing out, deleting or editing
//! the connector moves it to a new one, and a write made for an older
//! generation is dropped: an authorization or a refresh still running when
//! the connector changed can never store or use its tokens.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use async_trait::async_trait;
use rmcp::transport::auth::{
    AuthError, CredentialRefreshGuard, CredentialStore, StoredCredentials,
};
use serde::{Deserialize, Serialize};

use crate::credentials::{CredError, CredentialStore as Vault};

#[derive(Clone, Serialize, Deserialize)]
pub struct Registration {
    pub issuer: String,
    pub token_endpoint: String,
    pub authorization_endpoint: String,
    pub registration_endpoint: String,
    pub scopes: Vec<String>,
    pub port: u16,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration: Option<Registration>,
    /// The connector URL (origin and path) the tokens were granted for.
    #[serde(default)]
    pub resource: String,
    pub credentials: StoredCredentials,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge: Option<String>,
    /// The secret of a dynamically registered client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

/// The connector URL without its query and fragment: what stored tokens
/// are bound to.
pub fn resource_of(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(url) => format!("{}{}", url.origin().ascii_serialization(), url.path()),
        Err(_) => url.to_owned(),
    }
}

/// The current generation of vault account `account`.
pub fn generation(account: &str) -> u64 {
    *slot(account).lock_generation()
}

/// Delete the vault accounts `tokens`, which move to a new generation, and
/// `others` in one step: if the vault refuses, everything stays.
pub fn forget(
    vault: &dyn Vault,
    tokens: BTreeSet<String>,
    others: &[String],
) -> Result<(), CredError> {
    // Always in the same order, so that two calls never wait for each other.
    let slots: Vec<_> = tokens.iter().map(|account| slot(account)).collect();
    let mut generations: Vec<_> = slots.iter().map(|slot| slot.lock_generation()).collect();
    for current in &mut generations {
        **current = next_generation();
    }
    let all: Vec<&str> = tokens.iter().chain(others).map(String::as_str).collect();
    vault.delete_many(&all)
}

/// Store a new authorization if `account` is still at `generation`, and
/// move it to a new generation so sessions holding the previous tokens stop
/// using them. `false` when the connector changed meanwhile.
pub fn commit(
    vault: &dyn Vault,
    account: &str,
    generation: u64,
    entry: &Entry,
) -> Result<bool, CredError> {
    let json = serde_json::to_string(entry).map_err(|e| CredError::Io(e.to_string()))?;
    write_at(vault, account, generation, &json, true)
}

/// Write `json` to `account` only while it is at `generation`, under the
/// account's generation lock. With `advance`, the account moves to a new
/// generation in the same lock, so operations that started before can no
/// longer write.
fn write_at(
    vault: &dyn Vault,
    account: &str,
    generation: u64,
    json: &str,
    advance: bool,
) -> Result<bool, CredError> {
    let slot = slot(account);
    let mut current = slot.lock_generation();
    if *current != generation {
        return Ok(false);
    }
    vault.set(account, json)?;
    if advance {
        *current = next_generation();
    }
    Ok(true)
}

/// The entry of `account` if it belongs to `resource` and the account is
/// still at `generation`. One that does not parse counts as none: the
/// connector needs authorization again.
pub fn read(
    vault: &dyn Vault,
    account: &str,
    resource: &str,
    generation: u64,
) -> Result<Option<Entry>, CredError> {
    let raw = vault.get(account)?;
    if *slot(account).lock_generation() != generation {
        return Ok(None);
    }
    Ok(raw
        .and_then(|json| serde_json::from_str::<Entry>(&json).ok())
        .filter(|entry| entry.resource == resource))
}

/// The tokens of one connector for one generation. Every read goes to the
/// vault, so a refresh made by another session is seen at once.
#[derive(Clone)]
pub struct VaultCredentials {
    vault: &'static dyn Vault,
    account: String,
    generation: u64,
    resource: String,
    challenge: Option<String>,
    registration: Option<Registration>,
    client_secret: Option<String>,
}

impl VaultCredentials {
    /// The store for `entry`, read at `generation`.
    pub fn new(vault: &'static dyn Vault, account: String, generation: u64, entry: &Entry) -> Self {
        Self {
            vault,
            account,
            generation,
            resource: entry.resource.clone(),
            challenge: entry.challenge.clone(),
            registration: entry.registration.clone(),
            client_secret: entry.client_secret.clone(),
        }
    }

    fn entry(&self, credentials: StoredCredentials) -> Entry {
        Entry {
            resource: self.resource.clone(),
            credentials,
            challenge: self.challenge.clone(),
            registration: self.registration.clone(),
            client_secret: self.client_secret.clone(),
        }
    }
}

#[async_trait]
impl CredentialStore for VaultCredentials {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let this = self.clone();
        let entry =
            blocking(move || read(this.vault, &this.account, &this.resource, this.generation))
                .await?;
        Ok(entry.map(|entry| entry.credentials))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let json = serde_json::to_string(&self.entry(credentials))
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))?;
        let this = self.clone();
        let saved =
            blocking(move || write_at(this.vault, &this.account, this.generation, &json, false))
                .await?;
        if saved {
            Ok(())
        } else {
            Err(AuthError::CredentialStoreError(
                "the connector changed".into(),
            ))
        }
    }

    async fn clear(&self) -> Result<(), AuthError> {
        let this = self.clone();
        blocking(move || {
            let slot = slot(&this.account);
            let current = slot.lock_generation();
            if *current == this.generation {
                this.vault.delete(&this.account)?;
            }
            Ok(())
        })
        .await
    }

    /// Sessions of the same connector refresh one at a time, so a rotated
    /// refresh token is never used twice.
    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        let lock = Arc::clone(&slot(&self.account).refresh);
        Ok(Some(CredentialRefreshGuard::new(lock.lock_owned().await)))
    }
}

/// The locks of one vault account. Refreshes hold `refresh` across the
/// whole exchange; `generation` is held only around a vault write, so an
/// invalidation never waits on the network.
#[derive(Clone, Default)]
struct Slot {
    refresh: Arc<tokio::sync::Mutex<()>>,
    generation: Arc<Mutex<u64>>,
}

impl Slot {
    fn lock_generation(&self) -> MutexGuard<'_, u64> {
        self.generation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn slot(account: &str) -> Slot {
    type Slots = Mutex<HashMap<String, Slot>>;
    static SLOTS: OnceLock<Slots> = OnceLock::new();
    let mut slots = SLOTS
        .get_or_init(Slots::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    slots.entry(account.to_owned()).or_default().clone()
}

/// Generations are unique across accounts and never repeat.
fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::SeqCst)
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CredError> + Send + 'static,
) -> Result<T, AuthError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| AuthError::CredentialStoreError(e.to_string()))?
        .map_err(|e| AuthError::CredentialStoreError(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::test_support::{MemoryStore, run};

    fn vault() -> &'static MemoryStore {
        Box::leak(Box::default())
    }

    fn entry(resource: &str) -> Entry {
        Entry {
            resource: resource.into(),
            credentials: StoredCredentials::new("app".into(), None, vec!["read".into()], Some(1)),
            challenge: Some("Bearer x".into()),
            registration: None,
            client_secret: Some("dyn-secret".into()),
        }
    }

    #[test]
    fn tokens_round_trip_with_the_challenge_and_the_client_secret() {
        let vault = vault();
        let account = "connector:r:round:oauth";
        assert!(
            commit(
                vault,
                account,
                generation(account),
                &entry("http://a.test/mcp")
            )
            .unwrap()
        );
        let now = generation(account);
        let stored = read(vault, account, "http://a.test/mcp", now)
            .unwrap()
            .unwrap();
        assert_eq!(stored.credentials.client_id, "app");
        assert_eq!(stored.challenge.as_deref(), Some("Bearer x"));
        assert_eq!(stored.client_secret.as_deref(), Some("dyn-secret"));

        let store = VaultCredentials::new(vault, account.into(), now, &stored);
        run(store.save(stored.credentials.clone())).unwrap();
        let saved = read(vault, account, "http://a.test/mcp", now)
            .unwrap()
            .unwrap();
        assert_eq!(saved.client_secret.as_deref(), Some("dyn-secret"));
        run(store.clear()).unwrap();
        assert!(vault.is_empty());
    }

    #[test]
    fn tokens_for_another_url_count_as_none() {
        let vault = vault();
        let account = "connector:r:bound:oauth";
        commit(
            vault,
            account,
            generation(account),
            &entry("http://a.test/mcp"),
        )
        .unwrap();
        let now = generation(account);
        assert!(
            read(vault, account, "http://b.test/mcp", now)
                .unwrap()
                .is_none()
        );
        assert!(
            read(vault, account, "http://a.test/other", now)
                .unwrap()
                .is_none()
        );
    }

    /// Move `account` to a new generation, with its tokens as they are.
    fn renew(account: &str) {
        *slot(account).lock_generation() = next_generation();
    }

    #[test]
    fn writes_for_an_older_generation_are_dropped() {
        let vault = vault();
        let account = "connector:r:stale:oauth";
        let before = generation(account);
        renew(account);
        assert!(!commit(vault, account, before, &entry("http://a.test/mcp")).unwrap());
        assert!(vault.is_empty());

        commit(
            vault,
            account,
            generation(account),
            &entry("http://a.test/mcp"),
        )
        .unwrap();
        let now = generation(account);
        let store = VaultCredentials::new(vault, account.into(), now, &entry("http://a.test/mcp"));
        renew(account);
        assert!(run(store.load()).unwrap().is_none());
        let refreshed = StoredCredentials::new("app".into(), None, Vec::new(), Some(2));
        assert!(run(store.save(refreshed)).is_err());
        run(store.clear()).unwrap();
        assert!(!vault.is_empty());

        forget(vault, [account.to_owned()].into(), &[]).unwrap();
        assert!(vault.is_empty());
    }

    #[test]
    fn an_unreadable_entry_counts_as_none() {
        let vault = vault();
        let account = "connector:r:junk:oauth";
        vault.set(account, "not json").unwrap();
        assert!(
            read(vault, account, "", generation(account))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_locked_vault_is_a_store_error() {
        let vault = vault();
        vault.set_failing(true);
        let account = "connector:r:locked:oauth";
        let store = VaultCredentials::new(vault, account.into(), generation(account), &entry(""));
        assert!(matches!(
            run(store.load()),
            Err(AuthError::CredentialStoreError(_))
        ));
    }
}
