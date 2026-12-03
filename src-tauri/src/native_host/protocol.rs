//! Messages between the app and the browser extension (SPEC §4.2,
//! protocol v1). Every message is a JSON object with the protocol version
//! `v` and a `type`; the messages that need correlation carry an `id`.
//!
//! Two kinds of message (D27: v1 has a single driver, but the protocol is
//! ready for one driver per conversation):
//!
//! - Conversation messages (`tool_request`, `tool_result`, `cancel`,
//!   `event`) REQUIRE `conversation_id`: one without it does not parse.
//! - Connection messages (`hello`, `welcome`, `ping`, `pong`,
//!   `cancel_all`, and the `chunk` framing) have no conversation.
//!
//! The extension never reads the IPC token: the relay injects it into the
//! `hello` (D02). Unknown message types after the handshake are ignored
//! (forward compatible); an incompatible `v` is refused at `hello` with
//! `welcome{error: "incompatible"}` (the popup then says which side to
//! update).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The protocol version this app speaks.
pub const VERSION: u32 = 1;
/// The oldest protocol version this app still accepts.
pub const MIN_VERSION: u32 = 1;

/// One protocol message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub v: u32,
    #[serde(flatten)]
    pub body: Body,
}

/// The message types of protocol v1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Body {
    /// ext → host. `token` is added by the relay, never by the extension.
    Hello {
        ext_version: String,
        browser: Browser,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    /// host → ext: the handshake answer, or why there is no session.
    Welcome {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        realm: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<WelcomeError>,
    },
    /// Keepalive (every 20 s); answered with a `pong` carrying the same id.
    Ping {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    Pong {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// host → ext: run one browser tool for one conversation.
    ToolRequest {
        id: String,
        conversation_id: String,
        tool: String,
        args: Value,
    },
    /// ext → host: the result of the `tool_request` with the same `id`
    /// (and the same conversation).
    ToolResult {
        id: String,
        conversation_id: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// host → ext (Stop): one request of a conversation (`id`), or
    /// everything that conversation runs (no `id`).
    Cancel {
        conversation_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// host → ext: stop everything, in every conversation (the app quits
    /// or signs out). A connection message: no conversation.
    CancelAll {},
    /// ext → host: something happened in the browser (`navigated`,
    /// `tab_closed`, `user_stopped`, `user_took_over`, `download_blocked`,
    /// `dialog_opened`, `group_changed`).
    Event {
        event: String,
        conversation_id: String,
        #[serde(default)]
        data: Value,
    },
    /// One piece of a message too large for one frame: `data` is the
    /// base64 of bytes `seq` of message `id`; `last` closes it.
    Chunk {
        id: String,
        seq: u32,
        last: bool,
        data: String,
    },
}

/// Browsers v1 supports (D06: Chrome only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Browser {
    Chrome,
}

/// Why `welcome` opens no session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WelcomeError {
    /// The relay found no running app to talk to.
    AppNotRunning,
    /// The two sides speak incompatible protocol versions.
    Incompatible,
}

/// Which side must be updated when the versions are incompatible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Update {
    App,
    Extension,
}

impl Message {
    /// A message of the current protocol version.
    pub fn new(body: Body) -> Self {
        Self { v: VERSION, body }
    }

    /// `welcome{error}`: no session.
    pub fn welcome_error(error: WelcomeError) -> Self {
        Self::new(Body::Welcome {
            app_version: None,
            realm: None,
            account_label: None,
            error: Some(error),
        })
    }
}

/// Parse one payload.
pub fn decode(payload: &[u8]) -> serde_json::Result<Message> {
    serde_json::from_slice(payload)
}

/// Serialize one message.
pub fn encode(message: &Message) -> Vec<u8> {
    serde_json::to_vec(message).expect("protocol messages always serialize")
}

/// Whether a peer speaking protocol `peer` can talk to this app, and if
/// not, which side must be updated.
pub fn compatibility(peer: u32) -> Result<(), Update> {
    if peer > VERSION {
        Err(Update::App)
    } else if peer < MIN_VERSION {
        Err(Update::Extension)
    } else {
        Ok(())
    }
}

/// Whether a decoded first message claims to be a `hello`.
pub fn is_hello(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("hello")
}

/// The `chunk` payload for bytes `part` (number `seq`) of message `id`.
pub fn chunk_payload(id: &str, seq: u32, last: bool, part: &[u8]) -> Vec<u8> {
    encode(&Message::new(Body::Chunk {
        id: id.to_string(),
        seq,
        last,
        data: BASE64_STANDARD.encode(part),
    }))
}

/// Why a chunk stream is refused (the connection is then closed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkError {
    /// Not the next piece of the message in progress.
    OutOfOrder,
    /// `data` is not base64.
    BadData,
    /// The message would exceed [`super::framing::MAX_FRAME`].
    TooLarge,
    /// The stream has no next `seq` left (`u32` exhausted).
    TooManyChunks,
}

/// Reassembles `chunk` messages: one message at a time, pieces in order.
#[derive(Debug, Default)]
pub struct Reassembler {
    id: Option<String>,
    next_seq: u32,
    buffer: Vec<u8>,
}

impl Reassembler {
    /// Add one piece; the whole payload once `last` arrives. Any error
    /// drops what was collected.
    pub fn push(
        &mut self,
        id: &str,
        seq: u32,
        last: bool,
        data: &str,
    ) -> Result<Option<Vec<u8>>, ChunkError> {
        let result = self.accept(id, seq, last, data);
        if !matches!(result, Ok(None)) {
            *self = Self::default();
        }
        result
    }

    fn accept(
        &mut self,
        id: &str,
        seq: u32,
        last: bool,
        data: &str,
    ) -> Result<Option<Vec<u8>>, ChunkError> {
        let in_order = match &self.id {
            None => seq == 0,
            Some(current) => current == id && seq == self.next_seq,
        };
        if !in_order {
            return Err(ChunkError::OutOfOrder);
        }
        let bytes = BASE64_STANDARD
            .decode(data)
            .map_err(|_| ChunkError::BadData)?;
        if self.buffer.len() + bytes.len() > super::framing::MAX_FRAME {
            return Err(ChunkError::TooLarge);
        }
        self.buffer.extend_from_slice(&bytes);
        if last {
            return Ok(Some(std::mem::take(&mut self.buffer)));
        }
        self.id = Some(id.to_string());
        self.next_seq = seq.checked_add(1).ok_or(ChunkError::TooManyChunks)?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_hello_type_is_a_hello() {
        assert!(is_hello(&json!({"type": "hello"})));
        assert!(!is_hello(&json!({"type": "ping"})));
        assert!(!is_hello(&json!({"type": 1})));
        assert!(!is_hello(&json!({})));
    }

    fn round_trip(value: Value) -> Message {
        let message: Message = serde_json::from_value(value.clone()).expect("parses");
        assert_eq!(serde_json::to_value(&message).unwrap(), value, "round trip");
        message
    }

    #[test]
    fn every_v1_message_round_trips_with_its_wire_shape() {
        let hello = round_trip(json!({
            "v": 1, "type": "hello", "ext_version": "0.1.0", "browser": "chrome", "token": "t"
        }));
        assert_eq!(
            hello.body,
            Body::Hello {
                ext_version: "0.1.0".into(),
                browser: Browser::Chrome,
                token: Some("t".into())
            }
        );
        round_trip(json!({
            "v": 1, "type": "welcome", "app_version": "0.2.16", "realm": "nan",
            "account_label": "a@example.com"
        }));
        round_trip(json!({"v": 1, "type": "welcome", "error": "app_not_running"}));
        round_trip(json!({"v": 1, "type": "welcome", "error": "incompatible"}));
        round_trip(json!({"v": 1, "type": "ping", "id": "p1"}));
        round_trip(json!({"v": 1, "type": "pong", "id": "p1"}));
        round_trip(json!({"v": 1, "type": "ping"}));
        round_trip(json!({
            "v": 1, "type": "tool_request", "id": "r1", "conversation_id": "42",
            "tool": "browser_read", "args": {}
        }));
        round_trip(json!({
            "v": 1, "type": "tool_result", "id": "r1", "conversation_id": "42",
            "ok": true, "data": {"x": 1}
        }));
        round_trip(json!({
            "v": 1, "type": "tool_result", "id": "r1", "conversation_id": "42",
            "ok": false, "error": "stale"
        }));
        round_trip(json!({"v": 1, "type": "cancel", "conversation_id": "42", "id": "r1"}));
        round_trip(json!({"v": 1, "type": "cancel", "conversation_id": "42"}));
        round_trip(json!({"v": 1, "type": "cancel_all"}));
        round_trip(json!({
            "v": 1, "type": "event", "event": "navigated", "conversation_id": "42",
            "data": {"tab": 7, "url": "https://example.com/"}
        }));
        round_trip(
            json!({"v": 1, "type": "chunk", "id": "c1", "seq": 0, "last": true, "data": "AA=="}),
        );
    }

    /// One valid wire message per conversation-scoped type.
    fn conversation_messages() -> Vec<Value> {
        vec![
            json!({"v": 1, "type": "tool_request", "id": "r1", "conversation_id": "42",
                   "tool": "browser_read", "args": {}}),
            json!({"v": 1, "type": "tool_result", "id": "r1", "conversation_id": "42",
                   "ok": true, "data": {}}),
            json!({"v": 1, "type": "cancel", "conversation_id": "42", "id": "r1"}),
            json!({"v": 1, "type": "cancel", "conversation_id": "42"}),
            json!({"v": 1, "type": "event", "event": "navigated", "conversation_id": "42",
                   "data": {}}),
        ]
    }

    #[test]
    fn every_conversation_message_requires_and_keeps_its_conversation() {
        // D27: every conversation-scoped message names its conversation, so
        // v2 can run one driver per conversation without a protocol change.
        for value in conversation_messages() {
            let message = round_trip(value.clone());
            let wire = serde_json::to_value(&message).unwrap();
            assert_eq!(wire["conversation_id"], "42", "{value}");
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove("conversation_id");
            assert!(
                serde_json::from_value::<Message>(missing).is_err(),
                "{value} without conversation_id must not parse"
            );
            let mut null = value;
            null["conversation_id"] = Value::Null;
            assert!(serde_json::from_value::<Message>(null).is_err());
        }
    }

    #[test]
    fn connection_messages_belong_to_no_conversation() {
        for value in [
            json!({"v": 1, "type": "hello", "ext_version": "0.1.0", "browser": "chrome"}),
            json!({"v": 1, "type": "welcome", "app_version": "0.2.16"}),
            json!({"v": 1, "type": "ping", "id": "p"}),
            json!({"v": 1, "type": "pong", "id": "p"}),
            json!({"v": 1, "type": "cancel_all"}),
            json!({"v": 1, "type": "chunk", "id": "c", "seq": 0, "last": true, "data": ""}),
        ] {
            let message = round_trip(value.clone());
            let wire = serde_json::to_value(&message).unwrap();
            assert!(wire.get("conversation_id").is_none(), "{value}");
        }
        // Stopping everything is its own message: a `cancel` that names no
        // conversation is not a global cancel, it does not parse.
        assert!(decode(br#"{"v":1,"type":"cancel"}"#).is_err());
        assert!(decode(br#"{"v":1,"type":"cancel","id":"r1"}"#).is_err());
    }

    #[test]
    fn only_chrome_is_a_supported_browser() {
        // D06.
        let edge = json!({"v": 1, "type": "hello", "ext_version": "1", "browser": "edge"});
        assert!(serde_json::from_value::<Message>(edge).is_err());
    }

    #[test]
    fn unknown_types_and_garbage_do_not_parse() {
        assert!(decode(br#"{"v":1,"type":"teleport"}"#).is_err());
        assert!(decode(b"").is_err());
        assert!(decode(b"not json").is_err());
    }

    #[test]
    fn version_compatibility_names_the_side_to_update() {
        assert_eq!(compatibility(VERSION), Ok(()));
        assert_eq!(compatibility(VERSION + 1), Err(Update::App));
        assert_eq!(compatibility(MIN_VERSION - 1), Err(Update::Extension));
    }

    #[test]
    fn welcome_error_is_a_current_version_welcome_with_only_the_error() {
        let bytes = encode(&Message::welcome_error(WelcomeError::AppNotRunning));
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value,
            json!({"v": VERSION, "type": "welcome", "error": "app_not_running"})
        );
    }

    #[test]
    fn chunks_reassemble_in_order_only() {
        let parts = [b"hel".as_slice(), b"lo".as_slice()];
        let chunk = |seq: u32, last: bool| {
            let Body::Chunk { data, .. } =
                decode(&chunk_payload("c1", seq, last, parts[seq as usize]))
                    .unwrap()
                    .body
            else {
                panic!("not a chunk")
            };
            data
        };
        let mut r = Reassembler::default();
        assert_eq!(r.push("c1", 0, false, &chunk(0, false)), Ok(None));
        assert_eq!(
            r.push("c1", 1, true, &chunk(1, true)),
            Ok(Some(b"hello".to_vec()))
        );
        // A stream must start at 0...
        assert_eq!(
            r.push("c1", 1, true, &chunk(1, true)),
            Err(ChunkError::OutOfOrder)
        );
        // ...and continue with the same id and the next seq.
        assert_eq!(r.push("c1", 0, false, &chunk(0, false)), Ok(None));
        assert_eq!(
            r.push("c2", 1, true, &chunk(1, true)),
            Err(ChunkError::OutOfOrder)
        );
        // The error reset the stream: a new message starts cleanly.
        assert_eq!(
            r.push("c3", 0, true, &chunk(0, true)),
            Ok(Some(b"hel".to_vec()))
        );
        assert_eq!(r.push("c4", 0, true, "%%%"), Err(ChunkError::BadData));
    }

    #[test]
    fn chunks_past_the_frame_cap_are_refused_and_the_stream_reset() {
        use super::super::framing::MAX_FRAME;
        let encoded = |len: usize| BASE64_STANDARD.encode(vec![0u8; len]);
        let mut r = Reassembler::default();
        // Exactly the cap is still one message...
        assert_eq!(r.push("c1", 0, false, &encoded(MAX_FRAME - 1)), Ok(None));
        assert_eq!(
            r.push("c1", 1, true, &encoded(1))
                .map(|whole| whole.map(|w| w.len())),
            Ok(Some(MAX_FRAME))
        );
        // ...one byte past it is refused, even before `last`.
        assert_eq!(r.push("c2", 0, false, &encoded(MAX_FRAME - 1)), Ok(None));
        assert_eq!(
            r.push("c2", 1, false, &encoded(2)),
            Err(ChunkError::TooLarge)
        );
        // The error dropped what was collected: a new message starts at 0.
        assert_eq!(
            r.push("c2", 2, true, &encoded(1)),
            Err(ChunkError::OutOfOrder)
        );
        assert_eq!(r.push("c3", 0, true, "AA=="), Ok(Some(vec![0])));
    }

    #[test]
    fn a_stream_without_a_next_seq_is_refused_instead_of_overflowing() {
        let mut r = Reassembler {
            id: Some("c1".into()),
            next_seq: u32::MAX,
            buffer: Vec::new(),
        };
        assert_eq!(
            r.push("c1", u32::MAX, false, "AA=="),
            Err(ChunkError::TooManyChunks)
        );
        // Reset like every other error.
        assert_eq!(r.push("c2", 0, true, "AA=="), Ok(Some(vec![0])));
    }
}
