//! A hermetic OAuth authorization server for tests, served by the mock MCP
//! server (`MockConfig::oauth`), and a browser that follows the
//! authorization page by itself.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Browser;

/// An HTTP answer of the mock.
pub struct Answer {
    pub status: &'static str,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Answer {
    fn json(status: &'static str, body: Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", "application/json".into())],
            body: body.to_string(),
        }
    }

    fn status(status: &'static str) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: String::new(),
        }
    }
}

struct Grant {
    challenge: String,
    client_id: String,
}

#[derive(Default)]
struct State {
    next: usize,
    registrations: usize,
    codes: HashMap<String, Grant>,
    access: HashMap<String, Instant>,
    /// Refresh token → the client it was issued to.
    refresh: HashMap<String, String>,
    /// Dynamically registered client → its secret, if it got one.
    registered: HashMap<String, Option<String>>,
    authorize_queries: Vec<String>,
    token_forms: Vec<HashMap<String, String>>,
    /// Every form posted to the revocation endpoint.
    revocations: Vec<HashMap<String, String>>,
    grants: usize,
    refreshes: usize,
    rejected: usize,
}

/// Where the protected-resource metadata is served.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Metadata {
    /// At the well-known paths.
    WellKnown,
    /// Only at `/resource-metadata/<path>`, which only the challenge names.
    ChallengeOnly,
}

pub struct MockAuth {
    registration: bool,
    cimd: bool,
    /// The metadata names a revocation endpoint.
    revocation: bool,
    /// Registration hands out a client secret, which the token endpoint
    /// then requires.
    registration_secret: bool,
    metadata: Metadata,
    /// The authorization server the metadata names instead of this one.
    foreign_server: Option<String>,
    server_scopes: Vec<String>,
    resource_scopes: Vec<String>,
    challenge_scope: Option<String>,
    /// `POST /sse` is left to the MCP server unchecked, so only the `GET`
    /// of the event stream challenges.
    post_without_challenge: bool,
    /// Without a token, `/mcp` refuses only `tools/call`.
    open_listing: bool,
    /// The pre-registered client the server accepts besides registered ones.
    client: Option<(String, String)>,
    expires_in: u64,
    deny: Option<&'static str>,
    refresh_fails: bool,
    state: Mutex<State>,
    /// (held, requests waiting): while held, the token endpoint waits.
    gate: Mutex<(bool, usize)>,
    released: Condvar,
}

impl Default for MockAuth {
    fn default() -> Self {
        Self::new()
    }
}

impl MockAuth {
    pub fn new() -> Self {
        Self {
            registration: true,
            cimd: false,
            revocation: true,
            registration_secret: false,
            metadata: Metadata::WellKnown,
            foreign_server: None,
            server_scopes: Vec::new(),
            resource_scopes: Vec::new(),
            challenge_scope: None,
            post_without_challenge: false,
            open_listing: false,
            client: None,
            expires_in: 3600,
            deny: None,
            refresh_fails: false,
            state: Mutex::new(State::default()),
            gate: Mutex::new((false, 0)),
            released: Condvar::new(),
        }
    }

    /// The metadata names no revocation endpoint.
    pub fn without_revocation(mut self) -> Self {
        self.revocation = false;
        self
    }

    #[cfg(feature = "desktop-cimd")]
    pub fn metadata_client(mut self) -> Self {
        self.cimd = true;
        self
    }

    /// The metadata advertises no registration endpoint.
    pub fn without_registration(mut self) -> Self {
        self.registration = false;
        self
    }

    /// Registered clients get a secret and must send it.
    pub fn registration_secret(mut self) -> Self {
        self.registration_secret = true;
        self
    }

    /// Serve the resource metadata only where the challenge points.
    pub fn challenge_only_metadata(mut self) -> Self {
        self.metadata = Metadata::ChallengeOnly;
        self
    }

    /// The resource metadata names `issuer` as its authorization server,
    /// and this server serves no authorization-server metadata.
    pub fn foreign_server(mut self, issuer: &str) -> Self {
        self.foreign_server = Some(issuer.into());
        self
    }

    /// `scopes_supported` of the authorization server.
    pub fn server_scopes(mut self, scopes: &[&str]) -> Self {
        self.server_scopes = scopes.iter().map(|s| s.to_string()).collect();
        self
    }

    /// `scopes_supported` of the resource metadata.
    pub fn resource_scopes(mut self, scopes: &[&str]) -> Self {
        self.resource_scopes = scopes.iter().map(|s| s.to_string()).collect();
        self
    }

    /// The `scope` of the `WWW-Authenticate` challenge.
    pub fn challenge_scope(mut self, scope: &str) -> Self {
        self.challenge_scope = Some(scope.into());
        self
    }

    pub fn post_without_challenge(mut self) -> Self {
        self.post_without_challenge = true;
        self
    }

    pub fn open_listing(mut self) -> Self {
        self.open_listing = true;
        self
    }

    /// Hold every token request until [`Self::release_tokens`].
    pub fn hold_tokens(&self) {
        self.gate.lock().unwrap().0 = true;
    }

    pub fn release_tokens(&self) {
        self.gate.lock().unwrap().0 = false;
        self.released.notify_all();
    }

    /// Token requests waiting at the gate.
    pub fn held(&self) -> usize {
        self.gate.lock().unwrap().1
    }

    /// Accept client `id`, which must send `secret`.
    pub fn client(mut self, id: &str, secret: &str) -> Self {
        self.client = Some((id.into(), secret.into()));
        self
    }

    pub fn expires_in(mut self, seconds: u64) -> Self {
        self.expires_in = seconds;
        self
    }

    /// The user refuses on the authorization page.
    pub fn denying(self) -> Self {
        self.denying_with("access_denied")
    }

    /// The authorization page redirects back with OAuth error `code`.
    pub fn denying_with(mut self, code: &'static str) -> Self {
        self.deny = Some(code);
        self
    }

    /// Every refresh gets `invalid_grant`.
    pub fn refresh_fails(mut self) -> Self {
        self.refresh_fails = true;
        self
    }

    /// Forget every access token: the next MCP request gets a 401.
    pub fn revoke_tokens(&self) {
        self.state.lock().unwrap().access.clear();
    }

    pub fn registrations(&self) -> usize {
        self.state.lock().unwrap().registrations
    }

    /// Every form posted to the revocation endpoint.
    pub fn revocations(&self) -> Vec<HashMap<String, String>> {
        self.state.lock().unwrap().revocations.clone()
    }

    /// Codes exchanged for tokens.
    pub fn grants(&self) -> usize {
        self.state.lock().unwrap().grants
    }

    pub fn refreshes(&self) -> usize {
        self.state.lock().unwrap().refreshes
    }

    /// MCP requests answered 401.
    pub fn rejected(&self) -> usize {
        self.state.lock().unwrap().rejected
    }

    /// The query string of every authorization page opened.
    pub fn authorize_queries(&self) -> Vec<String> {
        self.state.lock().unwrap().authorize_queries.clone()
    }

    /// Every form posted to the token endpoint, with Basic credentials
    /// added as `client_id` and `client_secret`.
    pub fn token_forms(&self) -> Vec<HashMap<String, String>> {
        self.state.lock().unwrap().token_forms.clone()
    }

    /// Answer `method path` when it belongs to the authorization server or
    /// is an MCP request without a valid token; `None` lets the MCP server
    /// answer.
    pub fn route(
        &self,
        method: &str,
        path: &str,
        headers: &HashMap<String, String>,
        body: &[u8],
    ) -> Option<Answer> {
        let origin = format!("http://{}", headers.get("host")?);
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let prefix = self.metadata_prefix();
        if method == "GET"
            && let Some(resource) = route.strip_prefix(prefix)
            && matches!(resource, "" | "/mcp" | "/sse")
        {
            return Some(self.resource_metadata(&origin, resource));
        }
        Some(match (method, route) {
            ("GET", "/.well-known/oauth-authorization-server") if self.foreign_server.is_none() => {
                let mut metadata = json!({
                    "issuer": origin,
                    "authorization_endpoint": format!("{origin}/authorize"),
                    "token_endpoint": format!("{origin}/token"),
                    "response_types_supported": ["code"],
                    "code_challenge_methods_supported": ["S256"],
                    "token_endpoint_auth_methods_supported": ["client_secret_post", "none"],
                });
                if self.cimd {
                    metadata["client_id_metadata_document_supported"] = json!(true);
                }
                if self.registration {
                    metadata["registration_endpoint"] = json!(format!("{origin}/register"));
                }
                if self.revocation {
                    metadata["revocation_endpoint"] = json!(format!("{origin}/revoke"));
                }
                if !self.server_scopes.is_empty() {
                    metadata["scopes_supported"] = json!(self.server_scopes);
                }
                Answer::json("200 OK", metadata)
            }
            ("GET", well_known) if well_known.starts_with("/.well-known/") => {
                Answer::status("404 Not Found")
            }
            ("POST", "/register") if self.registration => self.register(body),
            ("GET", "/authorize") => self.authorize(query),
            ("POST", "/token") => self.token(headers, body),
            ("POST", "/revoke") if self.revocation => self.revoke(body),
            (_, "/mcp")
                if self.open_listing
                    && !headers.contains_key("authorization")
                    && !String::from_utf8_lossy(body).contains("tools/call") =>
            {
                return None;
            }
            (_, "/mcp") => self.check_bearer(headers, &origin, "/mcp")?,
            ("POST", "/sse") if self.post_without_challenge => return None,
            (_, "/sse" | "/messages") => self.check_bearer(headers, &origin, "/sse")?,
            _ => return None,
        })
    }

    fn metadata_prefix(&self) -> &'static str {
        match self.metadata {
            Metadata::WellKnown => "/.well-known/oauth-protected-resource",
            Metadata::ChallengeOnly => "/resource-metadata",
        }
    }

    /// The protected-resource metadata of `{origin}{path}` (`/mcp` when
    /// `path` is empty).
    fn resource_metadata(&self, origin: &str, path: &str) -> Answer {
        let path = if path.is_empty() { "/mcp" } else { path };
        let server = self
            .foreign_server
            .clone()
            .unwrap_or_else(|| origin.to_owned());
        let mut metadata = json!({
            "resource": format!("{origin}{path}"),
            "authorization_servers": [server],
        });
        if !self.resource_scopes.is_empty() {
            metadata["scopes_supported"] = json!(self.resource_scopes);
        }
        Answer::json("200 OK", metadata)
    }

    fn register(&self, body: &[u8]) -> Answer {
        let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let mut state = self.state.lock().unwrap();
        state.registrations += 1;
        state.next += 1;
        let client_id = format!("dyn-{}", state.next);
        let secret = self
            .registration_secret
            .then(|| format!("dyn-secret-{}", state.next));
        state.registered.insert(client_id.clone(), secret.clone());
        let mut answer = json!({"client_id": client_id, "redirect_uris": request["redirect_uris"]});
        if let Some(secret) = secret {
            answer["client_secret"] = json!(secret);
        }
        Answer::json("201 Created", answer)
    }

    fn authorize(&self, query: &str) -> Answer {
        let params = form(query);
        let mut state = self.state.lock().unwrap();
        state.authorize_queries.push(query.to_owned());
        let redirect = params.get("redirect_uri").cloned().unwrap_or_default();
        let csrf = params.get("state").cloned().unwrap_or_default();
        let location = if let Some(code) = self.deny {
            format!("{redirect}?error={code}&state={csrf}")
        } else {
            state.next += 1;
            let code = format!("code-{}", state.next);
            state.codes.insert(
                code.clone(),
                Grant {
                    challenge: params.get("code_challenge").cloned().unwrap_or_default(),
                    client_id: params.get("client_id").cloned().unwrap_or_default(),
                },
            );
            format!("{redirect}?code={code}&state={csrf}")
        };
        Answer {
            status: "302 Found",
            headers: vec![("Location", location)],
            body: String::new(),
        }
    }

    /// RFC 7009: forget the token and answer 200 whether it was known.
    fn revoke(&self, body: &[u8]) -> Answer {
        let params = form(&String::from_utf8_lossy(body));
        let mut state = self.state.lock().unwrap();
        if let Some(token) = params.get("token") {
            state.access.remove(token);
            state.refresh.remove(token);
        }
        state.revocations.push(params);
        Answer::status("200 OK")
    }

    fn token(&self, headers: &HashMap<String, String>, body: &[u8]) -> Answer {
        let mut params = form(&String::from_utf8_lossy(body));
        if let Some((id, secret)) = basic(headers) {
            params.insert("client_id".into(), id);
            params.insert("client_secret".into(), secret);
        }
        self.wait_at_gate();
        let mut state = self.state.lock().unwrap();
        state.token_forms.push(params.clone());
        let invalid_grant = || Answer::json("400 Bad Request", json!({"error": "invalid_grant"}));
        match params.get("grant_type").map(String::as_str) {
            Some("authorization_code") => {
                let code = params.get("code").cloned().unwrap_or_default();
                let Some(grant) = state.codes.remove(&code) else {
                    return invalid_grant();
                };
                let verifier = params.get("code_verifier").cloned().unwrap_or_default();
                let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
                if challenge != grant.challenge
                    || !self.client_ok(&state, &grant.client_id, &params)
                {
                    return invalid_grant();
                }
                state.grants += 1;
                self.issue(&mut state, grant.client_id)
            }
            Some("refresh_token") => {
                let token = params.get("refresh_token").cloned().unwrap_or_default();
                let Some(client_id) = state.refresh.get(&token).cloned() else {
                    return invalid_grant();
                };
                if self.refresh_fails || !self.client_ok(&state, &client_id, &params) {
                    return invalid_grant();
                }
                state.refresh.remove(&token);
                state.refreshes += 1;
                self.issue(&mut state, client_id)
            }
            _ => invalid_grant(),
        }
    }

    fn wait_at_gate(&self) {
        let mut gate = self.gate.lock().unwrap();
        if !gate.0 {
            return;
        }
        gate.1 += 1;
        while gate.0 {
            gate = self.released.wait(gate).unwrap();
        }
        gate.1 -= 1;
    }

    fn client_ok(&self, state: &State, client_id: &str, params: &HashMap<String, String>) -> bool {
        if self.cimd && client_id == "https://helmcode.com/oauth/desktop.json" {
            return !params.contains_key("client_secret");
        }
        match &self.client {
            Some((id, secret)) if id == client_id => params.get("client_secret") == Some(secret),
            _ => state
                .registered
                .get(client_id)
                .is_some_and(|secret| params.get("client_secret") == secret.as_ref()),
        }
    }

    fn issue(&self, state: &mut State, client_id: String) -> Answer {
        state.next += 1;
        let access = format!("access-{}", state.next);
        let refresh = format!("refresh-{}", state.next);
        state.access.insert(
            access.clone(),
            Instant::now() + Duration::from_secs(self.expires_in),
        );
        state.refresh.insert(refresh.clone(), client_id);
        Answer::json(
            "200 OK",
            json!({
                "access_token": access,
                "token_type": "Bearer",
                "expires_in": self.expires_in,
                "refresh_token": refresh,
            }),
        )
    }

    fn check_bearer(
        &self,
        headers: &HashMap<String, String>,
        origin: &str,
        resource: &str,
    ) -> Option<Answer> {
        let mut state = self.state.lock().unwrap();
        let token = headers
            .get("authorization")
            .and_then(|value| value.strip_prefix("Bearer "));
        if token
            .and_then(|token| state.access.get(token))
            .is_some_and(|expiry| *expiry > Instant::now())
        {
            return None;
        }
        state.rejected += 1;
        let prefix = self.metadata_prefix();
        let mut challenge = format!("Bearer resource_metadata=\"{origin}{prefix}{resource}\"");
        if let Some(scope) = &self.challenge_scope {
            challenge.push_str(&format!(", scope=\"{scope}\""));
        }
        Some(Answer {
            status: "401 Unauthorized",
            headers: vec![("WWW-Authenticate", challenge)],
            body: String::new(),
        })
    }
}

/// Decode `a=1&b=2`.
fn form(encoded: &str) -> HashMap<String, String> {
    reqwest::Url::parse(&format!("http://form.test/?{encoded}"))
        .map(|url| url.query_pairs().into_owned().collect())
        .unwrap_or_default()
}

fn basic(headers: &HashMap<String, String>) -> Option<(String, String)> {
    let encoded = headers.get("authorization")?.strip_prefix("Basic ")?;
    let decoded = String::from_utf8(STANDARD.decode(encoded).ok()?).ok()?;
    let (id, secret) = decoded.split_once(':')?;
    let decode = |value: &str| form(&format!("v={value}")).remove("v").unwrap_or_default();
    Some((decode(id), decode(secret)))
}

/// What the fake browser does with an authorization page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    /// Open it, let the server redirect, and load the redirect.
    Redirects,
    /// Open nothing: the user never finishes.
    Nothing,
}

#[derive(Clone)]
pub struct FakeBrowser {
    follow: Arc<Mutex<Follow>>,
    opened: Arc<Mutex<Vec<String>>>,
    pages: Arc<Mutex<Vec<String>>>,
}

impl FakeBrowser {
    pub fn new(follow: Follow) -> Self {
        Self {
            follow: Arc::new(Mutex::new(follow)),
            opened: Arc::default(),
            pages: Arc::default(),
        }
    }

    pub fn set_follow(&self, follow: Follow) {
        *self.follow.lock().unwrap() = follow;
    }

    pub fn browser(&self, timeout: Duration) -> Browser {
        let this = self.clone();
        Browser::new(
            move |url| {
                this.opened.lock().unwrap().push(url.to_owned());
                if *this.follow.lock().unwrap() == Follow::Redirects {
                    let (url, pages) = (url.to_owned(), Arc::clone(&this.pages));
                    thread::spawn(move || {
                        let (_, location) = get(&url);
                        if let Some(location) = location {
                            let (body, _) = get(&location);
                            pages.lock().unwrap().push(body);
                        }
                    });
                }
                Ok(())
            },
            timeout,
        )
    }

    /// Every authorization page opened.
    pub fn opened(&self) -> Vec<String> {
        self.opened.lock().unwrap().clone()
    }

    /// Every page the redirect URI answered with.
    pub fn pages(&self) -> Vec<String> {
        self.pages.lock().unwrap().clone()
    }
}

/// A plain `GET` on loopback: the body and the `Location` header.
fn get(url: &str) -> (String, Option<String>) {
    let url = reqwest::Url::parse(url).unwrap();
    let mut stream = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
    let target = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let host = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap());
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    let location = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("location")
            .then(|| value.trim().to_owned())
    });
    (body.to_owned(), location)
}
