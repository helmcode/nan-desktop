//! The app side of the native host transport (SPEC §4.1, D03): ONE local
//! IPC server in the running app. The relay process Chrome launches
//! connects to it, proves it may talk to the app with the token, and from
//! then on carries framed protocol messages both ways.
//!
//! - The token is new on every launch; the relay injects it into `hello`
//!   (D02), the extension never reads it.
//! - A missing or wrong token closes the connection without an answer; an
//!   incompatible protocol version is answered with
//!   `welcome{error: "incompatible"}` and remembered for
//!   `extension_status`.
//! - One extension at a time: a new authenticated connection replaces the
//!   previous one (SPEC §7, "the most recent wins"). "Most recent" is the
//!   order in which connections pass the token check, so a slow account
//!   lookup can never bring back an older connection.
//!
//! Nothing here logs message contents or the token.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::{Either, select};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;

use super::ExtensionStatus;
use super::framing::{self, MAX_FRAME};
use super::protocol::{self, Body, Message, Update, WelcomeError};

/// Present once an extension has completed a handshake on this machine.
pub const SEEN_FILE: &str = "extension-seen";
/// The relay has this long to send `hello` after connecting.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// A session with no message for this long is closed (the extension pings
/// every 20 s).
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// The signed-in account `welcome` describes (both `None` when signed out).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    /// `"nan"` or `"helmcode"`.
    pub realm: Option<String>,
    pub label: Option<String>,
}

type AccountFn = Arc<dyn Fn() -> Account + Send + Sync>;

/// State shared by the IPC server and the `extension_status` command.
pub struct Hub {
    token: String,
    app_version: String,
    seen_marker: Option<PathBuf>,
    account: AccountFn,
    inner: Mutex<HubInner>,
}

#[derive(Default)]
struct HubInner {
    /// Order of authentication: the last number handed out.
    next_conn: u64,
    /// The newest connection that ever became active.
    newest_active: u64,
    active: Option<Active>,
    incompatible: Option<(String, Update)>,
    seen: bool,
}

struct Active {
    conn: u64,
    ext_version: String,
    /// Dropped to close this session (superseded by a newer one).
    _stop: oneshot::Sender<()>,
}

impl Hub {
    /// A hub accepting `token`. `seen_marker` persists "an extension has
    /// connected before" (absent: kept in memory only).
    pub fn new(
        token: String,
        app_version: String,
        seen_marker: Option<PathBuf>,
        account: AccountFn,
    ) -> Self {
        let seen = seen_marker.as_deref().is_some_and(Path::exists);
        Self {
            token,
            app_version,
            seen_marker,
            account,
            inner: Mutex::new(HubInner {
                seen,
                ..HubInner::default()
            }),
        }
    }

    /// A hub that accepts nothing (no app data dir): status stays
    /// `not_installed`.
    pub fn disabled(app_version: String) -> Self {
        Self::new(String::new(), app_version, None, Arc::new(Account::default))
    }

    pub fn status(&self) -> ExtensionStatus {
        let inner = self.lock();
        if let Some(active) = &inner.active {
            ExtensionStatus::Connected {
                ext_version: active.ext_version.clone(),
            }
        } else if let Some((ext_version, update)) = &inner.incompatible {
            ExtensionStatus::Incompatible {
                ext_version: ext_version.clone(),
                update: *update,
            }
        } else if inner.seen {
            ExtensionStatus::Disconnected
        } else {
            ExtensionStatus::NotInstalled
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A connection passed the token check: its place in the "most recent
    /// wins" order.
    fn authenticated(&self) -> u64 {
        let mut inner = self.lock();
        inner.next_conn += 1;
        inner.next_conn
    }

    /// Make authenticated connection `conn` the active session; the
    /// previous session (if any) is told to stop. `None` when a connection
    /// authenticated after this one is already active: this one lost.
    fn activate(&self, conn: u64, ext_version: String) -> Option<oneshot::Receiver<()>> {
        let mut inner = self.lock();
        if conn <= inner.newest_active {
            return None;
        }
        let (stop, stopped) = oneshot::channel();
        inner.newest_active = conn;
        inner.active = Some(Active {
            conn,
            ext_version,
            _stop: stop,
        });
        inner.incompatible = None;
        if !inner.seen {
            inner.seen = true;
            if let Some(marker) = &self.seen_marker {
                // Best effort: without it the status only reads
                // `not_installed` instead of `disconnected` after a restart.
                let _ = crate::skills::write_atomic(marker, b"1\n");
            }
        }
        Some(stopped)
    }

    /// Session `conn` ended (unless a newer one already replaced it).
    fn deactivate(&self, conn: u64) {
        let mut inner = self.lock();
        if inner.active.as_ref().is_some_and(|a| a.conn == conn) {
            inner.active = None;
        }
    }

    fn mark_incompatible(&self, ext_version: String, update: Update) {
        let mut inner = self.lock();
        inner.incompatible = Some((ext_version, update));
        inner.seen = true;
    }

    async fn account(&self) -> Account {
        // The account lookup reads profiles.json and probes the vault:
        // keep it off the async workers.
        let account = Arc::clone(&self.account);
        tauri::async_runtime::spawn_blocking(move || account())
            .await
            .unwrap_or_default()
    }
}

/// A new IPC token: hex of 32 bytes from the OS CSPRNG.
pub fn new_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|err| std::io::Error::other(err.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Constant-time token comparison; an empty expected token matches
/// nothing.
pub fn token_matches(expected: &str, given: &str) -> bool {
    !expected.is_empty()
        && expected.len() == given.len()
        && expected
            .bytes()
            .zip(given.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

/// What to do with the first message of a connection.
#[derive(Debug, PartialEq, Eq)]
pub enum HelloCheck {
    /// Not a `hello`, or no valid token: close without answering.
    Reject,
    /// Valid token, unsupported protocol version.
    Incompatible {
        ext_version: String,
        update: Update,
    },
    Accept {
        ext_version: String,
    },
}

/// Check a connection's first payload. The token is checked first, so an
/// unauthenticated peer learns nothing (not even the version policy).
pub fn check_hello(expected_token: &str, payload: &[u8]) -> HelloCheck {
    let Ok(value) = serde_json::from_slice::<Value>(payload) else {
        return HelloCheck::Reject;
    };
    if value.get("type").and_then(Value::as_str) != Some("hello") {
        return HelloCheck::Reject;
    }
    let token = value.get("token").and_then(Value::as_str).unwrap_or("");
    if !token_matches(expected_token, token) {
        return HelloCheck::Reject;
    }
    let ext_version = value
        .get("ext_version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(peer) = value
        .get("v")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
    else {
        return HelloCheck::Reject;
    };
    if let Err(update) = protocol::compatibility(peer) {
        return HelloCheck::Incompatible {
            ext_version,
            update,
        };
    }
    match protocol::decode(payload) {
        Ok(Message {
            body: Body::Hello { .. },
            ..
        }) => HelloCheck::Accept { ext_version },
        _ => HelloCheck::Reject,
    }
}

/// The direct answer to a session message, if any. `tool_result` and
/// `event` have no consumer until F2.
fn respond(body: Body) -> Option<Message> {
    match body {
        Body::Ping { id } => Some(Message::new(Body::Pong { id })),
        _ => None,
    }
}

async fn send<W: AsyncWrite + Unpin>(writer: &mut W, message: &Message) -> std::io::Result<()> {
    framing::write_payload(writer, &protocol::encode(message), MAX_FRAME).await
}

/// Serve one connection until it closes, idles out or is superseded.
pub async fn serve<S: AsyncRead + AsyncWrite + Unpin>(hub: Arc<Hub>, stream: S) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let hello =
        match tokio::time::timeout(HELLO_TIMEOUT, framing::read_payload(&mut reader, MAX_FRAME))
            .await
        {
            Ok(Ok(Some(payload))) => payload,
            _ => return,
        };
    let ext_version = match check_hello(&hub.token, &hello) {
        HelloCheck::Reject => return,
        HelloCheck::Incompatible {
            ext_version,
            update,
        } => {
            hub.mark_incompatible(ext_version, update);
            let _ = send(
                &mut writer,
                &Message::welcome_error(WelcomeError::Incompatible),
            )
            .await;
            return;
        }
        HelloCheck::Accept { ext_version } => ext_version,
    };
    // Ordered now, before the (slow) account lookup.
    let conn = hub.authenticated();
    let account = hub.account().await;
    // Active (and the previous session told to stop) before the welcome
    // goes out, so `extension_status` never lags the extension's view.
    let Some(mut stopped) = hub.activate(conn, ext_version) else {
        // A newer connection is already active: close without a session.
        return;
    };
    let welcome = Message::new(Body::Welcome {
        app_version: Some(hub.app_version.clone()),
        realm: account.realm,
        account_label: account.label,
        error: None,
    });
    if send(&mut writer, &welcome).await.is_err() {
        hub.deactivate(conn);
        return;
    }
    let mut chunks = protocol::Reassembler::default();
    loop {
        let read = Box::pin(tokio::time::timeout(
            IDLE_TIMEOUT,
            framing::read_payload(&mut reader, MAX_FRAME),
        ));
        let payload = match select(read, &mut stopped).await {
            Either::Left((Ok(Ok(Some(payload))), _)) => payload,
            // End of stream, I/O error, idle timeout or superseded.
            _ => break,
        };
        // Unknown types (a newer extension) are ignored, not fatal.
        let Ok(message) = protocol::decode(&payload) else {
            continue;
        };
        let body = match message.body {
            Body::Chunk {
                id,
                seq,
                last,
                data,
            } => match chunks.push(&id, seq, last, &data) {
                Ok(None) => continue,
                Ok(Some(whole)) => match protocol::decode(&whole) {
                    Ok(inner) if !matches!(inner.body, Body::Chunk { .. }) => inner.body,
                    _ => continue,
                },
                Err(_) => break,
            },
            body => body,
        };
        if let Some(answer) = respond(body)
            && send(&mut writer, &answer).await.is_err()
        {
            break;
        }
    }
    hub.deactivate(conn);
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::DuplexStream;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    fn hub(seen_marker: Option<PathBuf>) -> Arc<Hub> {
        Arc::new(Hub::new(
            TOKEN.into(),
            "0.2.16".into(),
            seen_marker,
            Arc::new(|| Account {
                realm: Some("nan".into()),
                label: Some("member@example.com".into()),
            }),
        ))
    }

    fn hello(v: u32, token: Option<&str>) -> Vec<u8> {
        let mut value =
            json!({"v": v, "type": "hello", "ext_version": "0.1.0", "browser": "chrome"});
        if let Some(token) = token {
            value["token"] = json!(token);
        }
        serde_json::to_vec(&value).unwrap()
    }

    /// Start serving one connection; the test drives the other end.
    fn connect(hub: &Arc<Hub>) -> DuplexStream {
        let (client, server) = tokio::io::duplex(64 * 1024);
        tauri::async_runtime::spawn(serve(Arc::clone(hub), server));
        client
    }

    async fn send_raw(client: &mut DuplexStream, payload: &[u8]) {
        framing::write_payload(client, payload, MAX_FRAME)
            .await
            .unwrap();
    }

    async fn recv(client: &mut DuplexStream) -> Option<Value> {
        framing::read_payload(client, MAX_FRAME)
            .await
            .ok()
            .flatten()
            .map(|p| serde_json::from_slice(&p).unwrap())
    }

    async fn wait_for(hub: &Hub, want: impl Fn(&ExtensionStatus) -> bool) -> ExtensionStatus {
        for _ in 0..200 {
            let status = hub.status();
            if want(&status) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        hub.status()
    }

    #[test]
    fn tokens_compare_exactly_and_an_empty_expected_token_matches_nothing() {
        assert!(token_matches(TOKEN, TOKEN));
        assert!(!token_matches(TOKEN, &TOKEN[1..]));
        assert!(!token_matches(TOKEN, &TOKEN.replace('0', "1")));
        assert!(!token_matches("", ""));
    }

    #[test]
    fn new_tokens_are_64_hex_chars_and_differ() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn hello_without_the_right_token_is_rejected_before_the_version() {
        assert_eq!(check_hello(TOKEN, &hello(1, None)), HelloCheck::Reject);
        assert_eq!(
            check_hello(TOKEN, &hello(1, Some("stale"))),
            HelloCheck::Reject
        );
        // Even an incompatible version learns nothing without the token.
        assert_eq!(
            check_hello(TOKEN, &hello(99, Some("stale"))),
            HelloCheck::Reject
        );
        assert_eq!(check_hello(TOKEN, b"garbage"), HelloCheck::Reject);
        let ping = serde_json::to_vec(&json!({"v": 1, "type": "ping", "token": TOKEN})).unwrap();
        assert_eq!(check_hello(TOKEN, &ping), HelloCheck::Reject);
    }

    #[test]
    fn hello_with_the_token_is_accepted_or_flagged_incompatible() {
        assert_eq!(
            check_hello(TOKEN, &hello(1, Some(TOKEN))),
            HelloCheck::Accept {
                ext_version: "0.1.0".into()
            }
        );
        assert_eq!(
            check_hello(TOKEN, &hello(protocol::VERSION + 1, Some(TOKEN))),
            HelloCheck::Incompatible {
                ext_version: "0.1.0".into(),
                update: Update::App
            }
        );
    }

    #[test]
    fn a_connection_without_the_token_gets_no_answer_and_no_session() {
        let hub = hub(None);
        block_on(async {
            for token in [None, Some("wrong"), Some("a-previous-launch-token")] {
                let mut client = connect(&hub);
                send_raw(&mut client, &hello(1, token)).await;
                assert_eq!(recv(&mut client).await, None, "closed silently");
            }
        });
        assert_eq!(hub.status(), ExtensionStatus::NotInstalled);
    }

    #[test]
    fn the_right_token_gets_a_welcome_with_the_account_and_connects() {
        let hub = hub(None);
        block_on(async {
            let mut client = connect(&hub);
            send_raw(&mut client, &hello(1, Some(TOKEN))).await;
            assert_eq!(
                recv(&mut client).await,
                Some(json!({
                    "v": 1, "type": "welcome", "app_version": "0.2.16",
                    "realm": "nan", "account_label": "member@example.com"
                }))
            );
            let status = wait_for(&hub, |s| matches!(s, ExtensionStatus::Connected { .. })).await;
            assert_eq!(
                status,
                ExtensionStatus::Connected {
                    ext_version: "0.1.0".into()
                }
            );
            // Ping/pong keepalive, unknown types ignored.
            send_raw(&mut client, br#"{"v":1,"type":"from_the_future"}"#).await;
            send_raw(&mut client, br#"{"v":1,"type":"ping","id":"k1"}"#).await;
            assert_eq!(
                recv(&mut client).await,
                Some(json!({"v": 1, "type": "pong", "id": "k1"}))
            );
            drop(client);
            let status = wait_for(&hub, |s| *s == ExtensionStatus::Disconnected).await;
            assert_eq!(status, ExtensionStatus::Disconnected);
        });
    }

    #[test]
    fn an_incompatible_extension_is_told_so_and_reported() {
        let hub = hub(None);
        block_on(async {
            let mut client = connect(&hub);
            send_raw(&mut client, &hello(protocol::VERSION + 1, Some(TOKEN))).await;
            assert_eq!(
                recv(&mut client).await,
                Some(json!({"v": 1, "type": "welcome", "error": "incompatible"}))
            );
            assert_eq!(recv(&mut client).await, None, "then closed");
        });
        assert_eq!(
            hub.status(),
            ExtensionStatus::Incompatible {
                ext_version: "0.1.0".into(),
                update: Update::App
            }
        );
    }

    #[test]
    fn the_most_recent_connection_wins() {
        let hub = hub(None);
        block_on(async {
            let mut first = connect(&hub);
            send_raw(&mut first, &hello(1, Some(TOKEN))).await;
            recv(&mut first).await.unwrap();
            let mut second = connect(&hub);
            send_raw(&mut second, &hello(1, Some(TOKEN))).await;
            recv(&mut second).await.unwrap();
            // The first session is closed by the server...
            assert_eq!(recv(&mut first).await, None);
            // ...and its end does not disconnect the second one.
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(matches!(hub.status(), ExtensionStatus::Connected { .. }));
            send_raw(&mut second, br#"{"v":1,"type":"ping"}"#).await;
            assert_eq!(
                recv(&mut second).await,
                Some(json!({"v": 1, "type": "pong"}))
            );
        });
    }

    #[test]
    fn a_late_account_lookup_cannot_bring_back_an_older_connection() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // The first connection's account lookup is held until the second
        // connection has been welcomed: the lookups finish in the reverse
        // order of authentication.
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(Some(held));
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let hub = Arc::new(Hub::new(
            TOKEN.into(),
            "0.2.16".into(),
            None,
            Arc::new(move || {
                if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                    let first = held.lock().unwrap().take();
                    if let Some(first) = first {
                        let _ = first.recv();
                    }
                }
                Account::default()
            }),
        ));
        block_on(async {
            let mut first = connect(&hub);
            send_raw(&mut first, &hello(1, Some(TOKEN))).await;
            for _ in 0..200 {
                if calls.load(Ordering::SeqCst) == 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(calls.load(Ordering::SeqCst), 1, "first lookup is held");
            let mut second = connect(&hub);
            let hello_second = json!({"v": 1, "type": "hello", "ext_version": "0.2.0",
                                      "browser": "chrome", "token": TOKEN});
            send_raw(&mut second, &serde_json::to_vec(&hello_second).unwrap()).await;
            assert_eq!(recv(&mut second).await.unwrap()["type"], "welcome");
            release.send(()).unwrap();
            // The older connection is closed without a session...
            assert_eq!(recv(&mut first).await, None);
            // ...and the newer one stays the active session.
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(
                hub.status(),
                ExtensionStatus::Connected {
                    ext_version: "0.2.0".into()
                }
            );
            send_raw(&mut second, br#"{"v":1,"type":"ping"}"#).await;
            assert_eq!(
                recv(&mut second).await,
                Some(json!({"v": 1, "type": "pong"}))
            );
        });
    }

    #[test]
    fn a_chunked_message_is_reassembled_before_it_is_handled() {
        let hub = hub(None);
        block_on(async {
            let mut client = connect(&hub);
            send_raw(&mut client, &hello(1, Some(TOKEN))).await;
            recv(&mut client).await.unwrap();
            let ping = br#"{"v":1,"type":"ping","id":"big"}"#;
            let (a, b) = ping.split_at(10);
            send_raw(&mut client, &protocol::chunk_payload("c1", 0, false, a)).await;
            send_raw(&mut client, &protocol::chunk_payload("c1", 1, true, b)).await;
            assert_eq!(
                recv(&mut client).await,
                Some(json!({"v": 1, "type": "pong", "id": "big"}))
            );
            // An out-of-order chunk closes the session.
            send_raw(&mut client, &protocol::chunk_payload("c2", 3, true, a)).await;
            assert_eq!(recv(&mut client).await, None);
        });
    }

    #[test]
    fn the_seen_marker_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join(SEEN_FILE);
        let first = hub(Some(marker.clone()));
        assert_eq!(first.status(), ExtensionStatus::NotInstalled);
        block_on(async {
            let mut client = connect(&first);
            send_raw(&mut client, &hello(1, Some(TOKEN))).await;
            recv(&mut client).await.unwrap();
        });
        assert!(marker.exists());
        assert_eq!(hub(Some(marker)).status(), ExtensionStatus::Disconnected);
    }

    #[test]
    fn a_disabled_hub_accepts_no_one() {
        let hub = Arc::new(Hub::disabled("0.2.16".into()));
        block_on(async {
            let mut client = connect(&hub);
            send_raw(&mut client, &hello(1, Some(""))).await;
            assert_eq!(recv(&mut client).await, None);
        });
        assert_eq!(hub.status(), ExtensionStatus::NotInstalled);
    }
}
