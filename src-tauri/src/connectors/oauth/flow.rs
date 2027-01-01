//! One authorization in the browser, and the authorized HTTP client a
//! connection uses afterwards.

use std::future::Future;
use std::net::IpAddr;
use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE, WWW_AUTHENTICATE};
use rmcp::model::ProtocolVersion;
use rmcp::transport::auth::{
    AuthClient, AuthError, AuthorizationManager, AuthorizationMetadata, AuthorizationRequest,
    AuthorizationSession, CredentialStore, InMemoryCredentialStore, OAuthClientConfig,
};
use serde_json::json;
use tokio::sync::watch;

use super::loopback::{Callback, Page, finish};
use super::storage::{self, Entry, VaultCredentials, blocking, resource_of};
use super::{AuthorizeOutcome, Browser, REVOKE_TIMEOUT};
use crate::credentials::CredentialStore as Vault;

/// The name the app registers with an authorization server.
pub(super) const CLIENT_NAME: &str = "Helmcode Desktop";
/// Longest the request that asks the server for its challenge may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest the exchange of the code for tokens may take.
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(30);
/// The redirect URI given when a client is configured to refresh tokens.
/// Refreshing never redirects, so no listener answers it.
const REFRESH_REDIRECT: &str = "http://127.0.0.1/callback";

/// The OAuth client from Advanced, or one that comes with the app. `Debug`
/// never prints the secret.
#[derive(Clone, Default)]
pub struct ClientSettings {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub scopes: Vec<String>,
}

impl ClientSettings {
    /// These settings, completed with the ones `built_in` to the app: its
    /// client when no client ID is set, its scopes when there are none.
    pub fn or_built_in(mut self, built_in: Option<Self>) -> Self {
        let Some(built_in) = built_in else {
            return self;
        };
        if self.client_id.is_none() {
            self.client_id = built_in.client_id;
            self.client_secret = built_in.client_secret;
        }
        if self.scopes.is_empty() {
            self.scopes = built_in.scopes;
        }
        self
    }
}

impl std::fmt::Debug for ClientSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientSettings")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// What one authorization needs: the connector's URL and client, the vault
/// account its tokens go to and the account's generation when it started.
#[derive(Debug)]
pub struct Authorization {
    pub url: String,
    pub settings: ClientSettings,
    pub account: String,
    pub generation: u64,
}

/// Run one authorization: discovery, registration when there is no client
/// ID, then the browser. Waiting ends when the browser comes back,
/// `browser.timeout` passes, or the sender of `stop` is dropped. Once the
/// browser is back, the code exchange and the commit of the tokens run to
/// the end, so tokens that were stored always end as authorized. `current`
/// is asked again right before the browser opens and before the tokens are
/// stored; when it says no, the authorization ends as cancelled.
pub async fn authorize<F, Fut>(
    http: &reqwest::Client,
    vault: &'static dyn Vault,
    authorization: Authorization,
    browser: &Browser,
    stop: watch::Receiver<()>,
    current: F,
) -> AuthorizeOutcome
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let mut stopped = stop.clone();
    let check = || async { current().await && stop.has_changed().is_ok() };
    let waiting = async {
        tokio::select! {
            returned = run(http, vault, authorization, browser, &check) => returned,
            _ = stopped.changed() => Err(AuthorizeOutcome::Cancelled),
        }
    };
    match tokio::time::timeout(browser.timeout, waiting).await {
        Ok(Ok(returned)) => returned.complete(vault, &check).await,
        Ok(Err(outcome)) => outcome,
        Err(_) => AuthorizeOutcome::TimedOut,
    }
}

/// The browser came back with a code: what is left is the exchange and the
/// commit.
struct Returned {
    session: AuthorizationSession,
    tokens: InMemoryCredentialStore,
    callback: String,
    stream: tokio::net::TcpStream,
    url: String,
    challenge: Option<String>,
    registered_secret: Option<String>,
    registration: Option<storage::Registration>,
    account: String,
    generation: u64,
}

impl Returned {
    async fn complete<F, Fut>(self, vault: &'static dyn Vault, current: &F) -> AuthorizeOutcome
    where
        F: Fn() -> Fut,
        Fut: Future<Output = bool>,
    {
        let exchange = tokio::time::timeout(
            EXCHANGE_TIMEOUT,
            self.session.handle_callback_url(&self.callback),
        );
        let outcome = match exchange.await {
            Err(_) => AuthorizeOutcome::Failed,
            Ok(Ok(_)) => match self.tokens.load().await {
                Ok(Some(credentials)) if current().await => {
                    let entry = Entry {
                        resource: resource_of(&self.url),
                        credentials,
                        challenge: self.challenge,
                        client_secret: self.registered_secret,
                        registration: self.registration,
                    };
                    store(vault, self.account, self.generation, entry).await
                }
                Ok(Some(_)) => AuthorizeOutcome::Cancelled,
                _ => AuthorizeOutcome::Failed,
            },
            Ok(Err(AuthError::CredentialStoreError(_))) => AuthorizeOutcome::Failed,
            Ok(Err(_)) => AuthorizeOutcome::Rejected,
        };
        let page = match outcome {
            AuthorizeOutcome::Authorized => Page::Done,
            _ => Page::Failed,
        };
        finish(self.stream, page).await;
        outcome
    }
}

async fn run<F, Fut>(
    http: &reqwest::Client,
    vault: &'static dyn Vault,
    authorization: Authorization,
    browser: &Browser,
    current: &F,
) -> Result<Returned, AuthorizeOutcome>
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let Authorization {
        url,
        settings,
        account,
        generation,
    } = authorization;
    let challenge = probe(http, &url).await;
    let Ok(mut manager) = manager_for(&url).await else {
        return Err(AuthorizeOutcome::Failed);
    };
    let tokens = InMemoryCredentialStore::new();
    manager.set_credential_store(tokens.clone());
    let Ok(resolution) = manager
        .resolve_metadata_from_challenge(challenge.as_deref())
        .await
    else {
        return Err(AuthorizeOutcome::Failed);
    };
    let super::identity::Identity {
        loopback,
        client_id,
        client_secret,
        registration,
    } = super::identity::select(
        &mut manager,
        resolution.metadata,
        &settings,
        vault,
        &account,
        generation,
        &url,
    )
    .await?;
    let registered_secret = registration.as_ref().and(client_secret.clone());
    let mut request = AuthorizationRequest::new(loopback.redirect_uri())
        .with_client_name(CLIENT_NAME)
        .with_initial_scope_selection();
    request = match client_id {
        Some(id) => request.with_preregistered_client(id),
        None => request.with_client_metadata_url(super::identity::DOCUMENT),
    };
    if !settings.scopes.is_empty() {
        request = request.with_scopes(settings.scopes);
    }
    if let Some(secret) = client_secret {
        request = request.with_client_secret(secret);
    }
    let Ok(session) = AuthorizationSession::new(manager, request).await else {
        return Err(AuthorizeOutcome::Failed);
    };
    let page = session.get_authorization_url().to_owned();
    let Some(state) = state_of(&page) else {
        return Err(AuthorizeOutcome::Failed);
    };
    if !current().await {
        return Err(AuthorizeOutcome::Cancelled);
    }
    if browser.open(&page).is_err() {
        return Err(AuthorizeOutcome::Failed);
    }
    match loopback.wait(&state).await {
        None => Err(AuthorizeOutcome::Failed),
        Some(Callback::Denied { error, stream }) => {
            finish(stream, Page::Failed).await;
            if error == "access_denied" {
                Err(AuthorizeOutcome::Rejected)
            } else {
                Err(AuthorizeOutcome::Refused { error })
            }
        }
        Some(Callback::Code {
            url: callback,
            stream,
        }) => Ok(Returned {
            session,
            tokens,
            callback,
            stream,
            url,
            challenge,
            registered_secret,
            registration,
            account,
            generation,
        }),
    }
}

/// Store the new tokens unless the connector changed since the
/// authorization started.
async fn store(
    vault: &'static dyn Vault,
    account: String,
    generation: u64,
    entry: Entry,
) -> AuthorizeOutcome {
    match blocking(move || storage::commit(vault, &account, generation, &entry)).await {
        Ok(true) => AuthorizeOutcome::Authorized,
        Ok(false) => AuthorizeOutcome::Cancelled,
        Err(_) => AuthorizeOutcome::Failed,
    }
}

/// rmcp's authorization manager for `url`. Discovery reaches loopback
/// addresses only from a loopback connector (rmcp's own rule), and private
/// addresses only from a connector that is itself on a private network.
/// Link-local and reserved addresses are never reached.
async fn manager_for(url: &str) -> Result<AuthorizationManager, AuthError> {
    if on_private_network(url).await {
        AuthorizationManager::new_allowing_private_addresses(url).await
    } else {
        AuthorizationManager::new(url).await
    }
}

/// Whether every address of `url`'s host is private.
async fn on_private_network(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return all_private(&[ip]);
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let found = tokio::time::timeout(PROBE_TIMEOUT, tokio::net::lookup_host((host, port))).await;
    let addresses: Vec<IpAddr> = match found {
        Ok(Ok(addresses)) => addresses.map(|address| address.ip()).collect(),
        _ => Vec::new(),
    };
    all_private(&addresses)
}

fn all_private(addresses: &[IpAddr]) -> bool {
    !addresses.is_empty() && addresses.iter().all(is_private)
}

/// RFC 1918 and unique-local IPv6 addresses.
fn is_private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => ip.is_private(),
            None => (ip.segments()[0] & 0xfe00) == 0xfc00,
        },
    }
}

/// Whether `url` is https, or http on loopback.
pub(in crate::connectors) fn secure_page(url: &reqwest::Url) -> bool {
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    url.scheme() == "https" || (url.scheme() == "http" && loopback)
}

/// The `state` of an authorization URL, which the redirect must carry back.
/// `None` when the URL is not one the browser should open: only HTTPS, or
/// HTTP on loopback.
fn state_of(page: &str) -> Option<String> {
    let url = reqwest::Url::parse(page).ok()?;
    if !secure_page(&url) {
        return None;
    }
    url.query_pairs()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned())
}

/// The revocation endpoint the authorization server's metadata names, when
/// it is https, or http on loopback.
fn revocation_endpoint(metadata: &AuthorizationMetadata) -> Option<reqwest::Url> {
    let endpoint = metadata
        .additional_fields
        .get("revocation_endpoint")?
        .as_str()?;
    let url = reqwest::Url::parse(endpoint).ok()?;
    secure_page(&url).then_some(url)
}

/// `pairs` encoded as an `application/x-www-form-urlencoded` body.
fn form_body(pairs: &[(&str, &str)]) -> Option<String> {
    let mut url = reqwest::Url::parse("http://localhost/").ok()?;
    url.query_pairs_mut().extend_pairs(pairs);
    url.query().map(str::to_owned)
}

/// The server's `WWW-Authenticate` challenge, which points discovery at its
/// protected-resource metadata: the answer to an unauthenticated
/// `initialize`, or, from a server that does not take a POST there (the
/// legacy SSE transport), to opening its event stream.
async fn probe(http: &reqwest::Client, url: &str) -> Option<String> {
    let body = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": {
            "protocolVersion": ProtocolVersion::LATEST_WITH_INITIALIZE,
            "capabilities": {},
            "clientInfo": {"name": "helmcode-desktop", "version": env!("CARGO_PKG_VERSION")},
        },
    });
    let posted = http
        .post(url)
        .header(ACCEPT, "application/json, text/event-stream")
        .json(&body)
        .timeout(PROBE_TIMEOUT)
        .send()
        .await;
    if let Ok(response) = &posted
        && (response.status().is_success()
            || response.status() == reqwest::StatusCode::UNAUTHORIZED)
    {
        return challenge_of(response);
    }
    drop(posted);
    let opened = http
        .get(url)
        .header(ACCEPT, "text/event-stream")
        .timeout(PROBE_TIMEOUT)
        .send()
        .await
        .ok()?;
    challenge_of(&opened)
}

fn challenge_of(response: &reqwest::Response) -> Option<String> {
    if response.status() != reqwest::StatusCode::UNAUTHORIZED {
        return None;
    }
    let challenge = response.headers().get(WWW_AUTHENTICATE)?.to_str().ok()?;
    Some(challenge.to_owned())
}

/// The stored authorization of a connector. `Debug` names the accounts
/// only.
#[derive(Clone)]
pub struct Login {
    pub vault: &'static dyn Vault,
    pub account: String,
    /// The vault account of the OAuth client secret, when there is one.
    pub secret_account: Option<String>,
    /// What the app comes with for this server.
    pub built_in: Option<ClientSettings>,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("account", &self.account)
            .field("secret_account", &self.secret_account)
            .finish()
    }
}

impl Login {
    /// An HTTP client that sends the stored access token and refreshes it
    /// before it expires and when the server rejects it. `Ok(None)` when
    /// there are no tokens for `url`, or they belong to another
    /// authorization server.
    pub async fn client(
        &self,
        http: &reqwest::Client,
        url: &str,
    ) -> Result<Option<AuthClient<reqwest::Client>>, AuthError> {
        let generation = storage::generation(&self.account);
        let resource = resource_of(url);
        let (vault, account) = (self.vault, self.account.clone());
        let Some(entry) =
            blocking(move || storage::read(vault, &account, &resource, generation)).await?
        else {
            return Ok(None);
        };
        let mut manager = manager_for(url).await?;
        manager.set_credential_store(VaultCredentials::new(
            self.vault,
            self.account.clone(),
            generation,
            &entry,
        ));
        let resolution = manager
            .resolve_metadata_from_challenge(entry.challenge.as_deref())
            .await?;
        manager.set_metadata(resolution.metadata);
        if !manager.initialize_from_store().await? {
            return Ok(None);
        }
        let secret = self.secret_of(&entry).await?;
        if let Some(secret) = secret {
            let config = OAuthClientConfig::new(entry.credentials.client_id, REFRESH_REDIRECT)
                .with_client_secret(secret);
            manager.configure_client(config)?;
        }
        Ok(Some(AuthClient::new(http.clone(), manager)))
    }

    /// Ask the authorization server to revoke the stored tokens (RFC 7009)
    /// when its metadata names a revocation endpoint: the refresh token
    /// first, then the access token. Best effort and bounded by
    /// `REVOKE_TIMEOUT`; the caller deletes the tokens from the vault
    /// whatever the answer.
    pub async fn revoke(&self, http: &reqwest::Client, url: &str) {
        if let Some(revocation) = self.revocation(url).await {
            revocation.send(http).await;
        }
    }

    /// What it takes to revoke the stored tokens once they are deleted, or
    /// `None` if there are none.
    pub async fn revocation(&self, url: &str) -> Option<Revocation> {
        let generation = storage::generation(&self.account);
        let resource = resource_of(url);
        let (vault, account) = (self.vault, self.account.clone());
        let read = blocking(move || storage::read(vault, &account, &resource, generation));
        let entry = read.await.ok()??;
        let secret = self.secret_of(&entry).await.ok().flatten();
        Some(Revocation {
            url: url.to_owned(),
            entry,
            secret,
        })
    }

    /// The secret of the client that got the tokens of `entry`: the one it
    /// registered with, the built-in client's or the one from Advanced.
    async fn secret_of(&self, entry: &Entry) -> Result<Option<String>, AuthError> {
        if let Some(secret) = &entry.client_secret {
            return Ok(Some(secret.clone()));
        }
        if let Some(built_in) = &self.built_in
            && built_in.client_id.as_ref() == Some(&entry.credentials.client_id)
        {
            return Ok(built_in.client_secret.clone());
        }
        let Some(account) = self.secret_account.clone() else {
            return Ok(None);
        };
        let vault = self.vault;
        blocking(move || vault.get(&account)).await
    }
}

/// Tokens to revoke, out of the vault.
pub struct Revocation {
    url: String,
    entry: Entry,
    secret: Option<String>,
}

impl Revocation {
    /// Best effort and bounded by `REVOKE_TIMEOUT`.
    pub async fn send(&self, http: &reqwest::Client) {
        let _ = tokio::time::timeout(REVOKE_TIMEOUT, self.send_now(http)).await;
    }

    async fn send_now(&self, http: &reqwest::Client) {
        let Self { url, entry, secret } = self;
        let Some(tokens) = entry
            .credentials
            .token_response
            .as_ref()
            .and_then(|tokens| serde_json::to_value(tokens).ok())
        else {
            return;
        };
        let Ok(manager) = manager_for(url).await else {
            return;
        };
        let Ok(resolution) = manager
            .resolve_metadata_from_challenge(entry.challenge.as_deref())
            .await
        else {
            return;
        };
        let Some(endpoint) = revocation_endpoint(&resolution.metadata) else {
            return;
        };
        for hint in ["refresh_token", "access_token"] {
            let Some(token) = tokens[hint].as_str() else {
                continue;
            };
            let mut form = vec![
                ("token", token),
                ("token_type_hint", hint),
                ("client_id", entry.credentials.client_id.as_str()),
            ];
            if let Some(secret) = secret {
                form.push(("client_secret", secret));
            }
            let Some(body) = form_body(&form) else {
                return;
            };
            let _ = http
                .post(endpoint.clone())
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(body)
                .send()
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_loopback_pages_are_opened() {
        assert_eq!(
            state_of("https://as.test/authorize?state=s1&code_challenge=x").as_deref(),
            Some("s1")
        );
        assert_eq!(
            state_of("http://127.0.0.1:9/authorize?state=s1").as_deref(),
            Some("s1")
        );
        assert_eq!(state_of("http://as.test/authorize?state=s1"), None);
        assert_eq!(state_of("javascript:alert(1)"), None);
        assert_eq!(state_of("https://as.test/authorize"), None);
    }

    #[test]
    fn only_a_connector_on_a_private_network_reaches_private_addresses() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        assert!(all_private(&[ip("10.1.2.3")]));
        assert!(all_private(&[ip("192.168.1.10"), ip("172.16.0.2")]));
        assert!(all_private(&[ip("fd00::1")]));
        assert!(!all_private(&[ip("10.1.2.3"), ip("93.184.216.34")]));
        assert!(!all_private(&[ip("93.184.216.34")]));
        assert!(!all_private(&[ip("127.0.0.1")]));
        assert!(!all_private(&[ip("169.254.169.254")]));
        assert!(!all_private(&[]));
        tauri::async_runtime::block_on(async {
            assert!(on_private_network("http://10.0.0.7:8080/mcp").await);
            assert!(on_private_network("https://[fd12::7]/mcp").await);
            assert!(!on_private_network("https://93.184.216.34/mcp").await);
            assert!(!on_private_network("http://127.0.0.1:9/mcp").await);
        });
    }

    #[test]
    fn only_a_secure_revocation_endpoint_is_used() {
        let metadata = |revocation: Option<&str>| -> AuthorizationMetadata {
            let mut value = json!({
                "authorization_endpoint": "https://as.test/authorize",
                "token_endpoint": "https://as.test/token",
            });
            if let Some(endpoint) = revocation {
                value["revocation_endpoint"] = json!(endpoint);
            }
            serde_json::from_value(value).unwrap()
        };
        let endpoint = |revocation| revocation_endpoint(&metadata(revocation)).map(String::from);
        assert_eq!(
            endpoint(Some("https://as.test/revoke")).as_deref(),
            Some("https://as.test/revoke")
        );
        assert!(endpoint(Some("http://127.0.0.1:9/revoke")).is_some());
        assert_eq!(endpoint(Some("http://as.test/revoke")), None);
        assert_eq!(endpoint(Some("not a url")), None);
        assert_eq!(endpoint(None), None);
    }

    #[test]
    fn the_revocation_form_is_url_encoded() {
        assert_eq!(
            form_body(&[("token", "a b&c"), ("client_id", "app")]).as_deref(),
            Some("token=a+b%26c&client_id=app")
        );
    }

    #[test]
    fn debug_never_prints_the_client_secret() {
        let settings = ClientSettings {
            client_id: Some("app".into()),
            client_secret: Some("s3cret".into()),
            scopes: vec!["read".into()],
        };
        let printed = format!("{settings:?}");
        assert!(!printed.contains("s3cret"));
        assert!(printed.contains("app"));
    }
}
