//! Authorizing a connector in the browser, from its card, the "+" menu or
//! step 2 of the dialog. One authorization per connector runs at a time: a
//! new one cancels the previous one.

use std::collections::HashMap;
use std::time::Instant;

use tokio::sync::watch;

use super::{Inner, Manager, RealmRef, SIGNED_OUT, State, find_def, is_enabled};
use crate::connectors::model::{AuthKind, ConnectorDef};
use crate::connectors::oauth::{
    self, Authorization, AuthorizeOutcome, ClientSettings, Limiter, Login, Revocation,
};
use crate::connectors::secrets::Secrets;
use crate::credentials::CredentialStore;

/// What an authorization needs once it may start.
struct Started {
    vault: &'static dyn CredentialStore,
    http: reqwest::Client,
    realm: RealmRef,
    def: ConnectorDef,
    /// The vault account of the connector's tokens.
    account: String,
    /// The generation of that account when the authorization started.
    generation: u64,
}

const NOT_AUTOMATIC: &str = "Only connectors with automatic authentication are authorized.";

/// Authorizations in progress and recent failures. Reset with the realm.
#[derive(Default)]
pub(super) struct Authorizations {
    /// Connector id → (ticket, stop). Dropping the sender stops it.
    pending: HashMap<String, (u64, watch::Sender<()>)>,
    limiter: Limiter,
}

impl Authorizations {
    /// Stop the authorization of `id`, if one is running.
    pub(super) fn cancel(&mut self, id: &str) {
        self.pending.remove(id);
    }

    /// Drop authorization `ticket` of `id` once it has ended.
    fn forget(&mut self, id: &str, ticket: u64) {
        if self.is_current(id, ticket) {
            self.pending.remove(id);
        }
    }

    #[cfg(test)]
    pub(super) fn is_pending(&self, id: &str) -> bool {
        self.pending.contains_key(id)
    }

    fn is_current(&self, id: &str, ticket: u64) -> bool {
        self.pending
            .get(id)
            .is_some_and(|(pending, _)| *pending == ticket)
    }
}

impl Manager {
    /// Authorize connector `id` in the browser and, once authorized,
    /// reconnect it if it is on. Only a user action calls this.
    pub async fn authorize(&self, id: &str) -> Result<AuthorizeOutcome, String> {
        // Registered before anything waits, so a cancel from now on is seen.
        let (ticket, stop) = {
            let mut state = self.inner.state.lock().await;
            // The ticket comes from the session counter, which is never
            // reset, so a completion from before a realm switch never
            // matches a later authorization.
            state.next_generation += 1;
            let ticket = state.next_generation;
            let (sender, stop) = watch::channel(());
            state
                .authorizations
                .pending
                .insert(id.to_owned(), (ticket, sender));
            (ticket, stop)
        };
        let started = match self.start_authorization(id, ticket).await {
            Ok(Ok(started)) => started,
            Ok(Err(outcome)) => {
                self.forget(id, ticket).await;
                return Ok(outcome);
            }
            Err(error) => {
                self.forget(id, ticket).await;
                return Err(error);
            }
        };
        let realm = started.realm.clone();
        let outcome = self.run_authorization(started, ticket, stop).await;
        self.finish_authorization(id, ticket, realm, outcome).await
    }

    pub(super) async fn finish_authorization(
        &self,
        id: &str,
        ticket: u64,
        realm: RealmRef,
        outcome: Result<AuthorizeOutcome, String>,
    ) -> Result<AuthorizeOutcome, String> {
        let _writing = self.inner.writing.lock().await;
        let mut state = self.inner.state.lock().await;
        // Stored tokens are the connector's authorization even when a cancel
        // arrived after they were committed.
        let authorized = matches!(outcome, Ok(AuthorizeOutcome::Authorized));
        if !authorized && !current(&state, id, ticket, &realm) {
            return Ok(AuthorizeOutcome::Cancelled);
        }
        state.authorizations.forget(id, ticket);
        let outcome = outcome?;
        let mut completed = None;
        if state.realm.as_ref() == Some(&realm) {
            if authorized
                && let Some(prefs) = state.file.prefs.get_mut(id).filter(|p| p.pending_setup)
            {
                prefs.pending_setup = false;
                completed = Some(state.file.clone());
            }
            state
                .authorizations
                .limiter
                .record(id, &outcome, Instant::now());
            if authorized && is_enabled(&state.file, id) {
                self.inner.start(&mut state, id);
            }
        }
        drop(state);
        if let Some(file) = completed {
            // The vault confirms completion on reload if the marker remains on disk.
            let _ = self.inner.persist(&realm, id, file).await;
        }
        (self.inner.deps.notify)();
        Ok(outcome)
    }

    /// Check that `id` can be authorized now. `Ok(Err(outcome))` ends the
    /// authorization with `outcome` before the browser is involved.
    async fn start_authorization(
        &self,
        id: &str,
        ticket: u64,
    ) -> Result<Result<Started, AuthorizeOutcome>, String> {
        self.sync().await;
        let vault = (self.inner.deps.vault)().map_err(|e| e.to_string())?;
        let state = self.inner.state.lock().await;
        let realm = state.realm.clone().ok_or(SIGNED_OUT)?;
        if !current(&state, id, ticket, &realm) {
            return Ok(Err(AuthorizeOutcome::Cancelled));
        }
        let def = find_def(&state.file, id)?;
        if def.auth != AuthKind::Automatic {
            return Err(NOT_AUTOMATIC.into());
        }
        if let Err(wait) = state.authorizations.limiter.check(id, Instant::now()) {
            let retry_after_secs = wait.as_secs_f64().ceil().max(1.0) as u64;
            return Ok(Err(AuthorizeOutcome::Limited { retry_after_secs }));
        }
        let Some(http) = self.inner.deps.http.clone() else {
            return Ok(Err(AuthorizeOutcome::Failed));
        };
        let account = Secrets::new(vault, &realm.hash).oauth_account(&def.id);
        let generation = oauth::generation(&account);
        Ok(Ok(Started {
            vault,
            http,
            realm,
            def,
            account,
            generation,
        }))
    }

    async fn run_authorization(
        &self,
        started: Started,
        ticket: u64,
        mut stop: watch::Receiver<()>,
    ) -> Result<AuthorizeOutcome, String> {
        let Started {
            vault,
            http,
            realm,
            def,
            account,
            generation,
        } = started;
        let secret_def = def.clone();
        let read = self
            .inner
            .vault_task(&realm, move |secrets| secrets.client_secret(&secret_def));
        let client_secret = tokio::select! {
            read = read => read?,
            _ = stop.changed() => return Ok(AuthorizeOutcome::Cancelled),
        };
        let authorization = Authorization {
            url: def.url.clone(),
            settings: ClientSettings {
                client_id: def.oauth.client_id.clone(),
                client_secret,
                scopes: def.oauth.scopes.clone(),
            }
            .or_built_in((self.inner.deps.built_in)(&def.url)),
            account,
            generation,
        };
        let browser = &self.inner.deps.browser;
        let current = || self.is_current(&def.id, ticket, &realm);
        Ok(oauth::authorize(&http, vault, authorization, browser, stop, current).await)
    }

    /// Whether authorization `ticket` of `id` still applies: same account,
    /// and the connector was not saved, deleted or signed out since.
    async fn is_current(&self, id: &str, ticket: u64, realm: &RealmRef) -> bool {
        self.sync().await;
        let state = self.inner.state.lock().await;
        current(&state, id, ticket, realm)
    }

    async fn forget(&self, id: &str, ticket: u64) {
        let mut state = self.inner.state.lock().await;
        state.authorizations.forget(id, ticket);
    }

    /// Stop waiting for the browser on connector `id`.
    pub async fn cancel_authorization(&self, id: &str) {
        let mut state = self.inner.state.lock().await;
        state.authorizations.cancel(id);
    }
}

fn current(state: &State, id: &str, ticket: u64, realm: &RealmRef) -> bool {
    state.realm.as_ref() == Some(realm) && state.authorizations.is_current(id, ticket)
}

impl Inner {
    /// Ask the authorization server to revoke the stored tokens of `def`
    /// before they are deleted. Best effort: see `Login::revoke`.
    pub(super) async fn revoke(&self, realm: &RealmRef, def: &ConnectorDef) {
        if let (Some(login), Some(http)) = (self.login(realm, def), &self.deps.http) {
            login.revoke(http, &def.url).await;
        }
    }

    /// What revoking the stored tokens of `def` takes after deleting them.
    pub(super) async fn revocation(
        &self,
        realm: &RealmRef,
        def: &ConnectorDef,
    ) -> Option<Revocation> {
        self.login(realm, def)?.revocation(&def.url).await
    }

    /// The stored authorization of an automatic connector, for connecting.
    pub(super) fn login(&self, realm: &RealmRef, def: &ConnectorDef) -> Option<Login> {
        if def.auth != AuthKind::Automatic {
            return None;
        }
        let vault = (self.deps.vault)().ok()?;
        let secrets = Secrets::new(vault, &realm.hash);
        Some(Login {
            vault,
            account: secrets.oauth_account(&def.id),
            secret_account: secrets.secret_account(def),
            built_in: (self.deps.built_in)(&def.url),
        })
    }

    /// Whether `def` is known to need OAuth before its server says so: it
    /// has a client ID, or the app comes with settings for its server.
    pub(super) fn must_authorize(&self, def: &ConnectorDef) -> bool {
        def.auth == AuthKind::Automatic
            && (def.oauth.client_id.is_some() || (self.deps.built_in)(&def.url).is_some())
    }
}
