//! The browser extension backend (D07, phase F3a): the user's Chrome,
//! driven through the connected nan-browser-extension over the native
//! host hub ([`Hub::request`]).
//!
//! Like [`super::backend::InAppWindow`], it only carries out primitives;
//! every gate stays in the core. F3a covers what the page scripts can do
//! (open, read, describe, scroll, back, wait). Click and type need trusted
//! input through the Chrome DevTools Protocol (D20: never synthetic
//! events), so they arrive with screenshots, tabs, console and network in
//! F3b; until then they are `Unsupported`.
// Unused outside tests until F4 wires it into `run_model_tool` (which
// fails closed for the extension until then). `allow`, not `expect`: an
// inner `expect(dead_code)` is reported unfulfilled by rustc 1.90.
#![cfg_attr(not(test), allow(dead_code))]

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::backend::{BrowserBackend, Region};
use super::page::{
    self, Description, MAX_ELEMENTS, MAX_TEXT_CHARS, ScriptError, ScrollDirection, Snapshot,
};
use super::screenshot::Shot;
use super::{BrowserError, SETTLE};
use crate::native_host::ipc::{Hub, RequestError};

/// How long one page primitive may take (the in-app eval timeout).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a navigation may take; the extension answers `loaded: false`
/// itself after 15 s, so this only fires when the extension is gone.
const NAVIGATION_TIMEOUT: Duration = Duration::from_secs(20);
/// Pause between two `wait_selector` checks (as the in-app window).
const WAIT_POLL: Duration = Duration::from_millis(250);

const NOT_YET: &str = "The Chrome extension cannot do this yet; it arrives in a later update.";

/// The connected Chrome extension, acting for one conversation (its tab).
pub(crate) struct ChromeExtension<'a> {
    pub hub: &'a Hub,
    pub conversation_id: i64,
}

impl ChromeExtension<'_> {
    /// Ask the extension to run `tool` and decode the page's answer.
    async fn call(&self, tool: &str, args: Value, within: Duration) -> Result<Value, BrowserError> {
        let data = self
            .hub
            .request(&self.conversation_id.to_string(), tool, args, within)
            .await
            .map_err(from_request)?;
        page::decode_page_value(data).map_err(BrowserError::Script)
    }

    /// A navigation: whether the page finished loading in time.
    async fn navigate(&self, tool: &str, args: Value) -> Result<bool, BrowserError> {
        let answer = self.call(tool, args, NAVIGATION_TIMEOUT).await?;
        answer
            .get("loaded")
            .and_then(Value::as_bool)
            .ok_or(BrowserError::Script(ScriptError::Malformed))
    }
}

/// What a failed request means for the core (docs/PROTOCOL.md of the
/// extension lists the codes).
fn from_request(error: RequestError) -> BrowserError {
    match error {
        RequestError::NotConnected | RequestError::Disconnected => BrowserError::Unavailable,
        RequestError::Timeout => BrowserError::Timeout,
        RequestError::Tool(code) => match code.as_str() {
            "timeout" => BrowserError::Timeout,
            "no_tab" | "tab_closed" => BrowserError::Closed,
            _ => BrowserError::Script(ScriptError::Page(code)),
        },
    }
}

impl BrowserBackend for ChromeExtension<'_> {
    async fn open(&self, url: &tauri::Url) -> Result<bool, BrowserError> {
        self.navigate("open", json!({ "url": url.as_str() })).await
    }

    async fn current_url(&self) -> Result<String, BrowserError> {
        let answer = self.call("current_url", json!({}), REQUEST_TIMEOUT).await?;
        answer
            .get("url")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(BrowserError::Script(ScriptError::Malformed))
    }

    async fn read(&self) -> Result<Snapshot, BrowserError> {
        let args = json!({ "max_text": MAX_TEXT_CHARS, "max_elements": MAX_ELEMENTS });
        let value = self.call("read", args, REQUEST_TIMEOUT).await?;
        Snapshot::from_value(value).map_err(BrowserError::Script)
    }

    async fn describe(&self, element_id: u32) -> Result<Description, BrowserError> {
        let value = self
            .call("describe", json!({ "id": element_id }), REQUEST_TIMEOUT)
            .await?;
        Description::from_value(value).map_err(BrowserError::Script)
    }

    async fn click(&self, _element_id: u32, _label: Option<&str>) -> Result<bool, BrowserError> {
        Err(BrowserError::Unsupported(NOT_YET))
    }

    async fn type_text(
        &self,
        _element_id: u32,
        _label: Option<&str>,
        _text: &str,
        _submit: bool,
    ) -> Result<bool, BrowserError> {
        Err(BrowserError::Unsupported(NOT_YET))
    }

    async fn scroll(&self, direction: ScrollDirection) -> Result<(), BrowserError> {
        self.call(
            "scroll",
            json!({ "direction": direction.as_str() }),
            REQUEST_TIMEOUT,
        )
        .await?;
        tokio::time::sleep(SETTLE).await;
        Ok(())
    }

    async fn back(&self) -> Result<bool, BrowserError> {
        self.navigate("back", json!({})).await
    }

    async fn wait(&self, selector: &str, within: Duration) -> Result<bool, BrowserError> {
        let deadline = Instant::now() + within;
        loop {
            let found = self
                .call(
                    "wait_selector",
                    json!({ "selector": selector }),
                    REQUEST_TIMEOUT,
                )
                .await?
                .get("found")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if found {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(WAIT_POLL).await;
        }
    }

    async fn screenshot(&self, _region: Option<Region>) -> Result<Shot, BrowserError> {
        Err(BrowserError::Unsupported(NOT_YET))
    }

    async fn tabs(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported(NOT_YET))
    }

    async fn console(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported(NOT_YET))
    }

    async fn network(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported(NOT_YET))
    }
}

/// A scripted extension on the other end of a real [`Hub`] session, for
/// this module's tests and the core's gate matrix (`mock_backend.rs`).
#[cfg(test)]
pub(super) mod peer {
    use std::cell::RefCell;
    use std::pin::pin;
    use std::sync::Arc;

    use futures_util::future::{Either, join, select};
    use serde_json::{Value, json};
    use tokio::sync::oneshot;

    use super::ChromeExtension;
    use crate::native_host::framing::{self, MAX_FRAME};
    use crate::native_host::ipc::{Account, Hub, serve};
    use crate::native_host::test_support::handshake_over;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// Run `core` against a [`ChromeExtension`] for `conversation_id` whose
    /// extension answers each `tool_request` with `answer(tool, args)`
    /// (`Err` is the error code). Returns what `core` returned and every
    /// message the extension received after the welcome (pings excluded).
    pub(in crate::browser) async fn with_peer<T>(
        conversation_id: i64,
        mut answer: impl AsyncFnMut(&str, Value) -> Result<Value, String>,
        core: impl AsyncFnOnce(&ChromeExtension<'_>) -> T,
    ) -> (T, Vec<Value>) {
        let hub = Arc::new(Hub::new(
            TOKEN.into(),
            "0.0.0-test".into(),
            None,
            Arc::new(Account::default),
        ));
        let (mut client, server) = tokio::io::duplex(1 << 20);
        let (ready, is_ready) = oneshot::channel();
        let received = RefCell::new(Vec::new());
        let extension = async {
            let welcome = handshake_over(&mut client, TOKEN).await.expect("welcome");
            assert_eq!(welcome["type"], "welcome");
            assert_eq!(welcome.get("error"), None);
            ready.send(()).expect("core waiting");
            while let Ok(Some(payload)) = framing::read_payload(&mut client, MAX_FRAME).await {
                let message: Value = serde_json::from_slice(&payload).unwrap();
                if message["type"] == "ping" {
                    continue;
                }
                received.borrow_mut().push(message.clone());
                if message["type"] != "tool_request" {
                    continue;
                }
                let tool = message["tool"].as_str().unwrap_or_default().to_string();
                let mut result = match answer(&tool, message["args"].clone()).await {
                    Ok(data) => json!({"ok": true, "data": data}),
                    Err(code) => json!({"ok": false, "error": code}),
                };
                result["v"] = json!(1);
                result["type"] = json!("tool_result");
                result["id"] = message["id"].clone();
                result["conversation_id"] = message["conversation_id"].clone();
                let bytes = serde_json::to_vec(&result).unwrap();
                framing::write_payload(&mut client, &bytes, MAX_FRAME)
                    .await
                    .unwrap();
            }
        };
        let driving = async {
            is_ready.await.expect("handshake done");
            let backend = ChromeExtension {
                hub: &hub,
                conversation_id,
            };
            core(&backend).await
        };
        let out = match select(
            pin!(driving),
            pin!(join(serve(Arc::clone(&hub), server), extension)),
        )
        .await
        {
            Either::Left((out, _)) => out,
            Either::Right(_) => panic!("the session ended before the core"),
        };
        (out, received.take())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::peer::with_peer;
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn request_errors_map_to_what_the_core_tells_the_model() {
        let tool = |code: &str| from_request(RequestError::Tool(code.into()));
        assert_eq!(
            from_request(RequestError::NotConnected),
            BrowserError::Unavailable
        );
        assert_eq!(
            from_request(RequestError::Disconnected),
            BrowserError::Unavailable
        );
        assert_eq!(from_request(RequestError::Timeout), BrowserError::Timeout);
        assert_eq!(tool("timeout"), BrowserError::Timeout);
        assert_eq!(tool("no_tab"), BrowserError::Closed);
        assert_eq!(tool("tab_closed"), BrowserError::Closed);
        assert_eq!(
            tool("page_unavailable"),
            BrowserError::Script(ScriptError::Page("page_unavailable".into()))
        );
    }

    #[test]
    fn each_primitive_sends_its_tool_and_arguments_for_the_conversation() {
        let (out, received) = block_on(with_peer(
            42,
            async |tool, _args| {
                Ok(match tool {
                    "open" | "back" => json!({"loaded": true}),
                    "current_url" => json!({"url": "https://a.example/"}),
                    "read" => json!({"url": "https://a.example/", "title": "A", "text": "hi"}),
                    "describe" => json!({"field": {"tag": "button", "label": "Go"}}),
                    _ => json!({}),
                })
            },
            async |backend| {
                let url = tauri::Url::parse("https://a.example/").unwrap();
                (
                    backend.open(&url).await,
                    backend.current_url().await,
                    backend.read().await.map(|s| s.text),
                    backend.describe(3).await.map(|d| d.field.label),
                    backend.scroll(ScrollDirection::Down).await,
                    backend.back().await,
                )
            },
        ));
        assert_eq!(
            out,
            (
                Ok(true),
                Ok("https://a.example/".to_string()),
                Ok("hi".to_string()),
                Ok("Go".to_string()),
                Ok(()),
                Ok(true),
            )
        );
        let sent: Vec<(Value, Value, Value)> = received
            .iter()
            .map(|m| {
                (
                    m["tool"].clone(),
                    m["args"].clone(),
                    m["conversation_id"].clone(),
                )
            })
            .collect();
        assert_eq!(
            sent,
            [
                (
                    json!("open"),
                    json!({"url": "https://a.example/"}),
                    json!("42")
                ),
                (json!("current_url"), json!({}), json!("42")),
                (
                    json!("read"),
                    json!({"max_text": MAX_TEXT_CHARS, "max_elements": MAX_ELEMENTS}),
                    json!("42")
                ),
                (json!("describe"), json!({"id": 3}), json!("42")),
                (json!("scroll"), json!({"direction": "down"}), json!("42")),
                (json!("back"), json!({}), json!("42")),
            ]
        );
    }

    #[test]
    fn page_errors_and_tool_errors_reach_the_core() {
        let (out, _) = block_on(with_peer(
            1,
            async |tool, _args| match tool {
                "describe" => Ok(json!({"error": "stale"})),
                "read" => Ok(json!({"error": "page_unavailable"})),
                "current_url" => Err("no_tab".to_string()),
                "open" => Ok(json!({"no_loaded_field": true})),
                _ => Err("tab_closed".to_string()),
            },
            async |backend| {
                let url = tauri::Url::parse("https://a.example/").unwrap();
                (
                    backend.describe(1).await.err(),
                    backend.read().await.err(),
                    backend.current_url().await.err(),
                    backend.open(&url).await.err(),
                    backend.back().await.err(),
                )
            },
        ));
        assert_eq!(
            out,
            (
                Some(BrowserError::Script(ScriptError::Stale)),
                Some(BrowserError::Script(ScriptError::Page(
                    "page_unavailable".into()
                ))),
                Some(BrowserError::Closed),
                Some(BrowserError::Script(ScriptError::Malformed)),
                Some(BrowserError::Closed),
            )
        );
    }

    #[test]
    fn wait_polls_until_the_selector_matches_or_time_is_up() {
        let checks = Cell::new(0);
        let (found, received) = block_on(with_peer(
            1,
            async |_tool, _args| {
                checks.set(checks.get() + 1);
                Ok(json!({"found": checks.get() == 3}))
            },
            async |backend| backend.wait("#done", Duration::from_secs(5)).await,
        ));
        assert_eq!(found, Ok(true));
        assert_eq!(received.len(), 3);
        assert_eq!(received[0]["args"], json!({"selector": "#done"}));

        let (found, received) = block_on(with_peer(
            1,
            async |_tool, _args| Ok(json!({"found": false})),
            async |backend| backend.wait("#never", Duration::ZERO).await,
        ));
        assert_eq!(found, Ok(false));
        assert_eq!(received.len(), 1, "checks once, even with no time left");
    }

    #[test]
    fn input_and_screenshots_are_not_offered_until_cdp_lands() {
        let (out, received) = block_on(with_peer(
            1,
            async |_tool, _args| Ok(json!({})),
            async |backend| {
                (
                    backend.click(1, Some("Go")).await,
                    backend.type_text(1, None, "x", true).await,
                    backend.screenshot(None).await.err(),
                )
            },
        ));
        let unsupported = BrowserError::Unsupported(NOT_YET);
        assert_eq!(
            out,
            (
                Err(unsupported.clone()),
                Err(unsupported.clone()),
                Some(unsupported),
            )
        );
        assert!(received.is_empty(), "nothing reaches the extension");
    }

    #[test]
    fn without_an_extension_the_browser_is_unavailable() {
        let hub = Hub::disabled("0.0.0-test".into());
        let backend = ChromeExtension {
            hub: &hub,
            conversation_id: 1,
        };
        assert_eq!(block_on(backend.read()), Err(BrowserError::Unavailable));
    }
}
