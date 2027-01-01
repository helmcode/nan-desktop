//! The legacy MCP HTTP+SSE transport (protocol 2024-11-05): a long-lived
//! `GET` event stream that first names a POST endpoint, then carries the
//! server's messages. rmcp has no client for it, so this is a small
//! `Transport` of our own. The endpoint must be on the connector's own
//! origin: credentials never go anywhere else. An authorized connector
//! sends its current OAuth access token on every request, through rmcp's
//! `AuthClient`, which refreshes it as the streamable transport does.

use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap};
use reqwest::{RequestBuilder, Response, StatusCode, Url};
use rmcp::service::{RoleClient, RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;
use rmcp::transport::auth::{AuthClient, AuthError};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::language::Language;

/// How long the server has to announce its POST endpoint.
const ENDPOINT_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest single event accepted from the stream.
const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
/// Server messages buffered before the reader waits.
const INCOMING_CAPACITY: usize = 64;

/// The kind of failure, which the client maps onto a card status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyFailure {
    Unreachable,
    Unauthorized,
    NotMcp,
}

#[derive(Debug)]
pub struct LegacySseError {
    kind: LegacyFailure,
    detail: String,
}

impl LegacySseError {
    fn new(kind: LegacyFailure, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    pub fn kind(&self) -> LegacyFailure {
        self.kind
    }
}

impl std::fmt::Display for LegacySseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "legacy SSE transport: {}", self.detail)
    }
}

impl std::error::Error for LegacySseError {}

/// Map a non-success status onto a failure kind.
fn status_failure(status: StatusCode) -> LegacySseError {
    let kind = if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        LegacyFailure::Unauthorized
    } else if status.is_server_error() {
        LegacyFailure::Unreachable
    } else {
        LegacyFailure::NotMcp
    };
    LegacySseError::new(kind, format!("HTTP {status}"))
}

pub struct LegacySseTransport {
    http: reqwest::Client,
    endpoint: Url,
    headers: HeaderMap,
    language: Language,
    oauth: Option<AuthClient<reqwest::Client>>,
    incoming: mpsc::Receiver<RxJsonRpcMessage<RoleClient>>,
    reader: JoinHandle<()>,
}

impl LegacySseTransport {
    /// Open the event stream at `url` and wait for the endpoint event.
    /// `headers` (credentials included), `language` and the access token of `oauth`
    /// go on every request.
    pub async fn connect(
        http: &reqwest::Client,
        url: &str,
        headers: HeaderMap,
        language: Language,
        oauth: Option<AuthClient<reqwest::Client>>,
    ) -> Result<Self, LegacySseError> {
        let base =
            Url::parse(url).map_err(|_| LegacySseError::new(LegacyFailure::NotMcp, "URL"))?;
        let request = http
            .get(base.clone())
            .headers(language.in_headers(headers.clone()))
            .header(ACCEPT, "text/event-stream");
        let response = send_authorized(request, oauth.clone()).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_failure(status));
        }
        let is_event_stream = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim_start().starts_with("text/event-stream"));
        if !is_event_stream {
            return Err(LegacySseError::new(
                LegacyFailure::NotMcp,
                "not an event stream",
            ));
        }

        let (incoming_tx, incoming) = mpsc::channel(INCOMING_CAPACITY);
        let (endpoint_tx, endpoint_rx) = oneshot::channel();
        let reader = tokio::spawn(read_events(response, endpoint_tx, incoming_tx));
        let endpoint = match tokio::time::timeout(ENDPOINT_TIMEOUT, endpoint_rx).await {
            Ok(Ok(endpoint)) => endpoint,
            _ => {
                reader.abort();
                return Err(LegacySseError::new(
                    LegacyFailure::NotMcp,
                    "no endpoint event",
                ));
            }
        };
        let endpoint = match base.join(endpoint.trim()) {
            Ok(endpoint) if endpoint.origin() == base.origin() => endpoint,
            _ => {
                reader.abort();
                return Err(LegacySseError::new(
                    LegacyFailure::NotMcp,
                    "endpoint outside the server's origin",
                ));
            }
        };
        Ok(Self {
            http: http.clone(),
            endpoint,
            headers,
            language,
            oauth,
            incoming,
            reader,
        })
    }
}

impl Drop for LegacySseTransport {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Transport<RoleClient> for LegacySseTransport {
    type Error = LegacySseError;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        let request = self
            .http
            .post(self.endpoint.clone())
            .headers(self.language.in_headers(self.headers.clone()))
            .json(&item);
        let oauth = self.oauth.clone();
        async move {
            let response = send_authorized(request, oauth).await?;
            let status = response.status();
            if status.is_success() {
                Ok(())
            } else {
                Err(status_failure(status))
            }
        }
    }

    fn receive(&mut self) -> impl Future<Output = Option<RxJsonRpcMessage<RoleClient>>> + Send {
        self.incoming.recv()
    }

    fn close(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.reader.abort();
        std::future::ready(Ok(()))
    }
}

/// Send `request` with the current access token of `oauth`, if any. A 401
/// to a request that carried a token refreshes it once and sends the
/// request again; a refresh the server refuses leaves the 401, which asks
/// for authorization.
async fn send_authorized(
    request: RequestBuilder,
    oauth: Option<AuthClient<reqwest::Client>>,
) -> Result<Response, LegacySseError> {
    let Some(oauth) = oauth else {
        return request.send().await.map_err(unreachable);
    };
    let retry = request.try_clone();
    let token = access_token(&oauth).await?;
    let response = with_token(request, token.as_deref())
        .send()
        .await
        .map_err(unreachable)?;
    let (Some(sent), Some(retry)) = (token, retry) else {
        return Ok(response);
    };
    if response.status() != StatusCode::UNAUTHORIZED {
        return Ok(response);
    }
    let refreshed = oauth.auth_manager.lock().await.refresh_token().await;
    match refreshed {
        Ok(_) => {}
        Err(AuthError::AuthorizationRequired | AuthError::TokenRefreshRejected(_)) => {
            return Ok(response);
        }
        Err(error) => return Err(unreachable(error)),
    }
    match access_token(&oauth).await? {
        Some(fresh) if fresh != sent => with_token(retry, Some(&fresh))
            .send()
            .await
            .map_err(unreachable),
        _ => Ok(response),
    }
}

/// The access token to send, refreshed first when it is about to expire.
/// `None` when there is none to send: the server then asks for
/// authorization.
async fn access_token(
    oauth: &AuthClient<reqwest::Client>,
) -> Result<Option<String>, LegacySseError> {
    match oauth.get_access_token().await {
        Ok(token) => Ok(Some(token)),
        Err(AuthError::AuthorizationRequired | AuthError::TokenRefreshRejected(_)) => Ok(None),
        Err(error) => Err(unreachable(error)),
    }
}

fn with_token(request: RequestBuilder, token: Option<&str>) -> RequestBuilder {
    match token {
        Some(token) => request.bearer_auth(token),
        None => request,
    }
}

fn unreachable(error: impl std::fmt::Display) -> LegacySseError {
    LegacySseError::new(LegacyFailure::Unreachable, error.to_string())
}

/// Forward the stream: the first `endpoint` event to `endpoint`, every
/// `message` event (parsed) to `incoming`.
async fn read_events(
    response: reqwest::Response,
    endpoint: oneshot::Sender<String>,
    incoming: mpsc::Sender<RxJsonRpcMessage<RoleClient>>,
) {
    let mut endpoint = Some(endpoint);
    let mut parser = EventParser::default();
    let mut stream = response.bytes_stream();
    while let Some(Ok(chunk)) = stream.next().await {
        let Some(events) = parser.push(&chunk) else {
            return;
        };
        for event in events {
            match event.name.as_deref() {
                Some("endpoint") => {
                    if let Some(sender) = endpoint.take() {
                        let _ = sender.send(event.data);
                    }
                }
                None | Some("") | Some("message") => {
                    let Ok(message) = serde_json::from_str(&event.data) else {
                        continue;
                    };
                    if incoming.send(message).await.is_err() {
                        return;
                    }
                }
                Some(_) => {}
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Event {
    name: Option<String>,
    data: String,
}

/// A line-based `text/event-stream` parser that keeps event names.
#[derive(Default)]
struct EventParser {
    buffer: Vec<u8>,
    name: Option<String>,
    data: Vec<String>,
    size: usize,
}

impl EventParser {
    /// Feed bytes; returns the events they complete, or `None` once an
    /// event grows past `MAX_EVENT_BYTES`.
    fn push(&mut self, chunk: &[u8]) -> Option<Vec<Event>> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
            let raw: Vec<u8> = self.buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if self.name.is_some() || !self.data.is_empty() {
                    events.push(Event {
                        name: self.name.take(),
                        data: std::mem::take(&mut self.data).join("\n"),
                    });
                }
                self.size = 0;
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = match line.split_once(':') {
                Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
                None => (line, ""),
            };
            match field {
                "event" => self.name = Some(value.to_owned()),
                "data" => {
                    self.size += value.len();
                    self.data.push(value.to_owned());
                }
                _ => {}
            }
        }
        if self.buffer.len() > MAX_EVENT_BYTES || self.size > MAX_EVENT_BYTES {
            return None;
        }
        Some(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parser_keeps_event_names_across_chunks() {
        let mut parser = EventParser::default();
        assert_eq!(parser.push(b"event: endpoint\r\nda").unwrap(), vec![]);
        let events = parser
            .push(b"ta: /messages?s=1\r\n\r\n: comment\ndata: {\"a\":1}\n\n")
            .unwrap();
        assert_eq!(
            events,
            vec![
                Event {
                    name: Some("endpoint".into()),
                    data: "/messages?s=1".into()
                },
                Event {
                    name: None,
                    data: "{\"a\":1}".into()
                },
            ]
        );
    }

    #[test]
    fn multi_line_data_is_joined() {
        let mut parser = EventParser::default();
        let events = parser
            .push(b"event: message\ndata: a\ndata: b\n\n")
            .unwrap();
        assert_eq!(events[0].data, "a\nb");
    }

    #[test]
    fn an_oversized_event_stops_the_parser() {
        let mut parser = EventParser::default();
        let big = vec![b'x'; MAX_EVENT_BYTES + 1];
        assert!(parser.push(&big).is_none());
    }

    #[test]
    fn statuses_map_to_failure_kinds() {
        assert_eq!(
            status_failure(StatusCode::UNAUTHORIZED).kind(),
            LegacyFailure::Unauthorized
        );
        assert_eq!(
            status_failure(StatusCode::FORBIDDEN).kind(),
            LegacyFailure::Unauthorized
        );
        assert_eq!(
            status_failure(StatusCode::BAD_GATEWAY).kind(),
            LegacyFailure::Unreachable
        );
        assert_eq!(
            status_failure(StatusCode::NOT_FOUND).kind(),
            LegacyFailure::NotMcp
        );
    }
}
