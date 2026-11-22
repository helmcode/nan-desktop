//! The browser backends (D07): WHERE the assistant's browser actions run.
//!
//! The core ([`super::run_model_tool`]) owns every decision: the address
//! rules (`url_policy.rs`), the site, typing and submit gates
//! (`policy.rs`), the approval cards, the read nonce and the label check.
//! A backend only carries out one primitive at a time and reports what the
//! browser shows; the same gates therefore apply whichever backend runs.
//! [`InAppWindow`] is the in-app browser window (phase 1). The browser
//! extension backend plugs in behind the same trait.

use std::future::Future;
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::{AppHandle, Manager, WebviewWindow};

use super::page::{self, Description, ScriptError, ScrollDirection, Snapshot};
use super::screenshot::{self, Shot};
use super::{BrowserError, BrowserState, LABEL, SCREENSHOT_TIMEOUT, SETTLE};

/// Pause between two `wait_selector` checks.
const WAIT_POLL: Duration = Duration::from_millis(250);

/// Run `check` until it answers `true` or `within` has passed: `Ok(true)`
/// as soon as it is found, `Ok(false)` once the deadline is reached, and
/// the first error as is. Shared by every backend's `wait`.
pub(super) async fn poll_until<F, Fut>(within: Duration, mut check: F) -> Result<bool, BrowserError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<bool, BrowserError>>,
{
    let deadline = Instant::now() + within;
    loop {
        if check().await? {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(WAIT_POLL).await;
    }
}

/// A part of the viewport, in CSS pixels (`region` of a screenshot, D18;
/// only the extension backend captures one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// One tab of the conversation's tab group (D24), as the browser reports
/// it. `title` is page content.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
pub struct TabInfo {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub current: bool,
}

/// The element at a point of the page (D21): what the page says it is,
/// the element number it was given, and where the page was then, to
/// compare with the screenshot the point was read from.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub description: Description,
    pub id: u32,
    pub url: String,
    pub scroll_y: i64,
}

impl Point {
    pub fn from_value(value: Value) -> Result<Self, ScriptError> {
        let id = value
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|id| u32::try_from(id).ok());
        let url = value.get("url").and_then(Value::as_str).map(str::to_string);
        let scroll_y = value.get("scroll_y").and_then(Value::as_i64);
        let (Some(id), Some(url), Some(scroll_y)) = (id, url, scroll_y) else {
            return Err(ScriptError::Malformed);
        };
        Ok(Self {
            description: Description::from_value(value)?,
            id,
            url,
            scroll_y,
        })
    }
}

/// One browser the agent can drive. Every method is one primitive; none of
/// them asks the user anything or applies a policy. Methods that may start
/// a navigation answer whether the page finished loading in time.
pub(crate) trait BrowserBackend {
    /// Show `url` (opening the browser when needed) and wait for the load;
    /// `new_tab` opens it in a new tab (D24, only the extension offers it).
    async fn open(&self, url: &tauri::Url, new_tab: bool) -> Result<bool, BrowserError>;
    /// Act in tab `tab` of the conversation from now on (`None`: the
    /// current tab). A browser with a single page has nothing to switch.
    fn use_tab(&self, _tab: Option<u64>) {}
    /// The address the browser shows now, from the browser itself (never
    /// the page's own claim).
    async fn current_url(&self) -> Result<String, BrowserError>;
    /// Read the page.
    async fn read(&self) -> Result<Snapshot, BrowserError>;
    /// Describe element `element_id` for the policy.
    async fn describe(&self, element_id: u32) -> Result<Description, BrowserError>;
    /// Click element `element_id` if its label is still `label` (D16).
    async fn click(&self, element_id: u32, label: Option<&str>) -> Result<bool, BrowserError>;
    /// Type `text` into element `element_id` if its label is still `label`;
    /// `submit` submits its form (the answer is the load only then).
    async fn type_text(
        &self,
        element_id: u32,
        label: Option<&str>,
        text: &str,
        submit: bool,
    ) -> Result<bool, BrowserError>;
    /// `click`, at viewport point (`x`, `y`) of the element instead of its
    /// centre; refused when the element is no longer there (D21;
    /// extension only).
    async fn click_at(
        &self,
        element_id: u32,
        label: Option<&str>,
        x: u32,
        y: u32,
    ) -> Result<bool, BrowserError>;
    /// `type_text` into the element at viewport point (`x`, `y`), refused
    /// when it is no longer there (D21; extension only).
    async fn type_at(
        &self,
        element_id: u32,
        label: Option<&str>,
        text: &str,
        submit: bool,
        x: u32,
        y: u32,
    ) -> Result<bool, BrowserError>;
    /// Scroll and let the page render the new view.
    async fn scroll(&self, direction: ScrollDirection) -> Result<(), BrowserError>;
    /// Go back one page.
    async fn back(&self) -> Result<bool, BrowserError>;
    /// Wait up to `within` for `selector` to match a visible element.
    async fn wait(&self, selector: &str, within: Duration) -> Result<bool, BrowserError>;
    /// Capture the visible page, or only `region` of it.
    async fn screenshot(&self, region: Option<Region>) -> Result<Shot, BrowserError>;
    /// The element at viewport point (`x`, `y`), registered under an
    /// element number (D21; extension only).
    async fn point(&self, x: u32, y: u32) -> Result<Point, BrowserError>;
    /// The tabs the agent may use (D24).
    async fn tabs(&self) -> Result<Vec<TabInfo>, BrowserError>;
    /// Recent console messages of the page (D13).
    async fn console(&self) -> Result<Value, BrowserError>;
    /// Recent network requests of the page (D13).
    async fn network(&self) -> Result<Value, BrowserError>;
}

/// The in-app browser window (phase 1): page scripts through the engine's
/// native evaluation callback, the engine's own snapshot for screenshots.
pub(crate) struct InAppWindow<'a> {
    pub app: &'a AppHandle,
}

impl InAppWindow<'_> {
    fn window(&self) -> Result<WebviewWindow, BrowserError> {
        self.app
            .get_webview_window(LABEL)
            .ok_or(BrowserError::Closed)
    }

    async fn eval(&self, script: String) -> Result<Value, BrowserError> {
        super::eval(&self.window()?, script).await
    }

    fn load_seq(&self) -> u64 {
        self.app.state::<BrowserState>().load_seq()
    }
}

impl BrowserBackend for InAppWindow<'_> {
    async fn open(&self, url: &tauri::Url, _new_tab: bool) -> Result<bool, BrowserError> {
        let seq = self.load_seq();
        super::ensure_window(self.app, url.clone())
            .await
            .map_err(|_| BrowserError::Unavailable)?;
        Ok(super::settle(self.app, seq).await)
    }

    async fn current_url(&self) -> Result<String, BrowserError> {
        let url = self.window()?.url().map_err(|_| BrowserError::Closed)?;
        Ok(url.to_string())
    }

    async fn read(&self) -> Result<Snapshot, BrowserError> {
        let value = self.eval(page::read_script()).await?;
        Snapshot::from_value(value).map_err(BrowserError::Script)
    }

    async fn describe(&self, element_id: u32) -> Result<Description, BrowserError> {
        let value = self.eval(page::describe_script(element_id)).await?;
        Description::from_value(value).map_err(BrowserError::Script)
    }

    async fn click(&self, element_id: u32, label: Option<&str>) -> Result<bool, BrowserError> {
        let seq = self.load_seq();
        self.eval(page::click_script(element_id, label)).await?;
        Ok(super::settle(self.app, seq).await)
    }

    async fn type_text(
        &self,
        element_id: u32,
        label: Option<&str>,
        text: &str,
        submit: bool,
    ) -> Result<bool, BrowserError> {
        let seq = self.load_seq();
        self.eval(page::type_script(element_id, label, text, submit))
            .await?;
        Ok(!submit || super::settle(self.app, seq).await)
    }

    async fn scroll(&self, direction: ScrollDirection) -> Result<(), BrowserError> {
        self.eval(page::scroll_script(direction)).await?;
        tokio::time::sleep(SETTLE).await;
        Ok(())
    }

    async fn back(&self) -> Result<bool, BrowserError> {
        let seq = self.load_seq();
        self.eval(page::back_script()).await?;
        Ok(super::settle(self.app, seq).await)
    }

    async fn wait(&self, selector: &str, within: Duration) -> Result<bool, BrowserError> {
        poll_until(within, || async {
            Ok(page::wait_found(
                &self.eval(page::wait_selector_script(selector)).await?,
            ))
        })
        .await
    }

    async fn screenshot(&self, region: Option<Region>) -> Result<Shot, BrowserError> {
        if region.is_some() {
            return Err(BrowserError::Unsupported(
                "The in-app browser only captures the whole visible page.",
            ));
        }
        let window = self.window()?;
        tokio::time::timeout(SCREENSHOT_TIMEOUT, screenshot::capture(&window))
            .await
            .map_err(|_| BrowserError::Timeout)?
            .map_err(BrowserError::Screenshot)
    }

    async fn click_at(
        &self,
        _element_id: u32,
        _label: Option<&str>,
        _x: u32,
        _y: u32,
    ) -> Result<bool, BrowserError> {
        Err(BrowserError::Unsupported(
            "The in-app browser acts on element numbers only.",
        ))
    }

    async fn type_at(
        &self,
        _element_id: u32,
        _label: Option<&str>,
        _text: &str,
        _submit: bool,
        _x: u32,
        _y: u32,
    ) -> Result<bool, BrowserError> {
        Err(BrowserError::Unsupported(
            "The in-app browser acts on element numbers only.",
        ))
    }

    async fn point(&self, _x: u32, _y: u32) -> Result<Point, BrowserError> {
        Err(BrowserError::Unsupported(
            "The in-app browser acts on element numbers only.",
        ))
    }

    async fn tabs(&self) -> Result<Vec<TabInfo>, BrowserError> {
        Err(BrowserError::Unsupported(
            "The in-app browser has a single page and no tabs.",
        ))
    }

    async fn console(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported(
            "The in-app browser does not report the page's console.",
        ))
    }

    async fn network(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported(
            "The in-app browser does not report the page's network requests.",
        ))
    }
}
