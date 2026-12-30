//! One MCP session to a connector: Streamable HTTP first, the legacy
//! HTTP+SSE transport when the server does not speak it, and a failure
//! classified into what the card shows.

use std::collections::HashMap;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use rmcp::model::{
    ClientCapabilities, ClientConfig, ErrorCode, Implementation, ProtocolVersion, Tool,
};
use rmcp::service::{
    ClientInitializeError, NotificationContext, Peer, RoleClient, RunningService, ServiceError,
};
use rmcp::transport::auth::AuthError;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig, StreamableHttpError,
};
use rmcp::{ClientHandler, ServiceExt};
use tokio::sync::mpsc;

use super::legacy_sse::{LegacyFailure, LegacySseError, LegacySseTransport};
use super::model::{AuthKind, FailReason, ToolInfo};
use super::oauth::Login;
use super::secrets::Credentials;

/// Longest a whole connect (both transports and the handshake) may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Redirects followed within the connector's own origin.
const MAX_REDIRECTS: usize = 5;

/// A live MCP session.
pub type Session = RunningService<RoleClient, ConnectorHandler>;

/// The HTTP client every connector uses. Redirects are followed only within
/// the same origin, so credentials never reach another server. There is no
/// fallback client: without this one, nothing connects.
pub fn http_client() -> Result<reqwest::Client, String> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        let same_origin = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() == attempt.url().origin());
        if same_origin && attempt.previous().len() <= MAX_REDIRECTS {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .redirect(policy)
        .build()
        .map_err(|e| e.to_string())
}

/// What the app announces in `initialize`: the MCP Apps extension, and
/// the version pinned to the newest one that still has the `initialize`
/// handshake.
fn client_info() -> ClientConfig {
    let mut capabilities = ClientCapabilities::default();
    capabilities.extensions = Some(super::apps::capabilities());
    ClientConfig::new(
        capabilities,
        Implementation::new("helmcode-desktop", env!("CARGO_PKG_VERSION")),
    )
    .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
}

/// Receives server notifications; a tool list change is forwarded to the
/// supervisor so it can list the tools again.
#[derive(Clone)]
pub struct ConnectorHandler {
    changed: mpsc::UnboundedSender<()>,
}

impl ConnectorHandler {
    pub fn new(changed: mpsc::UnboundedSender<()>) -> Self {
        Self { changed }
    }
}

impl ClientHandler for ConnectorHandler {
    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        let _ = self.changed.send(());
    }

    fn get_info(&self) -> ClientConfig {
        client_info()
    }
}

/// Where and how to connect.
#[derive(Debug)]
pub struct Target {
    pub url: String,
    pub auth: AuthKind,
    pub credentials: Credentials,
    /// The stored OAuth authorization of an automatic connector.
    pub oauth: Option<Login>,
    /// Without a stored authorization, ask for one instead of connecting:
    /// some servers list their tools to anyone and refuse every call.
    pub must_authorize: bool,
}

/// Why a connect did not produce a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectError {
    /// The server asked for authorization (a 401 with `WWW-Authenticate`)
    /// and the connector has no credentials of its own.
    NeedsAuthorization,
    Failed(FailReason),
}

impl From<&Tool> for ToolInfo {
    fn from(tool: &Tool) -> Self {
        Self {
            name: tool.name.to_string(),
            title: tool.title.clone(),
            description: tool.description.as_ref().map(|d| d.to_string()),
        }
    }
}

/// Open a session to `target`. `changed` receives a message on every
/// `notifications/tools/list_changed`.
pub async fn connect(
    http: &reqwest::Client,
    target: &Target,
    changed: mpsc::UnboundedSender<()>,
) -> Result<Session, ConnectError> {
    match tokio::time::timeout(CONNECT_TIMEOUT, connect_inner(http, target, changed)).await {
        Ok(result) => result,
        Err(_) => Err(ConnectError::Failed(FailReason::Unreachable)),
    }
}

async fn connect_inner(
    http: &reqwest::Client,
    target: &Target,
    changed: mpsc::UnboundedSender<()>,
) -> Result<Session, ConnectError> {
    let custom = custom_headers(&target.credentials)?;
    let mut config =
        StreamableHttpClientTransportConfig::with_uri(target.url.as_str()).custom_headers(custom);
    let authorized = match &target.oauth {
        Some(login) => login
            .client(http, &target.url)
            .await
            .map_err(|e| ConnectError::Failed(login_failure(&e)))?,
        None => None,
    };
    if target.must_authorize && authorized.is_none() {
        return Err(ConnectError::NeedsAuthorization);
    }
    let handler = ConnectorHandler::new(changed.clone());
    let served = match &authorized {
        Some(client) => {
            let transport = StreamableHttpClientTransport::with_client(client.clone(), config);
            handler.serve(transport).await
        }
        None => {
            if let Some(token) = &target.credentials.bearer {
                config = config.auth_header(token.clone());
            }
            let transport = StreamableHttpClientTransport::with_client(http.clone(), config);
            handler.serve(transport).await
        }
    };
    let error = match served {
        Ok(session) => return Ok(session),
        Err(error) => error,
    };
    match classify_init(&error, target.auth) {
        Next::Done(error) => Err(error),
        Next::TryLegacy => {
            let headers = legacy_headers(&target.credentials)?;
            let transport = LegacySseTransport::connect(http, &target.url, headers, authorized)
                .await
                .map_err(|e| from_legacy(&e, target.auth))?;
            ConnectorHandler::new(changed)
                .serve(transport)
                .await
                .map_err(|e| match classify_init(&e, target.auth) {
                    Next::Done(error) => error,
                    Next::TryLegacy => ConnectError::Failed(FailReason::NotMcp),
                })
        }
    }
}

/// List the tools of a session, all pages. A server without the tools
/// capability, or one that does not know `tools/list`, has no tools.
pub async fn list_tools(
    peer: &Peer<RoleClient>,
    auth: AuthKind,
) -> Result<Vec<Tool>, ConnectError> {
    let has_tools = peer
        .peer_info()
        .is_none_or(|info| info.capabilities.tools.is_some());
    if !has_tools {
        return Ok(Vec::new());
    }
    match peer.list_all_tools().await {
        Ok(tools) => Ok(tools),
        Err(error) => classify_list(&error, auth),
    }
}

/// A failed `tools/list`: authorization as in `connect`, a lost transport
/// as unreachable, a JSON-RPC error from the server as a retryable failure,
/// and only a malformed answer as "not an MCP server".
fn classify_list(error: &ServiceError, auth: AuthKind) -> Result<Vec<Tool>, ConnectError> {
    if error.auth_challenge().is_some() || error.is_authorization_required() {
        return Err(challenged(auth));
    }
    match error {
        ServiceError::McpError(error) if error.code == ErrorCode::METHOD_NOT_FOUND => {
            Ok(Vec::new())
        }
        ServiceError::McpError(_) => Err(ConnectError::Failed(FailReason::Other)),
        ServiceError::TransportSend(error) => {
            Err(match classify_transport(error.error.as_ref(), auth) {
                Next::Done(error) => error,
                Next::TryLegacy => ConnectError::Failed(FailReason::Unreachable),
            })
        }
        ServiceError::TransportClosed
        | ServiceError::Timeout { .. }
        | ServiceError::Cancelled { .. } => Err(ConnectError::Failed(FailReason::Unreachable)),
        _ => Err(ConnectError::Failed(FailReason::NotMcp)),
    }
}

fn custom_headers(
    credentials: &Credentials,
) -> Result<HashMap<HeaderName, HeaderValue>, ConnectError> {
    let mut map = HashMap::new();
    for (name, value) in &credentials.headers {
        let (name, value) = header_pair(name, value)?;
        map.insert(name, value);
    }
    Ok(map)
}

fn legacy_headers(credentials: &Credentials) -> Result<HeaderMap, ConnectError> {
    let mut map: HeaderMap = custom_headers(credentials)?.into_iter().collect();
    if let Some(token) = &credentials.bearer {
        let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| ConnectError::Failed(FailReason::Other))?;
        value.set_sensitive(true);
        map.insert(AUTHORIZATION, value);
    }
    Ok(map)
}

/// Why the stored authorization could not be used: the vault, or the
/// network during discovery.
fn login_failure(error: &AuthError) -> FailReason {
    match error {
        AuthError::CredentialStoreError(_) => FailReason::Other,
        _ => FailReason::Unreachable,
    }
}

fn header_pair(name: &str, value: &str) -> Result<(HeaderName, HeaderValue), ConnectError> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| ConnectError::Failed(FailReason::Other))?;
    let mut value =
        HeaderValue::from_str(value).map_err(|_| ConnectError::Failed(FailReason::Other))?;
    value.set_sensitive(true);
    Ok((name, value))
}

/// What to do after a failed Streamable HTTP attempt.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Done(ConnectError),
    /// The server may speak the legacy HTTP+SSE transport instead.
    TryLegacy,
}

/// A 401/403, with or without a challenge, means OAuth for a connector
/// without credentials, and rejected credentials for one that sent some.
fn challenged(auth: AuthKind) -> ConnectError {
    match auth {
        AuthKind::Automatic | AuthKind::None => ConnectError::NeedsAuthorization,
        AuthKind::Bearer | AuthKind::Headers => {
            ConnectError::Failed(FailReason::CredentialsRejected)
        }
    }
}

fn classify_init(error: &ClientInitializeError, auth: AuthKind) -> Next {
    if error.auth_challenge().is_some() || error.is_authorization_required() {
        return Next::Done(challenged(auth));
    }
    match error {
        ClientInitializeError::TransportError { error, .. } => {
            classify_transport(error.error.as_ref(), auth)
        }
        ClientInitializeError::Cancelled => {
            Next::Done(ConnectError::Failed(FailReason::Unreachable))
        }
        _ => Next::TryLegacy,
    }
}

/// Walk the error chain for something we recognise.
fn classify_transport(error: &(dyn std::error::Error + 'static), auth: AuthKind) -> Next {
    let mut current = Some(error);
    while let Some(error) = current {
        if let Some(http) = error.downcast_ref::<StreamableHttpError<reqwest::Error>>() {
            return classify_http(http, auth);
        }
        if let Some(legacy) = error.downcast_ref::<LegacySseError>() {
            return Next::Done(from_legacy(legacy, auth));
        }
        if error.downcast_ref::<reqwest::Error>().is_some()
            || error.downcast_ref::<std::io::Error>().is_some()
        {
            return Next::Done(ConnectError::Failed(FailReason::Unreachable));
        }
        current = error.source();
    }
    Next::TryLegacy
}

fn classify_http(error: &StreamableHttpError<reqwest::Error>, auth: AuthKind) -> Next {
    match error {
        StreamableHttpError::AuthRequired(_) | StreamableHttpError::InsufficientScope(_) => {
            Next::Done(challenged(auth))
        }
        StreamableHttpError::Auth(
            AuthError::AuthorizationRequired | AuthError::TokenRefreshRejected(_),
        ) => Next::Done(challenged(auth)),
        StreamableHttpError::Auth(_) => Next::Done(ConnectError::Failed(FailReason::Unreachable)),
        StreamableHttpError::Client(_)
        | StreamableHttpError::Io(_)
        | StreamableHttpError::HttpStatus(_)
        | StreamableHttpError::TokioJoinError(_) => {
            Next::Done(ConnectError::Failed(FailReason::Unreachable))
        }
        StreamableHttpError::UnexpectedServerResponse(text) => match status_of(text) {
            Some(401 | 403) => Next::Done(challenged(auth)),
            Some(status) if status >= 500 => {
                Next::Done(ConnectError::Failed(FailReason::Unreachable))
            }
            _ => Next::TryLegacy,
        },
        _ => Next::TryLegacy,
    }
}

/// The status code of rmcp's `"HTTP 404 Not Found: <body>"` message.
fn status_of(text: &str) -> Option<u16> {
    text.strip_prefix("HTTP ")?.get(..3)?.parse().ok()
}

fn from_legacy(error: &LegacySseError, auth: AuthKind) -> ConnectError {
    match error.kind() {
        LegacyFailure::Unreachable => ConnectError::Failed(FailReason::Unreachable),
        LegacyFailure::Unauthorized => challenged(auth),
        LegacyFailure::NotMcp => ConnectError::Failed(FailReason::NotMcp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::test_support::{MockConfig, MockMode, MockServer, run};

    fn target(url: &str, auth: AuthKind, credentials: Credentials) -> Target {
        Target {
            url: url.into(),
            auth,
            credentials,
            oauth: None,
            must_authorize: false,
        }
    }

    async fn tool_names(target: &Target) -> Result<Vec<String>, ConnectError> {
        let (tx, _rx) = mpsc::unbounded_channel();
        let session = connect(&http_client().unwrap(), target, tx).await?;
        let tools = list_tools(session.peer(), target.auth).await;
        let _ = session.cancel().await;
        Ok(tools?.iter().map(|t| t.name.to_string()).collect())
    }

    #[test]
    fn status_codes_are_read_from_rmcp_messages() {
        assert_eq!(status_of("HTTP 404 Not Found: nope"), Some(404));
        assert_eq!(status_of("invalid www-authenticate header value"), None);
    }

    #[test]
    fn streamable_http_lists_the_tools() {
        let server =
            MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["search", "fetch"]));
        let names = run(tool_names(&target(
            &server.url,
            AuthKind::None,
            Credentials::default(),
        )));
        assert_eq!(names, Ok(vec!["search".to_string(), "fetch".to_string()]));
    }

    #[test]
    fn the_bearer_token_and_custom_headers_reach_the_server() {
        let server = MockServer::start(
            MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
        );
        let creds = Credentials {
            bearer: Some("tok".into()),
            headers: Vec::new(),
        };
        assert!(run(tool_names(&target(&server.url, AuthKind::Bearer, creds))).is_ok());

        let server =
            MockServer::start(MockConfig::new(MockMode::Streamable).require("x-api-key", "k1"));
        let creds = Credentials {
            bearer: None,
            headers: vec![("x-api-key".into(), "k1".into())],
        };
        assert!(run(tool_names(&target(&server.url, AuthKind::Headers, creds))).is_ok());
    }

    #[test]
    fn a_wrong_token_is_rejected_credentials() {
        let server = MockServer::start(
            MockConfig::new(MockMode::Streamable).require("authorization", "Bearer right"),
        );
        let creds = Credentials {
            bearer: Some("wrong".into()),
            headers: Vec::new(),
        };
        assert_eq!(
            run(tool_names(&target(&server.url, AuthKind::Bearer, creds))),
            Err(ConnectError::Failed(FailReason::CredentialsRejected))
        );
    }

    #[test]
    fn a_challenge_means_authorization_for_automatic_and_rejection_for_bearer() {
        let server = MockServer::start(MockConfig::new(MockMode::Challenge));
        assert_eq!(
            run(tool_names(&target(
                &server.url,
                AuthKind::Automatic,
                Credentials::default()
            ))),
            Err(ConnectError::NeedsAuthorization)
        );
        let creds = Credentials {
            bearer: Some("tok".into()),
            headers: Vec::new(),
        };
        assert_eq!(
            run(tool_names(&target(&server.url, AuthKind::Bearer, creds))),
            Err(ConnectError::Failed(FailReason::CredentialsRejected))
        );
    }

    #[test]
    fn a_401_without_a_challenge_depends_on_the_credentials_sent() {
        let server = MockServer::start(
            MockConfig::new(MockMode::Streamable).require("authorization", "Bearer right"),
        );
        assert_eq!(
            run(tool_names(&target(
                &server.url,
                AuthKind::Automatic,
                Credentials::default()
            ))),
            Err(ConnectError::NeedsAuthorization)
        );
    }

    #[test]
    fn a_401_on_tools_list_is_classified_like_one_on_connect() {
        for challenge in [true, false] {
            let server = MockServer::start(
                MockConfig::new(MockMode::Streamable).lists_unauthorized(challenge),
            );
            assert_eq!(
                run(tool_names(&target(
                    &server.url,
                    AuthKind::Automatic,
                    Credentials::default()
                ))),
                Err(ConnectError::NeedsAuthorization),
                "challenge: {challenge}"
            );
            let creds = Credentials {
                bearer: Some("tok".into()),
                headers: Vec::new(),
            };
            assert_eq!(
                run(tool_names(&target(&server.url, AuthKind::Bearer, creds))),
                Err(ConnectError::Failed(FailReason::CredentialsRejected)),
                "challenge: {challenge}"
            );
        }
        let failing = MockServer::start(MockConfig::new(MockMode::Streamable).tools_list_fails());
        assert_eq!(
            run(tool_names(&target(
                &failing.url,
                AuthKind::None,
                Credentials::default()
            ))),
            Err(ConnectError::Failed(FailReason::Other))
        );
    }

    #[test]
    fn a_server_without_the_tools_capability_has_no_tools() {
        let server = MockServer::start(MockConfig::new(MockMode::Streamable).no_tools_capability());
        assert_eq!(
            run(tool_names(&target(
                &server.url,
                AuthKind::None,
                Credentials::default()
            ))),
            Ok(Vec::new())
        );
        assert_eq!(server.lists(), 0);
    }

    #[test]
    fn an_unknown_tools_list_method_means_no_tools() {
        let server =
            MockServer::start(MockConfig::new(MockMode::Streamable).tools_list_not_found());
        assert_eq!(
            run(tool_names(&target(
                &server.url,
                AuthKind::None,
                Credentials::default()
            ))),
            Ok(Vec::new())
        );
    }

    #[test]
    fn a_server_that_drops_during_tools_list_is_unreachable() {
        let server = MockServer::start(MockConfig::new(MockMode::Streamable));
        let result = run(async {
            let (tx, _rx) = mpsc::unbounded_channel();
            let target = target(&server.url, AuthKind::None, Credentials::default());
            let session = connect(&http_client().unwrap(), &target, tx).await?;
            server.set_down(true);
            let listed = list_tools(session.peer(), AuthKind::None).await;
            let _ = session.cancel().await;
            listed.map(|tools| tools.len())
        });
        assert_eq!(result, Err(ConnectError::Failed(FailReason::Unreachable)));
    }

    #[test]
    fn a_web_page_is_not_an_mcp_server() {
        let server = MockServer::start(MockConfig::new(MockMode::NotFound));
        assert_eq!(
            run(tool_names(&target(
                &server.url,
                AuthKind::None,
                Credentials::default()
            ))),
            Err(ConnectError::Failed(FailReason::NotMcp))
        );
    }

    #[test]
    fn a_closed_port_is_unreachable() {
        let server = MockServer::start(MockConfig::new(MockMode::Streamable));
        server.set_down(true);
        let url = server.url.clone();
        assert_eq!(
            run(tool_names(&target(
                &url,
                AuthKind::None,
                Credentials::default()
            ))),
            Err(ConnectError::Failed(FailReason::Unreachable))
        );
    }

    #[test]
    fn a_legacy_sse_server_is_reached_through_the_fallback() {
        let server = MockServer::start(
            MockConfig::new(MockMode::LegacySse)
                .tools(&["legacy_tool"])
                .require("authorization", "Bearer tok"),
        );
        let creds = Credentials {
            bearer: Some("tok".into()),
            headers: Vec::new(),
        };
        assert_eq!(
            run(tool_names(&target(
                &server.sse_url(),
                AuthKind::Bearer,
                creds
            ))),
            Ok(vec!["legacy_tool".to_string()])
        );
    }

    #[test]
    fn a_legacy_endpoint_on_another_origin_is_refused() {
        let server = MockServer::start(
            MockConfig::new(MockMode::LegacySse).endpoint("http://evil.invalid/messages"),
        );
        assert_eq!(
            run(tool_names(&target(
                &server.sse_url(),
                AuthKind::None,
                Credentials::default()
            ))),
            Err(ConnectError::Failed(FailReason::NotMcp))
        );
        assert_eq!(server.posts_to("/messages"), 0);
    }
}
