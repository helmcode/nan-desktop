//! One MCP session to a connector: the current protocol (`server/discover`)
//! first, then the `initialize` handshake over Streamable HTTP, then the
//! legacy HTTP+SSE transport, and a failure classified into what the card
//! shows.

use std::collections::HashMap;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use rmcp::model::{
    ClientCapabilities, ClientConfig, ElicitRequestParams, ElicitResult, ElicitationAction,
    ElicitationCapability, ErrorCode, ErrorData, FormElicitationCapability, Implementation,
    ProtocolVersion, SubscriptionFilter, Tool, UrlElicitationCapability,
};
use rmcp::service::{
    ClientCacheConfig, ClientInitializeError, ClientLifecycleMode, ClientServiceExt,
    NotificationContext, Peer, RequestContext, RoleClient, RunningService, ServiceError,
};
use rmcp::transport::auth::AuthError;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClient, StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
    StreamableHttpError,
};
use rmcp::{ClientHandler, ServiceExt};
use tokio::sync::mpsc;

use super::confirm::{Asked, Calls};
use super::language::{Language, Localized};
use super::legacy_sse::{LegacyFailure, LegacySseError, LegacySseTransport};
use super::model::{AuthKind, FailReason, ToolInfo};
use super::oauth::Login;
use super::secrets::Credentials;

/// Longest a whole connect (both transports and the handshake) may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Longest the `server/discover` attempt may take before `initialize`.
const DISCOVER_TIMEOUT: Duration = Duration::from_secs(5);
/// Wait before subscribing again after a subscription ended.
const RESUBSCRIBE_AFTER: Duration = Duration::from_secs(60);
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

/// What the app announces: the MCP Apps extension, and that it can show the
/// user forms and pages (elicitation). The version is the one for
/// `initialize`; `server/discover` names its own.
fn client_info() -> ClientConfig {
    let mut capabilities = ClientCapabilities::default();
    capabilities.extensions = Some(super::apps::capabilities());
    capabilities.elicitation = Some(
        ElicitationCapability::new()
            .with_form(FormElicitationCapability::new())
            .with_url(UrlElicitationCapability::new()),
    );
    ClientConfig::new(
        capabilities,
        Implementation::new("helmcode-desktop", env!("CARGO_PKG_VERSION")),
    )
    .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
}

/// Receives server notifications; a tool list change is forwarded to the
/// supervisor so it can list the tools again. What the server asks the user
/// with a request of its own goes to the call that is running.
#[derive(Clone)]
pub struct ConnectorHandler {
    changed: mpsc::UnboundedSender<()>,
    calls: Calls,
}

impl ConnectorHandler {
    fn new(changed: mpsc::UnboundedSender<()>) -> Self {
        Self {
            changed,
            calls: Calls::default(),
        }
    }

    /// The calls running on this session.
    pub fn calls(&self) -> &Calls {
        &self.calls
    }
}

impl ClientHandler for ConnectorHandler {
    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        let _ = self.changed.send(());
    }

    async fn create_elicitation(
        &self,
        request: ElicitRequestParams,
        context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        let asked = tokio::select! {
            asked = self.calls.ask(request) => asked,
            () = context.ct.cancelled() => Asked::Unanswered,
        };
        match asked {
            Asked::Answered(result) => Ok(result),
            Asked::Unanswered | Asked::Unaudited => {
                Ok(ElicitResult::new(ElicitationAction::Cancel))
            }
            Asked::Unsupported => Err(ErrorData::invalid_params(
                "this client cannot show that request to the user",
                None,
            )),
        }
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
    /// Sent on every request, as it is at that moment.
    pub language: Language,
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
    if let (None, Some(token)) = (&authorized, &target.credentials.bearer) {
        config = config.auth_header(token.clone());
    }
    let serve = async |lifecycle| {
        let language = target.language.clone();
        let handler = ConnectorHandler::new(changed.clone());
        match &authorized {
            Some(client) => {
                let client = Localized {
                    client: client.clone(),
                    language,
                };
                serve_http(client, config.clone(), handler, lifecycle).await
            }
            None => {
                let client = Localized {
                    client: http.clone(),
                    language,
                };
                serve_http(client, config.clone(), handler, lifecycle).await
            }
        }
    };
    // Whatever goes wrong here, `initialize` decides: it reaches the servers
    // that answer an unknown method in their own way, and its failure is
    // the one shown.
    let discover = ClientLifecycleMode::Discover {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
    };
    let discovered = tokio::time::timeout(DISCOVER_TIMEOUT, serve(discover)).await;
    if let Ok(Ok(session)) = discovered {
        // The tool list is asked for only when it may have changed, so an
        // answer kept from before would be the wrong one.
        let uncached = ClientCacheConfig::disabled();
        session.peer().set_response_cache_config(uncached).await;
        return Ok(session);
    }
    let error = match serve(ClientLifecycleMode::Initialize).await {
        Ok(session) => return Ok(session),
        Err(error) => error,
    };
    match classify_init(&error, target.auth) {
        Next::Done(error) => Err(error),
        Next::TryLegacy => {
            let headers = legacy_headers(&target.credentials)?;
            let language = target.language.clone();
            let connected =
                LegacySseTransport::connect(http, &target.url, headers, language, authorized);
            let transport = connected.await.map_err(|e| from_legacy(&e, target.auth))?;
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

async fn serve_http<C: StreamableHttpClient + Sync>(
    client: Localized<C>,
    config: StreamableHttpClientTransportConfig,
    handler: ConnectorHandler,
    lifecycle: ClientLifecycleMode,
) -> Result<Session, Box<ClientInitializeError>> {
    let transport = StreamableHttpClientTransport::with_client(client, config);
    let served = handler.serve_with_lifecycle(transport, lifecycle).await;
    served.map_err(Box::new)
}

/// Forward tool list changes to `changed` for as long as it is polled. A
/// server with the current protocol sends them only to a subscription; the
/// others reach [`ConnectorHandler`]. Changes made between two
/// subscriptions are not announced, so each new one counts as a change.
pub async fn follow_tool_changes(peer: &Peer<RoleClient>, changed: &mpsc::UnboundedSender<()>) {
    let announced = peer.peer_info().is_some_and(|info| {
        !info.protocol_version.has_initialize()
            && info
                .capabilities
                .tools
                .as_ref()
                .is_some_and(|tools| tools.list_changed == Some(true))
    });
    let mut resumed = false;
    if !announced {
        return std::future::pending().await;
    }
    loop {
        let filter = SubscriptionFilter::builder().tools_list_changed().build();
        match peer.listen(filter).await {
            Ok(mut subscription) => {
                if resumed {
                    let _ = changed.send(());
                }
                while let Ok(Some(_)) = subscription.next().await {
                    let _ = changed.send(());
                }
            }
            // The server refuses subscriptions.
            Err(ServiceError::McpError(_)) => return std::future::pending().await,
            Err(_) => {}
        }
        resumed = true;
        tokio::time::sleep(RESUBSCRIBE_AFTER).await;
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
            language: Language::default(),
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

    #[test]
    fn the_current_protocol_is_used_when_the_server_speaks_it() {
        let config = MockConfig::new(MockMode::Streamable).tools(&["search"]);
        let server = MockServer::start(config.modern());
        let target = target(&server.url, AuthKind::None, Credentials::default());
        assert_eq!(run(tool_names(&target)), Ok(vec!["search".to_string()]));
        assert_eq!(server.received("initialize"), 0);
        // Every request says the app can show the user forms and pages.
        let params = server.params_of("tools/list");
        let meta = &params[0]["_meta"];
        assert_eq!(
            meta["io.modelcontextprotocol/protocolVersion"],
            "2026-07-28"
        );
        let capabilities = &meta["io.modelcontextprotocol/clientCapabilities"];
        assert!(capabilities["elicitation"]["form"].is_object());
        assert!(capabilities["elicitation"]["url"].is_object());
        assert!(capabilities["extensions"].is_object());
    }

    #[test]
    fn a_server_that_only_knows_initialize_is_told_the_same() {
        let server = MockServer::start(MockConfig::new(MockMode::Streamable));
        let target = target(&server.url, AuthKind::None, Credentials::default());
        assert!(run(tool_names(&target)).is_ok());
        assert_eq!(server.received("server/discover"), 1);
        assert_eq!(server.received("initialize"), 1);
        let elicitation = &server.client_capabilities()["elicitation"];
        assert!(elicitation["form"].is_object() && elicitation["url"].is_object());
    }

    /// The `Accept-Language` of every request of a session that lists its
    /// tools once in Spanish and once in English.
    fn languages_sent(server: &MockServer, url: &str, credentials: Credentials) -> Vec<String> {
        run(async {
            let (tx, _rx) = mpsc::unbounded_channel();
            let target = target(url, AuthKind::Headers, credentials);
            target.language.set("es");
            let session = connect(&http_client().unwrap(), &target, tx).await.unwrap();
            list_tools(session.peer(), target.auth).await.unwrap();
            target.language.set("en");
            list_tools(session.peer(), target.auth).await.unwrap();
            let _ = session.cancel().await;
        });
        server.header_values("accept-language")
    }

    #[test]
    fn the_language_goes_on_every_request_and_follows_a_change() {
        for (config, legacy) in [
            (MockConfig::new(MockMode::Streamable).modern(), false),
            (MockConfig::new(MockMode::Streamable), false),
            (MockConfig::new(MockMode::LegacySse), true),
        ] {
            let server = MockServer::start(config);
            let url = if legacy {
                server.sse_url()
            } else {
                server.url.clone()
            };
            let sent = languages_sent(&server, &url, Credentials::default());
            assert_eq!(sent.first().map(String::as_str), Some("es"));
            assert!(sent.iter().any(|language| language == "en"), "{sent:?}");
        }
    }

    #[test]
    fn a_language_the_user_gave_the_connector_wins() {
        for mode in [MockMode::Streamable, MockMode::LegacySse] {
            let legacy = matches!(mode, MockMode::LegacySse);
            let server = MockServer::start(MockConfig::new(mode));
            let url = if legacy {
                server.sse_url()
            } else {
                server.url.clone()
            };
            let own = Credentials {
                bearer: None,
                headers: vec![("Accept-Language".into(), "fr".into())],
            };
            let sent = languages_sent(&server, &url, own);
            assert!(!sent.is_empty() && sent.iter().all(|language| language == "fr"));
        }
    }

    #[test]
    fn no_language_is_sent_before_it_is_known() {
        let server = MockServer::start(MockConfig::new(MockMode::Streamable));
        let target = target(&server.url, AuthKind::None, Credentials::default());
        run(tool_names(&target)).unwrap();
        assert!(server.header_values("accept-language").is_empty());
    }

    #[test]
    fn a_current_session_asks_for_the_tool_list_every_time() {
        let server = MockServer::start(MockConfig::new(MockMode::Streamable).modern());
        run(async {
            let (tx, _rx) = mpsc::unbounded_channel();
            let target = target(&server.url, AuthKind::None, Credentials::default());
            let session = connect(&http_client().unwrap(), &target, tx).await.unwrap();
            for _ in 0..2 {
                list_tools(session.peer(), AuthKind::None).await.unwrap();
            }
            let _ = session.cancel().await;
        });
        assert_eq!(server.lists(), 2);
    }
}
