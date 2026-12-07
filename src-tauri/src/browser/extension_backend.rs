//! The browser extension backend (D07): the user's Chrome, driven through
//! the connected nan-browser-extension over the native host hub
//! ([`Hub::request`]).
//!
//! Like [`super::backend::InAppWindow`], it only carries out primitives;
//! every gate stays in the core. The page scripts read, describe, scroll
//! and wait; click and type are checked and aimed by the same scripts
//! (D16 label check) and carried out by the extension with trusted input
//! through the Chrome DevTools Protocol (D20, never synthetic events).
//! Screenshots (D18), tabs (D24), console and network (D13) come from the
//! extension too.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};

use super::backend::{BrowserBackend, Point, Region, TabInfo, poll_until};
use super::page::{
    self, Description, MAX_ELEMENTS, MAX_TEXT_CHARS, ScriptError, ScrollDirection, Snapshot,
};
use super::screenshot::Shot;
use super::{BrowserError, SETTLE};
use crate::native_host::ipc::{Hub, RequestError};

/// How long one page primitive may take (the same as an in-app eval).
const REQUEST_TIMEOUT: Duration = super::EVAL_TIMEOUT;
/// How long a navigation may take; the extension answers `loaded: false`
/// itself after 15 s, so this only fires when the extension is gone.
const NAVIGATION_TIMEOUT: Duration = Duration::from_secs(20);

/// Longest tab-group name the app sends with `open` (the extension shows
/// it as "NaN · <title>").
pub const MAX_GROUP_TITLE_CHARS: usize = 32;

/// The connected Chrome extension, acting for one conversation (its tab
/// group).
pub(crate) struct ChromeExtension<'a> {
    pub hub: &'a Hub,
    pub conversation_id: i64,
    /// The conversation's title; `open` sends it, shortened, to name the
    /// tab group (empty: the extension picks a name).
    pub title: String,
    /// The tab of the group the agent works in (D24, `browser_tabs`);
    /// `None`: the group's current tab. Sent as `tab` with every tool but
    /// `open` and `tabs`.
    pub tab: std::sync::Mutex<Option<u64>>,
}

/// The conversation title as a short tab-group name (pure).
pub fn short_title(title: &str) -> Option<String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return None;
    }
    if title.chars().count() <= MAX_GROUP_TITLE_CHARS {
        return Some(title);
    }
    let cut: String = title.chars().take(MAX_GROUP_TITLE_CHARS - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

impl ChromeExtension<'_> {
    /// Ask the extension to run `tool` and decode the page's answer.
    async fn call(
        &self,
        tool: &str,
        mut args: Value,
        within: Duration,
    ) -> Result<Value, BrowserError> {
        let tab = *self.tab.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tab) = tab
            && !matches!(tool, "open" | "tabs")
        {
            args["tab"] = tab.into();
        }
        let data = self
            .hub
            .request(&self.conversation_id.to_string(), tool, args, within)
            .await
            .map_err(|error| from_request(error, || self.hub.status()))?;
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
/// `status` is read only when the extension is gone.
fn from_request(
    error: RequestError,
    status: impl FnOnce() -> crate::native_host::ExtensionStatus,
) -> BrowserError {
    match error {
        RequestError::NotConnected | RequestError::Disconnected => {
            BrowserError::NotConnected(status())
        }
        RequestError::Timeout => BrowserError::Timeout,
        RequestError::Tool(code) => match code.as_str() {
            "timeout" => BrowserError::Timeout,
            "no_tab" | "tab_closed" => BrowserError::Closed,
            _ => BrowserError::Script(ScriptError::Page(code)),
        },
    }
}

impl BrowserBackend for ChromeExtension<'_> {
    async fn open(&self, url: &tauri::Url, new_tab: bool) -> Result<bool, BrowserError> {
        let mut args = json!({ "url": url.as_str() });
        if let Some(title) = short_title(&self.title) {
            args["title"] = title.into();
        }
        if new_tab {
            args["new_tab"] = true.into();
        }
        // `open` drives the group's current (or new) tab, which becomes
        // the one the agent works in.
        self.use_tab(None);
        self.navigate("open", args).await
    }

    fn use_tab(&self, tab: Option<u64>) {
        *self.tab.lock().unwrap_or_else(|e| e.into_inner()) = tab;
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

    async fn click(&self, element_id: u32, label: Option<&str>) -> Result<bool, BrowserError> {
        self.navigate("click", json!({ "id": element_id, "label": label }))
            .await
    }

    async fn type_text(
        &self,
        element_id: u32,
        label: Option<&str>,
        text: &str,
        submit: bool,
    ) -> Result<bool, BrowserError> {
        let args = json!({ "id": element_id, "label": label, "text": text, "submit": submit });
        self.navigate("type", args).await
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
        poll_until(within, || async {
            let reply = self
                .call(
                    "wait_selector",
                    json!({ "selector": selector }),
                    REQUEST_TIMEOUT,
                )
                .await?;
            Ok(page::wait_found(&reply))
        })
        .await
    }

    async fn screenshot(&self, region: Option<Region>) -> Result<Shot, BrowserError> {
        let args = match region {
            Some(Region {
                x,
                y,
                width,
                height,
            }) => json!({ "region": { "x": x, "y": y, "width": width, "height": height } }),
            None => json!({}),
        };
        let answer = self.call("screenshot", args, REQUEST_TIMEOUT).await?;
        // The extension always captures JPEG (its docs/PROTOCOL.md).
        let malformed = BrowserError::Script(ScriptError::Malformed);
        if answer.get("mime").and_then(Value::as_str) != Some("image/jpeg") {
            return Err(malformed);
        }
        let data = answer
            .get("data")
            .and_then(Value::as_str)
            .and_then(|data| BASE64_STANDARD.decode(data).ok())
            .ok_or(malformed)?;
        Ok(Shot {
            mime: "image/jpeg",
            data,
            scroll_y: answer.get("scroll_y").and_then(Value::as_i64),
            image_scale: answer
                .get("image_scale")
                .and_then(Value::as_f64)
                .filter(|scale| scale.is_finite() && *scale > 0.0)
                .unwrap_or(1.0),
        })
    }

    async fn click_at(
        &self,
        element_id: u32,
        label: Option<&str>,
        x: u32,
        y: u32,
    ) -> Result<bool, BrowserError> {
        let args = json!({ "id": element_id, "label": label, "at": { "x": x, "y": y } });
        self.navigate("click", args).await
    }

    async fn type_at(
        &self,
        element_id: u32,
        label: Option<&str>,
        text: &str,
        submit: bool,
        x: u32,
        y: u32,
    ) -> Result<bool, BrowserError> {
        let args = json!({
            "id": element_id,
            "label": label,
            "text": text,
            "submit": submit,
            "at": { "x": x, "y": y },
        });
        self.navigate("type", args).await
    }

    async fn point(&self, x: u32, y: u32) -> Result<Point, BrowserError> {
        let value = self
            .call("point", json!({ "x": x, "y": y }), REQUEST_TIMEOUT)
            .await?;
        Point::from_value(value).map_err(BrowserError::Script)
    }

    async fn tabs(&self) -> Result<Vec<TabInfo>, BrowserError> {
        let answer = self.call("tabs", json!({}), REQUEST_TIMEOUT).await?;
        serde_json::from_value(answer.get("tabs").cloned().unwrap_or_default())
            .map_err(|_| BrowserError::Script(ScriptError::Malformed))
    }

    async fn console(&self) -> Result<Value, BrowserError> {
        self.call("console", json!({}), REQUEST_TIMEOUT).await
    }

    async fn network(&self) -> Result<Value, BrowserError> {
        self.call("network", json!({}), REQUEST_TIMEOUT).await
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
    use crate::native_host::test_support::{TOKEN, handshake_over};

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
                title: String::new(),
                tab: Default::default(),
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
    use crate::native_host::ExtensionStatus;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn request_errors_map_to_what_the_core_tells_the_model() {
        let from = |error| from_request(error, || ExtensionStatus::Disconnected);
        let tool = |code: &str| from(RequestError::Tool(code.into()));
        assert_eq!(
            from_request(RequestError::NotConnected, || ExtensionStatus::NotInstalled),
            BrowserError::NotConnected(ExtensionStatus::NotInstalled)
        );
        assert_eq!(
            from(RequestError::Disconnected),
            BrowserError::NotConnected(ExtensionStatus::Disconnected)
        );
        let away = from(RequestError::Disconnected).for_model();
        assert!(away.contains("extension_not_connected") && away.contains("Chrome"));
        let missing = BrowserError::NotConnected(ExtensionStatus::NotInstalled).for_model();
        assert!(missing.contains("extension_not_installed"), "{missing}");
        assert_eq!(from(RequestError::Timeout), BrowserError::Timeout);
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
                    backend.open(&url, false).await,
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
                    backend.open(&url, false).await.err(),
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
    fn click_and_type_send_the_approved_label_and_answer_the_load() {
        let (out, received) = block_on(with_peer(
            5,
            async |tool, _args| match tool {
                "click" => Ok(json!({"loaded": true})),
                _ => Ok(json!({"loaded": false})),
            },
            async |backend| {
                (
                    backend.click(4, Some("Pay now")).await,
                    backend.click(4, None).await,
                    backend
                        .type_text(2, Some("Email"), "ada@example.com", true)
                        .await,
                )
            },
        ));
        assert_eq!(out, (Ok(true), Ok(true), Ok(false)));
        let sent: Vec<(Value, Value)> = received
            .iter()
            .map(|m| (m["tool"].clone(), m["args"].clone()))
            .collect();
        assert_eq!(
            sent,
            [
                (json!("click"), json!({"id": 4, "label": "Pay now"})),
                (json!("click"), json!({"id": 4, "label": null})),
                (
                    json!("type"),
                    json!({"id": 2, "label": "Email", "text": "ada@example.com", "submit": true})
                ),
            ]
        );
    }

    #[test]
    fn refusals_of_the_page_scripts_and_the_debugger_reach_the_core() {
        let (out, _) = block_on(with_peer(
            1,
            async |tool, _args| match tool {
                "click" => Ok(json!({"error": "covered"})),
                _ => Err("debugger_unavailable".to_string()),
            },
            async |backend| {
                (
                    backend.click(1, Some("Go")).await,
                    backend.type_text(1, None, "x", false).await,
                )
            },
        ));
        assert_eq!(
            out,
            (
                Err(BrowserError::Script(ScriptError::Page("covered".into()))),
                Err(BrowserError::Script(ScriptError::Page(
                    "debugger_unavailable".into()
                ))),
            )
        );
    }

    #[test]
    fn screenshots_arrive_as_jpeg_bytes_of_the_viewport_or_a_region() {
        let (out, received) = block_on(with_peer(
            1,
            async |_tool, args| {
                Ok(if args.get("region").is_some() {
                    json!({"mime": "image/png", "data": "AAAA"})
                } else {
                    json!({"mime": "image/jpeg", "data": "/9j/2w=="})
                })
            },
            async |backend| {
                let region = Region {
                    x: 1,
                    y: 2,
                    width: 30,
                    height: 40,
                };
                (
                    backend
                        .screenshot(None)
                        .await
                        .map(|shot| (shot.mime, shot.data)),
                    backend.screenshot(Some(region)).await.err(),
                )
            },
        ));
        assert_eq!(
            out,
            (
                Ok(("image/jpeg", vec![0xff, 0xd8, 0xff, 0xdb])),
                Some(BrowserError::Script(ScriptError::Malformed)),
            )
        );
        assert_eq!(received[0]["args"], json!({}));
        assert_eq!(
            received[1]["args"],
            json!({"region": {"x": 1, "y": 2, "width": 30, "height": 40}})
        );

        let (out, _) = block_on(with_peer(
            1,
            async |_tool, _args| Ok(json!({"mime": "image/jpeg", "data": "not base64!"})),
            async |backend| backend.screenshot(None).await.err(),
        ));
        assert_eq!(out, Some(BrowserError::Script(ScriptError::Malformed)));
    }

    #[test]
    fn tabs_console_and_network_pass_the_extension_answer_on() {
        let (out, received) = block_on(with_peer(
            1,
            async |tool, _args| {
                Ok(match tool {
                    "tabs" => json!({"tabs": [
                        {"id": 4, "title": "Shop", "host": "shop.example", "current": true}
                    ]}),
                    _ => json!({"tool": tool}),
                })
            },
            async |backend| {
                (
                    backend.tabs().await,
                    backend.console().await,
                    backend.network().await,
                )
            },
        ));
        let shop = TabInfo {
            id: 4,
            title: "Shop".into(),
            host: "shop.example".into(),
            current: true,
        };
        assert_eq!(
            out,
            (
                Ok(vec![shop]),
                Ok(json!({"tool": "console"})),
                Ok(json!({"tool": "network"})),
            )
        );
        let tools: Vec<&Value> = received.iter().map(|m| &m["tool"]).collect();
        assert_eq!(tools, ["tabs", "console", "network"]);
    }

    #[test]
    fn a_chosen_tab_goes_with_every_tool_but_open_and_tabs() {
        let (_, received) = block_on(with_peer(
            3,
            async |tool, _args| {
                Ok(match tool {
                    "open" => json!({"loaded": true}),
                    "tabs" => json!({"tabs": []}),
                    _ => json!({"url": "https://a.example/"}),
                })
            },
            async |backend| {
                let url = tauri::Url::parse("https://a.example/").unwrap();
                backend.use_tab(Some(8));
                backend.current_url().await.unwrap();
                backend.tabs().await.unwrap();
                backend.open(&url, true).await.unwrap();
                backend.current_url().await.unwrap();
            },
        ));
        let sent: Vec<(&Value, &Value)> =
            received.iter().map(|m| (&m["tool"], &m["args"])).collect();
        assert_eq!(
            sent,
            [
                (&json!("current_url"), &json!({"tab": 8})),
                (&json!("tabs"), &json!({})),
                (
                    &json!("open"),
                    &json!({"url": "https://a.example/", "new_tab": true})
                ),
                (&json!("current_url"), &json!({})),
            ],
            "open goes back to the group's current tab"
        );
    }

    #[test]
    fn a_point_click_and_typing_send_the_point_with_the_element() {
        let (out, received) = block_on(with_peer(
            5,
            async |_, _| Ok(json!({"loaded": true})),
            async |backend| {
                (
                    backend.click_at(4, Some("Map"), 130, 90).await,
                    backend.type_at(3, None, "hi", false, 12, 34).await,
                )
            },
        ));
        assert_eq!(out, (Ok(true), Ok(true)));
        assert_eq!(received[0]["tool"], "click");
        assert_eq!(
            received[0]["args"],
            json!({"id": 4, "label": "Map", "at": {"x": 130, "y": 90}})
        );
        assert_eq!(received[1]["tool"], "type");
        assert_eq!(
            received[1]["args"],
            json!({"id": 3, "label": null, "text": "hi", "submit": false, "at": {"x": 12, "y": 34}})
        );
    }

    #[test]
    fn a_point_asks_the_page_at_x_y_and_screenshots_report_the_scroll() {
        let (result, received) = block_on(with_peer(
            3,
            async |tool, _args| {
                Ok(match tool {
                    "point" => json!({
                        "field": {"tag": "button", "label": "Map"},
                        "role": "button",
                        "id": 12,
                        "url": "https://a.example/map",
                        "scroll_y": 40
                    }),
                    _ => json!({
                        "mime": "image/jpeg",
                        "data": "AQID",
                        "scroll_y": 40,
                        "image_scale": 2.0
                    }),
                })
            },
            async |backend| {
                let shot = backend.screenshot(None).await.unwrap();
                let point = backend.point(30, 60).await.unwrap();
                ((shot.scroll_y, shot.image_scale), point)
            },
        ));
        let ((scroll_y, image_scale), point) = result;
        assert_eq!(scroll_y, Some(40));
        assert_eq!(image_scale, 2.0);
        assert_eq!(point.id, 12);
        assert_eq!(point.url, "https://a.example/map");
        assert_eq!(point.scroll_y, 40);
        assert_eq!(point.description.field.label, "Map");
        assert_eq!(received[1]["tool"], "point");
        assert_eq!(received[1]["args"], json!({"x": 30, "y": 60}));
        let (missing, _) = block_on(with_peer(
            3,
            async |_, _| Ok(json!({"field": {"label": "Map"}})),
            async |backend| backend.point(1, 1).await.err(),
        ));
        assert_eq!(missing, Some(BrowserError::Script(ScriptError::Malformed)));
    }

    #[test]
    fn without_an_extension_the_browser_is_unavailable() {
        let hub = Hub::disabled("0.0.0-test".into());
        let backend = ChromeExtension {
            hub: &hub,
            conversation_id: 1,
            title: String::new(),
            tab: Default::default(),
        };
        assert_eq!(
            block_on(backend.read()),
            Err(BrowserError::NotConnected(ExtensionStatus::NotInstalled))
        );
    }

    #[test]
    fn open_names_the_tab_group_after_the_conversation() {
        let long = "Comprar unas botas de montaña impermeables para el viaje de invierno";
        let (_, received) = block_on(with_peer(
            9,
            async |_, _| Ok(json!({"loaded": true})),
            async |backend| {
                let url = tauri::Url::parse("https://a.example/").unwrap();
                let titled = ChromeExtension {
                    hub: backend.hub,
                    conversation_id: 9,
                    title: long.into(),
                    tab: Default::default(),
                };
                titled.open(&url, false).await.unwrap();
            },
        ));
        let title = received[0]["args"]["title"].as_str().unwrap();
        assert!(title.chars().count() <= MAX_GROUP_TITLE_CHARS, "{title}");
        assert!(title.starts_with("Comprar unas botas") && title.ends_with('…'));
        assert_eq!(short_title("Botas"), Some("Botas".to_string()));
        assert_eq!(short_title("   "), None, "no title: the extension names it");
    }
}
