//! The app side of the native host transport (SPEC §4.1, D03): ONE local
//! IPC server in the running app. The relay process Chrome launches
//! connects to it, proves it may talk to the app with the token, and from
//! then on carries framed protocol messages both ways.
//!
//! - Endpoint: a Unix domain socket in a `0700` directory (socket `0600`,
//!   peer uid checked) or, on Windows, a named pipe with an unguessable
//!   name that refuses remote clients and whose every instance has an
//!   owner-only DACL (`owner_acl`).
//! - `connection.json` (`0600`, or an owner-only DACL on Windows,
//!   rewritten on every launch) tells the relay
//!   the endpoint and the token. The extension never reads it: the relay
//!   injects the token into `hello` (D02).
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
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;

use super::ExtensionStatus;
use super::framing::{self, MAX_FRAME};
use super::protocol::{self, Body, Message, Update, WelcomeError};

/// The file that tells the relay where the app listens.
pub const CONNECTION_FILE: &str = "connection.json";
/// Present once an extension has completed a handshake on this machine.
pub const SEEN_FILE: &str = "extension-seen";
/// The relay has this long to send `hello` after connecting.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// A session with no message for this long is closed (the extension pings
/// every 20 s).
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// What `connection.json` holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionInfo {
    /// Format of this file (not the protocol version).
    pub v: u32,
    /// Socket path (Unix) or pipe name (Windows).
    pub endpoint: String,
    /// Hex of 32 random bytes, new on every launch.
    pub token: String,
}

/// The signed-in account `welcome` describes (both `None` when signed out).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    /// `"nan"` or `"helmcode"`.
    pub realm: Option<String>,
    pub label: Option<String>,
}

pub type AccountFn = Arc<dyn Fn() -> Account + Send + Sync>;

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

    /// The connection info for `endpoint` with this hub's token.
    pub fn connection_info(&self, endpoint: String) -> ConnectionInfo {
        ConnectionInfo {
            v: 1,
            endpoint,
            token: self.token.clone(),
        }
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

/// Bind the endpoint under `dir`, publish `connection.json` and serve
/// until the app exits. Errors mean "no extension support this launch",
/// never a failed startup.
pub async fn listen(hub: Arc<Hub>, dir: PathBuf) -> std::io::Result<()> {
    platform::listen(hub, &dir).await
}

/// Pause before the next accept after a failed one.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// Serve every connection `next` yields, forever. `next` takes the
/// listener state and hands it back with the result, so its future owns
/// everything it uses. `Ok(None)` is a peer that was turned away. An `Err`
/// (a failed accept/connect, or no new pipe instance) is logged without
/// content and retried after [`ACCEPT_RETRY`]: only binding the endpoint,
/// before this loop, is fatal.
async fn accept_loop<L, S, F, Fut>(hub: Arc<Hub>, mut listener: L, next: F) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: Fn(L) -> Fut,
    Fut: std::future::Future<Output = (L, std::io::Result<Option<S>>)>,
{
    loop {
        let (returned, accepted) = next(listener).await;
        listener = returned;
        match accepted {
            Ok(Some(stream)) => {
                tauri::async_runtime::spawn(serve(Arc::clone(&hub), stream));
            }
            Ok(None) => {}
            Err(err) => {
                eprintln!(
                    "helmcode-desktop: native host IPC accept failed ({:?}), retrying",
                    err.kind()
                );
                tokio::time::sleep(ACCEPT_RETRY).await;
            }
        }
    }
}

fn publish(hub: &Hub, dir: &Path, endpoint: String) -> std::io::Result<()> {
    let info = serde_json::to_vec(&hub.connection_info(endpoint)).map_err(std::io::Error::other)?;
    crate::skills::write_atomic(&dir.join(CONNECTION_FILE), &info)
}

#[cfg(unix)]
pub(crate) mod platform {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use tokio::net::UnixListener;

    use super::Hub;

    /// `sun_path` holds 104 bytes on macOS (108 on Linux) including the
    /// NUL; stay under both.
    const MAX_SOCKET_PATH: usize = 100;

    /// The effective uid of this process.
    pub(crate) fn euid() -> u32 {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }

    /// Create `dir` (if needed) as a private directory: a real directory
    /// (not a symlink) owned by this user, mode `0700`.
    pub(crate) fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.is_dir() {
            return Err(std::io::Error::other("native host dir is not a directory"));
        }
        if meta.uid() != euid() {
            return Err(std::io::Error::other("native host dir has another owner"));
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }

    /// Where the socket goes: inside `dir` when the path fits in
    /// `sun_path`, else in a per-user directory under the temp dir.
    pub(crate) fn socket_path(dir: &Path) -> PathBuf {
        let preferred = dir.join("ipc.sock");
        if preferred.as_os_str().len() <= MAX_SOCKET_PATH {
            return preferred;
        }
        let short = std::env::temp_dir()
            .join(format!("nan-desktop-{}", euid()))
            .join("ipc.sock");
        if short.as_os_str().len() <= MAX_SOCKET_PATH {
            return short;
        }
        PathBuf::from(format!("/tmp/nan-desktop-{}/ipc.sock", euid()))
    }

    pub(super) async fn listen(hub: Arc<Hub>, dir: &Path) -> std::io::Result<()> {
        ensure_private_dir(dir)?;
        let socket = socket_path(dir);
        if let Some(parent) = socket.parent() {
            ensure_private_dir(parent)?;
        }
        match std::fs::remove_file(&socket) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        let listener = UnixListener::bind(&socket)?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
        super::publish(&hub, dir, socket.to_string_lossy().into_owned())?;
        super::accept_loop(hub, listener, |listener| async move {
            let accepted = listener.accept().await.map(|(stream, _)| {
                // Defense in depth on top of the 0700 directory.
                let ours = stream.peer_cred().map(|cred| cred.uid()).ok() == Some(euid());
                ours.then_some(stream)
            });
            (listener, accepted)
        })
        .await
    }
}

#[cfg(windows)]
pub(crate) mod platform {
    use std::path::Path;
    use std::sync::Arc;

    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

    use super::super::owner_acl::{self, Object, SecurityDescriptor};
    use super::Hub;

    /// One pipe instance, owner-only (the current user's SID is the only
    /// DACL entry) and closed to remote clients. `first` fails if anyone
    /// else already owns the name.
    pub(crate) fn create_pipe(
        name: &str,
        sid: &str,
        first: bool,
    ) -> std::io::Result<NamedPipeServer> {
        let descriptor = SecurityDescriptor::owner_only(sid, Object::Pipe)?;
        let mut attributes = descriptor.attributes();
        // SAFETY: `attributes` and the descriptor it points at outlive the
        // call; CreateNamedPipeW copies the descriptor into the pipe.
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(name, (&raw mut attributes).cast())
        }
    }

    pub(super) async fn listen(hub: Arc<Hub>, dir: &Path) -> std::io::Result<()> {
        let sid = owner_acl::current_user_sid()?;
        std::fs::create_dir_all(dir)?;
        // Owner-only, inherited by everything written inside.
        owner_acl::restrict_path(dir, &sid, Object::Dir)?;
        // The name is unguessable (random per launch) and only written to
        // the user's own connection.json.
        let name = format!(r"\\.\pipe\com.helmcode.nan.desktop-{}", super::new_token()?);
        let first = create_pipe(&name, &sid, true)?;
        // connection.json is born owner-only (it inherits the directory's
        // entry); this makes that explicit and protected.
        super::publish(&hub, dir, name.clone())?;
        owner_acl::restrict_path(&dir.join(super::CONNECTION_FILE), &sid, Object::File)?;
        // The listener state is the instance waiting for a client, if any.
        super::accept_loop(hub, Some(first), move |waiting| {
            let (name, sid) = (name.clone(), sid.clone());
            async move {
                // Every instance gets the same owner-only descriptor.
                let next_instance = || create_pipe(&name, &sid, false);
                let server = match waiting.map_or_else(next_instance, Ok) {
                    Ok(server) => server,
                    Err(err) => return (None, Err(err)),
                };
                // A failed connect drops this instance; the retry makes a new one.
                if let Err(err) = server.connect().await {
                    return (None, Err(err));
                }
                // Listen again before serving; on failure the next call retries.
                (next_instance().ok(), Ok(Some(server)))
            }
        })
        .await
    }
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
    fn a_failed_accept_is_retried_and_the_next_connection_is_served() {
        let hub = hub(None);
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let server = Arc::new(std::sync::Mutex::new(Some(server)));
        let (calls, mut call) = tokio::sync::watch::channel(0);
        block_on(async {
            // The listener state counts the calls: an error, a turned-away
            // peer, then the real connection; the fourth call waits.
            let accepting =
                tauri::async_runtime::spawn(accept_loop(Arc::clone(&hub), 0, move |n: usize| {
                    let server = Arc::clone(&server);
                    calls.send_replace(n + 1);
                    async move {
                        let accepted = match n {
                            0 => Err(std::io::Error::other("transient")),
                            1 => Ok(None),
                            2 => Ok(server.lock().unwrap().take()),
                            _ => std::future::pending().await,
                        };
                        (n + 1, accepted)
                    }
                }));
            send_raw(&mut client, &hello(1, Some(TOKEN))).await;
            let welcome = recv(&mut client).await.expect("served after the error");
            assert_eq!(welcome["type"], "welcome");
            assert!(welcome.get("error").is_none(), "{welcome}");
            send_raw(&mut client, br#"{"v":1,"type":"ping"}"#).await;
            assert_eq!(recv(&mut client).await.unwrap()["type"], "pong");
            // The loop kept going: it is waiting for a fourth connection.
            call.wait_for(|n| *n == 4).await.unwrap();
            accepting.abort();
        });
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

    #[cfg(unix)]
    #[test]
    fn the_unix_listener_is_private_and_publishes_its_endpoint() {
        use std::os::unix::fs::PermissionsExt as _;
        // A short base: the socket must fit in sun_path.
        let base = tempfile::Builder::new()
            .prefix("nh")
            .tempdir_in("/tmp")
            .unwrap();
        let dir = base.path().join("native-host");
        let hub = hub(None);
        block_on(async {
            let server = tauri::async_runtime::spawn(listen(Arc::clone(&hub), dir.clone()));
            let file = dir.join(CONNECTION_FILE);
            for _ in 0..200 {
                if file.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&file), 0o600);
            let info: ConnectionInfo =
                serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(info.token, TOKEN);
            assert_eq!(mode(Path::new(&info.endpoint)), 0o600);
            let mut client = tokio::net::UnixStream::connect(&info.endpoint)
                .await
                .unwrap();
            framing::write_payload(&mut client, &hello(1, Some(TOKEN)), MAX_FRAME)
                .await
                .unwrap();
            let welcome = framing::read_payload(&mut client, MAX_FRAME)
                .await
                .unwrap()
                .unwrap();
            assert!(String::from_utf8(welcome).unwrap().contains("\"welcome\""));
            server.abort();
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_too_long_socket_path_falls_back_to_a_short_private_one() {
        let long = Path::new("/").join("x".repeat(120));
        let socket = platform::socket_path(&long);
        assert!(socket.as_os_str().len() <= 100, "{}", socket.display());
        assert!(
            socket
                .to_string_lossy()
                .contains(&format!("nan-desktop-{}", platform::euid()))
        );
        let short = Path::new("/tmp/nh");
        assert_eq!(platform::socket_path(short), short.join("ipc.sock"));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_native_host_dir_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let target = base.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        let link = base.path().join("native-host");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(platform::ensure_private_dir(&link).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn every_pipe_instance_is_owner_only() {
        use std::os::windows::io::AsRawHandle as _;

        use super::super::owner_acl::{self, inspect, tests::is_owner_only};
        let sid = owner_acl::current_user_sid().unwrap();
        let name = format!(r"\\.\pipe\nan-desktop-test-{}", new_token().unwrap());
        block_on(async {
            let first = platform::create_pipe(&name, &sid, true).unwrap();
            let next = platform::create_pipe(&name, &sid, false).unwrap();
            for pipe in [&first, &next] {
                let dacl = inspect::handle_dacl(pipe.as_raw_handle()).unwrap();
                assert!(is_owner_only(&dacl), "{dacl:?}");
            }
            // A second "first" instance (a squatter's name) is refused.
            assert!(platform::create_pipe(&name, &sid, true).is_err());
        });
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_listener_is_private_and_publishes_its_endpoint() {
        use super::super::owner_acl::{inspect, tests::is_owner_only};
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("native-host");
        let hub = hub(None);
        block_on(async {
            let server = tauri::async_runtime::spawn(listen(Arc::clone(&hub), dir.clone()));
            let file = dir.join(CONNECTION_FILE);
            // `listen` restricts connection.json right after publishing it,
            // so wait (bounded) until both are owner-only, not just present.
            let private =
                |path: &std::path::Path| inspect::path_dacl(path).is_ok_and(|d| is_owner_only(&d));
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while !(private(&dir) && private(&file)) {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "not owner-only in time: {:?} / {:?}",
                    inspect::path_dacl(&dir),
                    inspect::path_dacl(&file)
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let info: ConnectionInfo =
                serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(info.token, TOKEN);
            let mut client = tokio::net::windows::named_pipe::ClientOptions::new()
                .open(&info.endpoint)
                .unwrap();
            framing::write_payload(&mut client, &hello(1, Some(TOKEN)), MAX_FRAME)
                .await
                .unwrap();
            let welcome = framing::read_payload(&mut client, MAX_FRAME)
                .await
                .unwrap()
                .unwrap();
            assert!(String::from_utf8(welcome).unwrap().contains("\"welcome\""));
            server.abort();
        });
    }
}
