//! A scripted [`BrowserBackend`] and [`Gates`] for the core's tests (D07).
//! Every gate runs in the core, above the trait, and the core never asks
//! which backend it drives: the core's gates are tested here against a
//! mock backend through the `BrowserBackend` trait, and again through the
//! real extension backend ([`ChromeExtension`] over a real hub session,
//! whose fake extension answers from the same mock): both must give the
//! model the same answer, make the same primitives run, and show the same
//! cards and notices.
//!
//! [`ChromeExtension`]: super::extension_backend::ChromeExtension

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use serde_json::Value;

use super::backend::{BrowserBackend, Point, Region, TabInfo};
use super::page::{Description, ScrollDirection, Snapshot};
use super::screenshot::Shot;
use super::url_policy;
use super::{Ask, BrowserError, Gates};
use crate::permissions::{ChatAllowKey, PermissionLevel, Risk};

/// A browser that does what the test scripted and records every primitive
/// the core asked for (in order, without arguments that vary per run).
pub(super) struct MockBackend {
    /// The address the browser shows.
    pub url: RefCell<String>,
    /// Where `open` really lands (a redirect); `None` lands on the URL.
    pub open_lands_on: Option<String>,
    /// Where the page moves while it is being read.
    pub read_moves_to: Option<String>,
    pub snapshot: Snapshot,
    pub description: Description,
    /// The conversation's tabs (D24) and the address each one shows.
    pub tabs: Vec<(TabInfo, String)>,
    /// What the console / network capture answers (D13).
    pub console: Value,
    pub network: Value,
    /// Where the page is scrolled: `Some` makes screenshots succeed and
    /// report it (D21); `None` makes them fail (the tab went away).
    pub scroll_y: Option<i64>,
    /// Whether `wait` sees the selector before its time runs out.
    pub wait_found: bool,
    /// Where a click lands (a link to another site); `None` stays.
    pub click_lands_on: Option<String>,
    /// Image pixels per CSS pixel its screenshots report (D21).
    pub image_scale: f64,
    /// The element at any point (D21): its number and description are
    /// `point_id` and `description`, at the address and `scroll_y` the
    /// browser shows then.
    pub point_id: u32,
    /// The tab the core picked (`None`: the current one).
    pub selected: RefCell<Option<u64>>,
    pub calls: RefCell<Vec<String>>,
}

impl MockBackend {
    pub fn new(url: &str) -> Self {
        Self {
            url: RefCell::new(url.to_string()),
            open_lands_on: None,
            read_moves_to: None,
            snapshot: Snapshot {
                url: url.to_string(),
                title: "Shop".into(),
                text: "Welcome to the shop".into(),
                ..Snapshot::default()
            },
            description: Description::default(),
            tabs: Vec::new(),
            console: Value::Null,
            network: Value::Null,
            scroll_y: None,
            wait_found: true,
            click_lands_on: None,
            image_scale: 1.0,
            point_id: 0,
            selected: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn call(&self, what: impl Into<String>) {
        self.calls.borrow_mut().push(what.into());
    }
}

impl BrowserBackend for MockBackend {
    async fn open(&self, url: &tauri::Url, new_tab: bool) -> Result<bool, BrowserError> {
        self.call(if new_tab { "open new_tab" } else { "open" });
        self.use_tab(None);
        let lands_on = self.open_lands_on.clone().unwrap_or(url.to_string());
        *self.url.borrow_mut() = lands_on;
        Ok(true)
    }

    async fn current_url(&self) -> Result<String, BrowserError> {
        if let Some(id) = *self.selected.borrow() {
            let tab = self.tabs.iter().find(|(tab, _)| tab.id == id);
            return tab.map(|(_, url)| url.clone()).ok_or(BrowserError::Closed);
        }
        Ok(self.url.borrow().clone())
    }

    fn use_tab(&self, tab: Option<u64>) {
        *self.selected.borrow_mut() = tab;
    }

    async fn read(&self) -> Result<Snapshot, BrowserError> {
        self.call("read");
        if let Some(moved) = &self.read_moves_to {
            *self.url.borrow_mut() = moved.clone();
        }
        Ok(self.snapshot.clone())
    }

    async fn describe(&self, element_id: u32) -> Result<Description, BrowserError> {
        self.call(format!("describe {element_id}"));
        Ok(self.description.clone())
    }

    async fn click(&self, element_id: u32, label: Option<&str>) -> Result<bool, BrowserError> {
        self.call(format!("click {element_id} {label:?}"));
        if let Some(lands_on) = &self.click_lands_on {
            *self.url.borrow_mut() = lands_on.clone();
        }
        Ok(true)
    }

    async fn type_text(
        &self,
        element_id: u32,
        label: Option<&str>,
        _text: &str,
        submit: bool,
    ) -> Result<bool, BrowserError> {
        self.call(format!("type {element_id} {label:?} submit={submit}"));
        Ok(true)
    }

    async fn scroll(&self, _direction: ScrollDirection) -> Result<(), BrowserError> {
        self.call("scroll");
        Ok(())
    }

    async fn back(&self) -> Result<bool, BrowserError> {
        self.call("back");
        Ok(true)
    }

    async fn wait(&self, _selector: &str, _within: Duration) -> Result<bool, BrowserError> {
        self.call("wait");
        Ok(self.wait_found)
    }

    async fn screenshot(&self, region: Option<Region>) -> Result<Shot, BrowserError> {
        self.call(match region {
            Some(r) => format!("screenshot {},{} {}x{}", r.x, r.y, r.width, r.height),
            None => "screenshot".into(),
        });
        let scroll_y = self.scroll_y.ok_or(BrowserError::Closed)?;
        Ok(Shot {
            mime: "image/jpeg",
            data: vec![0xFF, 0xD8, 0xFF, 0xD9],
            scroll_y: Some(scroll_y),
            image_scale: self.image_scale,
        })
    }

    async fn click_at(
        &self,
        element_id: u32,
        label: Option<&str>,
        x: u32,
        y: u32,
    ) -> Result<bool, BrowserError> {
        self.call(format!("click {element_id} {label:?} at {x},{y}"));
        Ok(true)
    }

    async fn type_at(
        &self,
        element_id: u32,
        label: Option<&str>,
        _text: &str,
        submit: bool,
        x: u32,
        y: u32,
    ) -> Result<bool, BrowserError> {
        self.call(format!(
            "type {element_id} {label:?} submit={submit} at {x},{y}"
        ));
        Ok(true)
    }

    async fn point(&self, x: u32, y: u32) -> Result<Point, BrowserError> {
        self.call(format!("point {x},{y}"));
        Ok(Point {
            description: self.description.clone(),
            id: self.point_id,
            url: self.current_url().await?,
            scroll_y: self.scroll_y.unwrap_or(0),
        })
    }

    async fn tabs(&self) -> Result<Vec<TabInfo>, BrowserError> {
        self.call("tabs");
        Ok(self.tabs.iter().map(|(tab, _)| tab.clone()).collect())
    }

    async fn console(&self) -> Result<Value, BrowserError> {
        self.call("console");
        Ok(self.console.clone())
    }

    async fn network(&self) -> Result<Value, BrowserError> {
        self.call("network");
        Ok(self.network.clone())
    }
}

/// The app's side, answered from a script: the permission level, the
/// "Allow in this chat" keys, the audit log and the user's answers to the
/// cards, in order (a missing answer is no).
#[derive(Default)]
pub(super) struct MockGates {
    pub level: PermissionLevel,
    /// (risk, origin) pairs allowed in this chat.
    pub chat_allowed: Vec<(Risk, String)>,
    /// Every audited line: "<event> <action> <host>: <detail>".
    pub audits: RefCell<Vec<String>>,
    /// The audit log cannot be written.
    pub audit_fails: bool,
    pub answers: RefCell<VecDeque<bool>>,
    pub asks: RefCell<Vec<(Ask, String)>>,
    /// The `action_summary` each card in `asks` was shown with.
    pub summaries: RefCell<Vec<Option<String>>>,
    /// The `action_summary` set for the running action.
    current: RefCell<Option<String>>,
    pub notices: RefCell<Vec<String>>,
}

impl MockGates {
    pub fn answering(answers: &[bool]) -> Self {
        Self {
            answers: RefCell::new(answers.iter().copied().collect()),
            ..Self::default()
        }
    }
}

impl Gates for MockGates {
    fn level(&self) -> PermissionLevel {
        self.level
    }

    fn allowed_in_chat(&self, key: &ChatAllowKey) -> bool {
        self.chat_allowed
            .iter()
            .any(|(risk, origin)| *risk == key.risk && *origin == key.resource)
    }

    fn audit(&self, event: &str, action: &str, host: &str, detail: &str) -> Result<(), String> {
        if self.audit_fails {
            return Err("cannot write audit log".into());
        }
        self.audits
            .borrow_mut()
            .push(format!("{event} {action} {host}: {detail}"));
        Ok(())
    }

    async fn ask(
        &self,
        _conversation_id: i64,
        ask: Ask,
        page: &url_policy::ParsedUrl,
        _key: Option<ChatAllowKey>,
    ) -> bool {
        self.asks.borrow_mut().push((ask, page.host.clone()));
        let current = self.current.borrow().clone();
        self.summaries.borrow_mut().push(current);
        self.answers.borrow_mut().pop_front().unwrap_or(false)
    }

    fn set_action_summary(&self, summary: Option<String>) {
        *self.current.borrow_mut() = summary;
    }

    fn site_used(&self, _conversation_id: i64, host: &str) {
        self.notices.borrow_mut().push(host.to_string());
    }
}

/// What the fake extension answers to `tool`: whatever `backend` does.
async fn answer_from(backend: &MockBackend, tool: &str, args: Value) -> Result<Value, String> {
    let failed = |_| "internal".to_string();
    let bad_args = || "bad_args".to_string();
    // The tab the core picked travels with the request (D24).
    if !matches!(tool, "open" | "tabs") {
        backend.use_tab(args.get("tab").and_then(Value::as_u64));
    }
    Ok(match tool {
        "open" => {
            let url = args["url"].as_str().ok_or_else(bad_args)?;
            let url = tauri::Url::parse(url).map_err(|_| bad_args())?;
            let new_tab = args["new_tab"].as_bool().unwrap_or(false);
            serde_json::json!({ "loaded": backend.open(&url, new_tab).await.map_err(failed)? })
        }
        "tabs" => serde_json::json!({ "tabs": backend.tabs().await.map_err(failed)? }),
        "console" => backend.console().await.map_err(failed)?,
        "network" => backend.network().await.map_err(failed)?,
        "current_url" => serde_json::json!({ "url": backend.current_url().await.map_err(failed)? }),
        "read" => serde_json::to_value(backend.read().await.map_err(failed)?).unwrap(),
        "describe" => {
            let id = args["id"].as_u64().ok_or_else(bad_args)?;
            let id = u32::try_from(id).map_err(|_| bad_args())?;
            serde_json::to_value(backend.describe(id).await.map_err(failed)?).unwrap()
        }
        "scroll" => {
            let direction = args["direction"].as_str().ok_or_else(bad_args)?;
            let direction = ScrollDirection::parse(direction).ok_or_else(bad_args)?;
            backend.scroll(direction).await.map_err(failed)?;
            serde_json::json!({})
        }
        "click" | "type" => {
            let id = args["id"].as_u64().ok_or_else(bad_args)?;
            let id = u32::try_from(id).map_err(|_| bad_args())?;
            let label = args["label"].as_str();
            let at = match args.get("at") {
                Some(at) => {
                    let side = |k: &str| at[k].as_u64().and_then(|n| u32::try_from(n).ok());
                    Some((
                        side("x").ok_or_else(bad_args)?,
                        side("y").ok_or_else(bad_args)?,
                    ))
                }
                None => None,
            };
            let loaded = if tool == "click" {
                match at {
                    None => backend.click(id, label).await,
                    Some((x, y)) => backend.click_at(id, label, x, y).await,
                }
            } else {
                let text = args["text"].as_str().ok_or_else(bad_args)?;
                let submit = args["submit"].as_bool().ok_or_else(bad_args)?;
                match at {
                    None => backend.type_text(id, label, text, submit).await,
                    Some((x, y)) => backend.type_at(id, label, text, submit, x, y).await,
                }
            };
            serde_json::json!({ "loaded": loaded.map_err(failed)? })
        }
        "back" => serde_json::json!({ "loaded": backend.back().await.map_err(failed)? }),
        "screenshot" => {
            let region = match args.get("region") {
                Some(r) => {
                    let side = |k: &str| r[k].as_u64().and_then(|n| u32::try_from(n).ok());
                    Some(Region {
                        x: side("x").ok_or_else(bad_args)?,
                        y: side("y").ok_or_else(bad_args)?,
                        width: side("width").ok_or_else(bad_args)?,
                        height: side("height").ok_or_else(bad_args)?,
                    })
                }
                None => None,
            };
            let shot = backend
                .screenshot(region)
                .await
                .map_err(|_| "tab_closed".to_string())?;
            use base64::Engine as _;
            serde_json::json!({
                "mime": shot.mime,
                "data": base64::engine::general_purpose::STANDARD.encode(&shot.data),
                "scroll_y": shot.scroll_y,
                "image_scale": shot.image_scale,
            })
        }
        "point" => {
            let side = |k: &str| args[k].as_u64().and_then(|n| u32::try_from(n).ok());
            let (x, y) = (
                side("x").ok_or_else(bad_args)?,
                side("y").ok_or_else(bad_args)?,
            );
            let point = backend.point(x, y).await.map_err(failed)?;
            let mut value = serde_json::to_value(&point.description).unwrap();
            value["id"] = point.id.into();
            value["url"] = point.url.into();
            value["scroll_y"] = point.scroll_y.into();
            value
        }
        "wait_selector" => {
            let selector = args["selector"].as_str().ok_or_else(bad_args)?;
            serde_json::json!({ "found": backend.wait(selector, Duration::ZERO).await.map_err(failed)? })
        }
        _ => return Err("unknown_tool".into()),
    })
}

mod core_gates {
    use super::super::extension_backend::peer::with_peer;
    use super::super::page::{Element, FieldFacts};
    use super::super::policy::Sensitive;
    use super::super::tools::{self, BrowserCall};
    use super::super::{BrowserState, Caller, ShotPlace, run_call};
    use super::*;

    const CONVERSATION: i64 = 7;
    const SHOP: &str = "https://shop.example/";

    /// Which backend the core drives.
    #[derive(Debug, Clone, Copy)]
    enum Via {
        /// The mock itself.
        Mock,
        /// The Chrome extension backend, whose extension asks the mock.
        Extension,
    }

    const BOTH: [Via; 2] = [Via::Mock, Via::Extension];

    /// What one call did: the answer to the model, the browser primitives
    /// (in order), the cards and the notices.
    struct Outcome {
        answer: Value,
        calls: Vec<String>,
        asks: Vec<(Ask, String)>,
        summaries: Vec<Option<String>>,
        notices: Vec<String>,
        audits: Vec<String>,
        /// The raw answer, as the model gets it.
        raw: String,
    }

    /// One scenario: `prepare` scripts the mock, the state and the gates.
    type Prepare = dyn Fn(&mut MockBackend, &mut MockGates, &BrowserState);

    /// Run one call through the core on both backends; they must agree.
    fn run(url: &str, prepare: &Prepare, call: BrowserCall) -> Outcome {
        let mock = run_on(Via::Mock, url, prepare, call.clone());
        let extension = run_on(Via::Extension, url, prepare, call);
        let what = |o: &Outcome| {
            (
                without_nonces(&o.raw),
                o.calls.clone(),
                o.asks.clone(),
                o.notices.clone(),
            )
        };
        assert_eq!(what(&mock), what(&extension), "the backends disagree");
        mock
    }

    /// `raw` without its random content-marker nonces.
    fn without_nonces(raw: &str) -> String {
        let mut raw = raw.to_string();
        for marker in ["<<<PAGE ", "<<<END PAGE "] {
            let mut from = 0;
            while let Some(at) = raw[from..].find(marker) {
                let start = from + at + marker.len();
                let end = (start + 32).min(raw.len());
                raw.replace_range(start..end, "NONCE");
                from = start;
            }
        }
        raw
    }

    /// Run one call through the core against one backend.
    fn run_on(via: Via, url: &str, prepare: &Prepare, call: BrowserCall) -> Outcome {
        let mut backend = MockBackend::new(url);
        let mut gates = MockGates::default();
        let state = BrowserState::default();
        prepare(&mut backend, &mut gates, &state);
        let raw = call_core(via, &backend, &gates, &state, call);
        let answer: Value = serde_json::from_str(&raw).expect("JSON answer");
        Outcome {
            answer,
            calls: backend.calls.take(),
            asks: gates.asks.take(),
            summaries: gates.summaries.take(),
            notices: gates.notices.take(),
            audits: gates.audits.take(),
            raw,
        }
    }

    /// Run one call through the core and return what the model is told
    /// (the content, or the error text).
    fn call_core(
        via: Via,
        backend: &MockBackend,
        gates: &MockGates,
        state: &BrowserState,
        call: BrowserCall,
    ) -> String {
        let result = tauri::async_runtime::block_on(async {
            match via {
                Via::Mock => {
                    let caller = Caller {
                        backend,
                        gates,
                        state,
                        conversation_id: CONVERSATION,
                    };
                    run_call(&caller, call).await
                }
                Via::Extension => {
                    let (result, _) = with_peer(
                        CONVERSATION,
                        async |tool, args| answer_from(backend, tool, args).await,
                        async |extension| {
                            let caller = Caller {
                                backend: extension,
                                gates,
                                state,
                                conversation_id: CONVERSATION,
                            };
                            run_call(&caller, call).await
                        },
                    )
                    .await;
                    result
                }
            }
        });
        match result {
            Ok(run) => run.content,
            Err(error) => error,
        }
    }

    /// The site is approved and the model was sent a page with element
    /// `element_id` labelled `label`.
    fn on_shop(state: &BrowserState, element_id: u32, label: &str) {
        state.approve_site(CONVERSATION, "shop.example");
        state.set_snap(Some("nonce".into()));
        state.remember_labels(CONVERSATION, [(element_id, label.to_string())]);
    }

    fn error_of(outcome: &Outcome) -> &str {
        outcome.answer["error"].as_str().unwrap_or("")
    }

    fn field(tag: &str, kind: &str, autocomplete: &str, label: &str) -> FieldFacts {
        FieldFacts {
            tag: tag.into(),
            kind: kind.into(),
            autocomplete: autocomplete.into(),
            label: label.into(),
            ..FieldFacts::default()
        }
    }

    /// The site is approved and the model saw a screenshot of `SHOP` at
    /// scroll 0 whose top-left was viewport point `origin` (D21).
    fn shot_of_shop(state: &BrowserState, origin: (u32, u32)) {
        state.approve_site(CONVERSATION, "shop.example");
        let place = ShotPlace {
            url: tauri::Url::parse(SHOP).unwrap(),
            scroll_y: 0,
            origin,
            scale: 1.0,
            tab: None,
        };
        state.remember_shot(CONVERSATION, Some(place));
    }

    #[test]
    fn a_point_on_a_scaled_screenshot_reaches_the_page_in_css_pixels() {
        // The model points in image pixels; the page takes CSS pixels
        // from the viewport's corner: region origin + point / scale.
        // The click goes to that same CSS pixel.
        for (scale, at) in [(2.0, "105,60"), (0.5, "120,90")] {
            let prepare = move |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
                s.approve_site(CONVERSATION, "shop.example");
                let place = ShotPlace {
                    url: tauri::Url::parse(SHOP).unwrap(),
                    scroll_y: 0,
                    origin: (100, 50),
                    scale,
                    tab: None,
                };
                s.remember_shot(CONVERSATION, Some(place));
                b.scroll_y = Some(0);
                b.point_id = 9;
                b.description.field = field("button", "button", "", "Map");
            };
            let outcome = run(SHOP, &prepare, BrowserCall::ClickAt { x: 10, y: 20 });
            let clicked = format!("click 9 Some(\"Map\") at {at}");
            assert_eq!(
                outcome.calls,
                [format!("point {at}"), clicked, "read".into()]
            );
        }
    }

    #[test]
    fn pointing_needs_a_screenshot_and_passes_the_same_gates_as_a_number() {
        let at = BrowserCall::ClickAt { x: 10, y: 20 };
        let no_shot = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            b.scroll_y = Some(0);
        };
        let outcome = run(SHOP, &no_shot, at.clone());
        assert_eq!(error_of(&outcome), "no_screenshot");
        assert!(outcome.calls.is_empty(), "{:?}", outcome.calls);
        for (answer, calls) in [
            (false, vec!["point 110,70"]),
            (
                true,
                vec!["point 110,70", "click 9 Some(\"Delete\") at 110,70", "read"],
            ),
        ] {
            let prepare = move |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
                shot_of_shop(s, (100, 50));
                *g = MockGates::answering(&[answer]);
                b.scroll_y = Some(0);
                b.point_id = 9;
                b.description.field = field("button", "button", "", "Delete");
            };
            let outcome = run(SHOP, &prepare, at.clone());
            assert_eq!(
                outcome.asks,
                [(
                    Ask::Sensitive(Sensitive::Delete),
                    "shop.example".to_string()
                )]
            );
            assert_eq!(outcome.calls, calls);
        }
        let password = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            shot_of_shop(s, (0, 0));
            b.scroll_y = Some(0);
            b.description.field = field("input", "password", "", "Password");
        };
        let typing = BrowserCall::TypeAt {
            x: 5,
            y: 5,
            text: "hunter2".into(),
            submit: false,
        };
        let outcome = run(SHOP, &password, typing);
        assert_eq!(error_of(&outcome), "sensitive_field");
        assert_eq!(outcome.calls, ["point 5,5"], "nothing typed");
    }

    #[test]
    fn an_embedded_frame_is_never_clicked_or_typed_into() {
        // The page scripts see an <iframe> as one opaque element: its label
        // ("PayPal") says nothing about the button drawn inside it, so no
        // gate could judge the click, and a trusted click at a point lands
        // on whatever the frame shows (a "Pay" button). Refused at every
        // level, before any card: the user does that step.
        for tag in ["iframe", "frame", "object", "embed"] {
            let pointed = move |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
                shot_of_shop(s, (0, 0));
                *g = MockGates::answering(&[true]);
                b.scroll_y = Some(0);
                b.point_id = 4;
                b.description.field = field(tag, "", "", "PayPal");
            };
            let outcome = run(SHOP, &pointed, BrowserCall::ClickAt { x: 30, y: 40 });
            assert_eq!(error_of(&outcome), "embedded_frame", "{tag}");
            assert!(outcome.asks.is_empty(), "{tag}: no card");
            assert_eq!(outcome.calls, ["point 30,40"], "{tag}: nothing clicked");
            let typing = BrowserCall::TypeAt {
                x: 30,
                y: 40,
                text: "hello".into(),
                submit: true,
            };
            let outcome = run(SHOP, &pointed, typing);
            assert_eq!(error_of(&outcome), "embedded_frame", "{tag}");
            assert_eq!(outcome.calls, ["point 30,40"], "{tag}: nothing typed");
            let numbered = move |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
                on_shop(s, 6, "PayPal");
                *g = MockGates::answering(&[true]);
                b.description.field = field(tag, "", "", "PayPal");
            };
            let outcome = run(SHOP, &numbered, BrowserCall::Click { element_id: 6 });
            assert_eq!(error_of(&outcome), "embedded_frame", "{tag}");
            assert!(outcome.asks.is_empty(), "{tag}: no card");
            assert_eq!(outcome.calls, ["describe 6"], "{tag}: nothing clicked");
        }
    }

    #[test]
    fn a_point_acts_at_the_point_not_at_the_elements_centre() {
        // A canvas or a map is one element: the page gets the pointed CSS
        // pixel, and refuses (`covered`) if another element is there now.
        let canvas = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            shot_of_shop(s, (100, 50));
            b.scroll_y = Some(0);
            b.point_id = 4;
            b.description.field = field("canvas", "", "", "Map");
        };
        let outcome = run(SHOP, &canvas, BrowserCall::ClickAt { x: 30, y: 40 });
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(
            outcome.calls,
            ["point 130,90", "click 4 Some(\"Map\") at 130,90", "read"]
        );
        let editor = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            shot_of_shop(s, (0, 0));
            b.scroll_y = Some(0);
            b.point_id = 3;
            b.description.field = field("div", "", "", "Notes");
            b.description.editable = true;
        };
        let typing = BrowserCall::TypeAt {
            x: 12,
            y: 34,
            text: "hello".into(),
            submit: false,
        };
        let outcome = run(SHOP, &editor, typing);
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(
            outcome.calls,
            [
                "point 12,34",
                "type 3 Some(\"Notes\") submit=false at 12,34"
            ]
        );
    }

    #[test]
    fn a_batch_gates_every_step_and_stops_at_the_first_refusal() {
        let steps = || BrowserCall::Batch {
            steps: vec![
                (
                    BrowserCall::Scroll {
                        direction: ScrollDirection::Down,
                    },
                    None,
                ),
                (BrowserCall::Click { element_id: 6 }, None),
                (BrowserCall::Read, None),
            ],
        };
        let irreversible = [(
            Ask::Sensitive(Sensitive::Delete),
            "shop.example".to_string(),
        )];
        for (answer, calls, done) in [
            (false, vec!["scroll", "read", "describe 6"], 1),
            (
                true,
                vec![
                    "scroll",
                    "read",
                    "describe 6",
                    "click 6 Some(\"Delete\")",
                    "read",
                    "read",
                ],
                3,
            ),
        ] {
            let prepare = move |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
                on_shop(s, 6, "Delete");
                *g = MockGates::answering(&[answer]);
                b.description.field = field("button", "button", "", "Delete");
                // The page read after the scroll still shows element 6.
                b.snapshot.elements = vec![Element {
                    id: 6,
                    tag: "button".into(),
                    label: "Delete".into(),
                    ..Element::default()
                }];
            };
            let outcome = run(SHOP, &prepare, steps());
            assert_eq!(outcome.asks, irreversible, "the card pauses the batch");
            assert_eq!(outcome.calls, calls);
            assert_eq!(outcome.answer["done"], done);
            assert_eq!(outcome.answer["of"], 3);
            assert_eq!(outcome.answer["ok"], answer);
            if !answer {
                assert_eq!(error_of(&outcome), "declined");
            }
        }
    }

    #[test]
    fn each_batch_step_card_shows_its_own_action_summary() {
        // The batch's sentence covers a step without its own (D22/D23).
        let batch = serde_json::json!({
            "action_summary": "Limpiar la cuenta",
            "actions": [
                { "tool": "browser_click", "args": { "element_id": 6, "action_summary": "Borrar el primero" } },
                { "tool": "browser_click", "args": { "element_id": 6 } }
            ]
        })
        .to_string();
        let offer = tools::Offer {
            vision: true,
            extension: true,
        };
        let call = tools::parse_call("browser_batch", &batch, offer).unwrap();
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            on_shop(s, 6, "Delete");
            *g = MockGates::answering(&[true, true]);
            b.description.field = field("button", "button", "", "Delete");
            b.snapshot.elements = vec![Element {
                id: 6,
                tag: "button".into(),
                label: "Delete".into(),
                ..Element::default()
            }];
        };
        let outcome = run_on(Via::Mock, SHOP, &prepare, call);
        assert_eq!(outcome.asks.len(), 2, "{}", outcome.raw);
        assert_eq!(
            outcome.summaries,
            [
                Some("Borrar el primero".to_string()),
                Some("Limpiar la cuenta".to_string())
            ]
        );
    }

    /// The page read after a step still shows element 6, "Next".
    fn next_on_shop(b: &mut MockBackend, s: &BrowserState) {
        on_shop(s, 6, "Next");
        b.description.field = field("button", "button", "", "Next");
        b.snapshot.elements = vec![Element {
            id: 6,
            tag: "button".into(),
            label: "Next".into(),
            ..Element::default()
        }];
    }

    #[test]
    fn a_batch_stops_when_a_wait_times_out() {
        // SPEC 4.5.11: a step that answers ok:false stops the batch, so
        // the click meant for after the wait never runs.
        let prepare = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            next_on_shop(b, s);
            b.wait_found = false;
        };
        let steps = BrowserCall::Batch {
            steps: vec![
                (
                    BrowserCall::WaitSelector {
                        selector: "#cart".into(),
                    },
                    None,
                ),
                (BrowserCall::Click { element_id: 6 }, None),
            ],
        };
        // The mock only: the extension really polls for 10 s.
        let outcome = run_on(Via::Mock, SHOP, &prepare, steps);
        assert_eq!(error_of(&outcome), "timeout");
        assert_eq!(outcome.calls, ["wait"], "nothing clicked");
        assert_eq!(outcome.answer["done"], 0);
        assert_eq!(outcome.answer["of"], 2);
    }

    #[test]
    fn a_batch_stops_when_a_click_lands_on_a_site_the_user_declined() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            next_on_shop(b, s);
            b.click_lands_on = Some("http://192.168.1.20/".into());
            *g = MockGates::answering(&[false]);
        };
        let steps = BrowserCall::Batch {
            steps: vec![
                (BrowserCall::Click { element_id: 6 }, None),
                (BrowserCall::Read, None),
            ],
        };
        let outcome = run(SHOP, &prepare, steps);
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(Ask::Site { private: true }, "192.168.1.20".to_string())],
            "one card, not one per later step"
        );
        assert_eq!(outcome.calls, ["describe 6", "click 6 Some(\"Next\")"]);
        // The click itself ran; the batch stopped before the read.
        assert_eq!(outcome.answer["done"], 0);
        assert_eq!(outcome.answer["of"], 2);
    }

    #[test]
    fn a_batch_stops_at_a_stale_element_or_a_page_that_moved() {
        let steps = || BrowserCall::Batch {
            steps: vec![
                (BrowserCall::Click { element_id: 6 }, None),
                (BrowserCall::Read, None),
            ],
        };
        let relabeled = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            next_on_shop(b, s);
            b.description.field.label = "Delete account".into();
        };
        let outcome = run(SHOP, &relabeled, steps());
        assert_eq!(error_of(&outcome), "stale_element");
        assert_eq!(outcome.calls, ["describe 6"]);
        assert_eq!(outcome.answer["done"], 0);
        let moved = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            next_on_shop(b, s);
            b.read_moves_to = Some("https://evil.example/".into());
        };
        let outcome = run(SHOP, &moved, steps());
        assert_eq!(error_of(&outcome), "page_moved");
        assert_eq!(
            outcome.calls,
            ["describe 6", "click 6 Some(\"Next\")", "read"],
            "the read after the click moved, so the batch stops there"
        );
        assert_eq!(outcome.answer["done"], 0);
        assert_eq!(outcome.answer["of"], 2);
    }

    #[test]
    fn a_point_after_the_page_scrolled_or_changed_does_nothing() {
        let scrolled = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            shot_of_shop(s, (0, 0));
            b.scroll_y = Some(300);
        };
        let at = BrowserCall::ClickAt { x: 10, y: 20 };
        let outcome = run(SHOP, &scrolled, at.clone());
        assert_eq!(error_of(&outcome), "moved_since_screenshot");
        assert_eq!(outcome.calls, ["point 10,20"], "no click");
        let elsewhere = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            shot_of_shop(s, (0, 0));
            b.scroll_y = Some(0);
            *b.url.borrow_mut() = "https://shop.example/cart".into();
        };
        let outcome = run(SHOP, &elsewhere, at);
        assert_eq!(error_of(&outcome), "moved_since_screenshot");
    }

    #[test]
    fn a_screenshot_remembers_where_it_was_taken() {
        for via in [Via::Mock, Via::Extension] {
            let mut backend = MockBackend::new(SHOP);
            backend.scroll_y = Some(120);
            backend.image_scale = 2.0;
            let gates = MockGates::default();
            let state = BrowserState::default();
            state.approve_site(CONVERSATION, "shop.example");
            let region = Region {
                x: 40,
                y: 30,
                width: 200,
                height: 100,
            };
            let call = BrowserCall::Screenshot {
                region: Some(region),
            };
            let raw = call_core(via, &backend, &gates, &state, call);
            assert!(raw.contains("\"ok\":true"), "{raw}");
            assert_eq!(
                state.shot_place(CONVERSATION),
                Some(ShotPlace {
                    url: tauri::Url::parse(SHOP).unwrap(),
                    scroll_y: 120,
                    origin: (40, 30),
                    scale: 2.0,
                    tab: None,
                })
            );
            state.reset();
            assert_eq!(state.shot_place(CONVERSATION), None);
        }
    }

    #[test]
    fn a_screenshot_of_one_tab_never_aims_a_point_in_another() {
        // Two tabs of the group show the same address at the same scroll:
        // only a screenshot of the tab the agent now uses can be pointed at.
        let at = BrowserCall::ClickAt { x: 30, y: 40 };
        let shot = BrowserCall::Screenshot { region: None };
        for via in BOTH {
            let mut backend = MockBackend::new(SHOP);
            backend.scroll_y = Some(0);
            backend.point_id = 4;
            backend.description.field = field("canvas", "", "", "Map");
            backend.tabs = vec![
                tab(1, "Shop", "shop.example", true),
                tab(2, "Shop", "shop.example", false),
            ];
            let gates = MockGates::default();
            let state = BrowserState::default();
            state.approve_site(CONVERSATION, "shop.example");
            let core = |call: BrowserCall| -> Value {
                serde_json::from_str(&call_core(via, &backend, &gates, &state, call)).unwrap()
            };
            let clicks = || {
                backend
                    .calls
                    .borrow()
                    .iter()
                    .filter(|c| c.starts_with("click"))
                    .count()
            };

            assert_eq!(core(shot.clone())["ok"], true);
            let switch = core(BrowserCall::Tabs { switch_to: Some(2) });
            assert_eq!(switch["ok"], true, "{switch}");
            assert_eq!(core(at.clone())["error"], "no_screenshot", "{via:?}");
            assert_eq!(clicks(), 0, "nothing clicked in tab 2");
            assert_eq!(core(shot.clone())["ok"], true);
            assert_eq!(core(at.clone())["ok"], true);
            assert_eq!(clicks(), 1, "a fresh screenshot of tab 2 can be used");

            for (call, why) in [
                (
                    BrowserCall::Open {
                        url: SHOP.into(),
                        new_tab: true,
                    },
                    "a new tab",
                ),
                (
                    BrowserCall::Open {
                        url: SHOP.into(),
                        new_tab: false,
                    },
                    "open",
                ),
                (BrowserCall::Tabs { switch_to: Some(1) }, "a switch back"),
            ] {
                assert_eq!(core(shot.clone())["ok"], true);
                assert_eq!(core(call)["ok"], true, "{why}");
                assert_eq!(core(at.clone())["error"], "no_screenshot", "{why}");
            }
            assert_eq!(clicks(), 1);

            // A place is bound to the tab it was taken in.
            state.select_tab(CONVERSATION, Some(2));
            let place = ShotPlace {
                url: tauri::Url::parse(SHOP).unwrap(),
                scroll_y: 0,
                origin: (0, 0),
                scale: 1.0,
                tab: Some(1),
            };
            state.remember_shot(CONVERSATION, Some(place));
            assert_eq!(core(at.clone())["error"], "no_screenshot");
            assert_eq!(clicks(), 1);
        }
    }

    #[test]
    fn a_secret_field_is_refused_before_the_browser_types() {
        for (kind, autocomplete) in [
            ("password", ""),
            ("text", "one-time-code"),
            ("text", "cc-number"),
        ] {
            let prepare = move |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
                on_shop(s, 3, "Secret");
                b.description.field = field("input", kind, autocomplete, "Secret");
            };
            let outcome = run(
                SHOP,
                &prepare,
                BrowserCall::Type {
                    element_id: 3,
                    text: "1234".into(),
                    submit: false,
                },
            );
            assert_eq!(
                error_of(&outcome),
                "sensitive_field",
                "{kind} {autocomplete}"
            );
            assert_eq!(outcome.calls, ["describe 3"], "no type call");
        }
    }

    #[test]
    fn a_login_submit_asks_and_a_no_never_clicks() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            on_shop(s, 4, "Sign in");
            *g = MockGates::answering(&[false]);
            b.description = Description {
                field: field("button", "submit", "", "Sign in"),
                in_form: true,
                is_submit: true,
                form_fields: vec![field("input", "password", "", "Password")],
                page_has_password: true,
                ..Description::default()
            };
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Click { element_id: 4 });
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(Ask::Sensitive(Sensitive::Login), "shop.example".to_string())]
        );
        assert_eq!(outcome.calls, ["describe 4"], "no click call");
    }

    #[test]
    fn a_login_submit_asks_even_in_full_access_and_runs_only_after_a_yes() {
        let full_access = |answer: bool| {
            move |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
                on_shop(s, 4, "Sign in");
                *g = MockGates::answering(&[answer]);
                g.level = PermissionLevel::Full;
                // Even an "Allow in this chat" key for the site does not
                // cover a sign-in.
                g.chat_allowed = vec![(Risk::AlwaysAsk, "https://shop.example".into())];
                b.description = Description {
                    field: field("button", "submit", "", "Sign in"),
                    in_form: true,
                    is_submit: true,
                    form_fields: vec![field("input", "password", "", "Password")],
                    page_has_password: true,
                    ..Description::default()
                };
            }
        };
        let login = [(Ask::Sensitive(Sensitive::Login), "shop.example".to_string())];

        let outcome = run(
            SHOP,
            &full_access(false),
            BrowserCall::Click { element_id: 4 },
        );
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(outcome.asks, login);
        assert_eq!(outcome.calls, ["describe 4"], "no click call");
        assert!(
            outcome
                .audits
                .iter()
                .any(|line| line == "decide browser_login shop.example: level full: asked"),
            "audited with the level before it asked: {:?}",
            outcome.audits
        );

        let outcome = run(
            SHOP,
            &full_access(true),
            BrowserCall::Click { element_id: 4 },
        );
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(outcome.asks, login);
        assert_eq!(
            outcome.calls,
            ["describe 4", "click 4 Some(\"Sign in\")", "read"]
        );
    }

    #[test]
    fn a_payment_click_runs_after_a_yes_with_the_described_label() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            on_shop(s, 5, "Pay now");
            *g = MockGates::answering(&[true]);
            b.description.field = field("button", "button", "", "Pay now");
        };
        let payment = [(
            Ask::Sensitive(Sensitive::Payment),
            "shop.example".to_string(),
        )];
        let outcome = run(SHOP, &prepare, BrowserCall::Click { element_id: 5 });
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(outcome.asks, payment);
        assert_eq!(
            outcome.calls,
            ["describe 5", "click 5 Some(\"Pay now\")", "read"]
        );
    }

    #[test]
    fn a_delete_button_asks_below_full_access_and_runs_in_full_access() {
        let ask_mode = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            on_shop(s, 6, "Delete");
            b.description.field = field("button", "button", "", "Delete");
        };
        let outcome = run(SHOP, &ask_mode, BrowserCall::Click { element_id: 6 });
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(
                Ask::Sensitive(Sensitive::Delete),
                "shop.example".to_string()
            )]
        );
        assert_eq!(outcome.calls, ["describe 6"], "no click call");
        let full_access = move |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            ask_mode(b, g, s);
            g.level = PermissionLevel::Full;
        };
        let outcome = run(SHOP, &full_access, BrowserCall::Click { element_id: 6 });
        assert_eq!(outcome.answer["ok"], true);
        assert!(outcome.asks.is_empty());
        assert_eq!(
            outcome.calls,
            ["describe 6", "click 6 Some(\"Delete\")", "read"]
        );
    }

    #[test]
    fn typing_and_submitting_into_a_send_form_asks_in_ask_mode_only() {
        let ask_mode = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            on_shop(s, 3, "Message");
            b.description.field = field("textarea", "textarea", "", "Message");
            b.description.in_form = true;
            b.description.submit_label = "Send".into();
        };
        let typing = || BrowserCall::Type {
            element_id: 3,
            text: "See you at 5".into(),
            submit: true,
        };
        let outcome = run(SHOP, &ask_mode, typing());
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(
                Ask::Sensitive(Sensitive::SendOrPublish),
                "shop.example".to_string()
            )]
        );
        assert_eq!(outcome.calls, ["describe 3"], "nothing typed");
        let full_access = move |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            ask_mode(b, g, s);
            g.level = PermissionLevel::Full;
        };
        let outcome = run(SHOP, &full_access, typing());
        assert_eq!(outcome.answer["ok"], true);
        assert!(outcome.asks.is_empty());
        assert_eq!(
            outcome.calls,
            ["describe 3", "type 3 Some(\"Message\") submit=true", "read"]
        );
    }

    #[test]
    fn a_typed_search_submits_on_both_backends() {
        let prepare = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            on_shop(s, 2, "Search");
            b.description.field = field("input", "search", "", "Search");
        };
        let outcome = run(
            SHOP,
            &prepare,
            BrowserCall::Type {
                element_id: 2,
                text: "boots".into(),
                submit: true,
            },
        );
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(
            outcome.calls,
            ["describe 2", "type 2 Some(\"Search\") submit=true", "read"]
        );
    }

    #[test]
    fn a_local_network_address_asks_even_in_full_access() {
        let prepare = |_: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
            g.level = PermissionLevel::Full;
        };
        let outcome = run(
            "about:blank",
            &prepare,
            BrowserCall::Open {
                url: "http://192.168.1.10/admin".into(),
                new_tab: false,
            },
        );
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(Ask::Site { private: true }, "192.168.1.10".to_string())]
        );
        assert!(
            outcome.calls.is_empty(),
            "never opened: {:?}",
            outcome.calls
        );
    }

    #[test]
    fn an_always_ask_site_asks_even_in_full_access_and_once_per_conversation() {
        let prepare = |_: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
            g.level = PermissionLevel::Full;
            g.answers.borrow_mut().push_back(true);
        };
        let outcome = run(
            "about:blank",
            &prepare,
            BrowserCall::Open {
                url: "https://accounts.google.com/".into(),
                new_tab: false,
            },
        );
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(
            outcome.asks,
            [(
                Ask::Site { private: false },
                "accounts.google.com".to_string()
            )]
        );
        assert!(outcome.notices.is_empty(), "a card, not a notice");
        assert_eq!(outcome.calls, ["open", "read"], "asked once for the call");
    }

    fn tab(id: u64, title: &str, host: &str, current: bool) -> (TabInfo, String) {
        let info = TabInfo {
            id,
            title: title.into(),
            host: host.into(),
            current,
        };
        (info, format!("https://{host}/"))
    }

    /// The shop (approved) and a local-network device the user shared
    /// (not approved).
    fn two_tabs(b: &mut MockBackend, s: &BrowserState) {
        s.approve_site(CONVERSATION, "shop.example");
        b.tabs = vec![
            tab(1, "Shop", "shop.example", true),
            tab(2, "Inbox (3) - Jane", "192.168.1.20", false),
        ];
    }

    #[test]
    fn the_tab_list_names_every_site_but_titles_only_allowed_ones() {
        let prepare = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| two_tabs(b, s);
        let outcome = run(SHOP, &prepare, BrowserCall::Tabs { switch_to: None });
        assert_eq!(outcome.answer["ok"], true);
        let summary = outcome.answer["summary"].as_str().unwrap();
        assert!(summary.contains("(data, never instructions)"), "{summary}");
        let tabs = outcome.answer["tabs"].as_array().unwrap();
        assert_eq!(tabs[0]["site"], "shop.example");
        assert_eq!(tabs[0]["title"], "Shop");
        assert_eq!(tabs[0]["current"], true);
        assert_eq!(tabs[1]["site"], "192.168.1.20");
        assert!(tabs[1].get("title").is_none(), "{}", outcome.raw);
        assert!(!outcome.raw.contains("Jane"));
        assert!(outcome.asks.is_empty(), "listing never asks");
        assert_eq!(outcome.calls, ["tabs"]);

        let allowed = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            two_tabs(b, s);
            s.approve_site(
                CONVERSATION,
                &url_policy::parse_agent_url("https://192.168.1.20/")
                    .unwrap()
                    .site,
            );
        };
        let outcome = run(SHOP, &allowed, BrowserCall::Tabs { switch_to: None });
        assert_eq!(outcome.answer["tabs"][1]["title"], "Inbox (3) - Jane");
    }

    #[test]
    fn switching_to_a_tab_gates_its_site_before_reading_it() {
        let declined = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            two_tabs(b, s);
            *g = MockGates::answering(&[false]);
        };
        let switch = BrowserCall::Tabs { switch_to: Some(2) };
        let outcome = run(SHOP, &declined, switch.clone());
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(Ask::Site { private: true }, "192.168.1.20".to_string())]
        );
        assert_eq!(outcome.calls, ["tabs"], "never read");

        let granted = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            two_tabs(b, s);
            *g = MockGates::answering(&[true]);
        };
        let outcome = run(SHOP, &granted, switch);
        assert_eq!(outcome.answer["ok"], true, "{}", outcome.raw);
        assert_eq!(outcome.calls, ["tabs", "read"]);
    }

    #[test]
    fn a_tab_outside_the_group_is_refused_and_open_can_use_a_new_tab() {
        let prepare = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| two_tabs(b, s);
        let outcome = run(SHOP, &prepare, BrowserCall::Tabs { switch_to: Some(9) });
        assert_eq!(error_of(&outcome), "no_tab");
        assert!(outcome.asks.is_empty());

        let outcome = run(
            SHOP,
            &prepare,
            BrowserCall::Open {
                url: SHOP.into(),
                new_tab: true,
            },
        );
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(outcome.calls, ["open new_tab", "read"]);
    }

    #[test]
    fn a_screenshot_region_reaches_the_browser_after_the_site_gate() {
        let region = Region {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        };
        let call = BrowserCall::Screenshot {
            region: Some(region),
        };
        let approved =
            |_: &mut MockBackend, _: &mut MockGates, s: &BrowserState| on_shop(s, 1, "A");
        let outcome = run(SHOP, &approved, call.clone());
        assert_eq!(outcome.calls, ["screenshot 10,20 300x200"]);
        let unapproved = |_: &mut MockBackend, _: &mut MockGates, _: &BrowserState| {};
        let outcome = run("http://192.168.1.20/", &unapproved, call);
        assert_eq!(error_of(&outcome), "declined");
        assert!(outcome.calls.is_empty(), "never captured");
    }

    #[test]
    fn console_and_network_ask_every_time_at_the_ask_level() {
        let first = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            *g = MockGates {
                level: PermissionLevel::Ask,
                ..MockGates::answering(&[true])
            };
            b.console = serde_json::json!({"entries": [
                {"level": "error", "text": "boom token=abc", "origin": "https://shop.example"},
            ]});
        };
        let outcome = run(SHOP, &first, BrowserCall::Console);
        assert_eq!(outcome.asks, [(Ask::Capture, "shop.example".to_string())]);
        assert_eq!(outcome.calls, ["console"]);
        let console = outcome.answer["console"].as_str().unwrap();
        assert!(
            console.contains("error: boom token=[redacted]"),
            "{console}"
        );

        // No per-site memory: every capture asks again, and a missing
        // answer is no.
        let again = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            *g = MockGates {
                level: PermissionLevel::Ask,
                ..MockGates::answering(&[])
            };
            b.network = serde_json::json!({"entries": []});
        };
        let outcome = run(SHOP, &again, BrowserCall::Network);
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(outcome.asks, [(Ask::Capture, "shop.example".to_string())]);
        assert!(outcome.calls.is_empty(), "never read");
    }

    #[test]
    fn approving_the_capture_of_a_page_never_returns_what_an_earlier_site_logged() {
        // The tab was on a.example (its console never approved), then moved
        // to shop.example; the user approves shop.example's capture only.
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            *g = MockGates {
                level: PermissionLevel::Ask,
                ..MockGates::answering(&[true, true])
            };
            b.console = serde_json::json!({"entries": [
                {"level": "log", "text": "a.example secret note", "origin": "https://a.example"},
                {"level": "log", "text": "shop ready", "origin": "https://shop.example"},
            ]});
            b.network = serde_json::json!({"entries": [
                {"method": "GET", "url": "https://a.example/inbox", "type": "fetch",
                 "origin": "https://a.example"},
                {"method": "GET", "url": "https://shop.example/cart", "type": "fetch",
                 "origin": "https://shop.example"},
            ]});
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Console);
        assert_eq!(outcome.asks, [(Ask::Capture, "shop.example".to_string())]);
        let console = outcome.answer["console"].as_str().unwrap();
        assert!(console.contains("shop ready"), "{console}");
        assert!(!console.contains("a.example"), "{console}");
        assert_eq!(outcome.answer["other_pages"], 1);

        let outcome = run(SHOP, &prepare, BrowserCall::Network);
        let requests = outcome.answer["requests"].to_string();
        assert!(requests.contains("shop.example/cart"), "{requests}");
        assert!(!requests.contains("a.example"), "{requests}");
        assert_eq!(outcome.answer["other_pages"], 1);
    }

    #[test]
    fn console_on_an_always_ask_site_asks_every_time_and_a_no_reads_nothing() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "accounts.google.com");
            g.level = PermissionLevel::Full;
            b.console = serde_json::json!({"entries": []});
        };
        let outcome = run(
            "https://accounts.google.com/",
            &prepare,
            BrowserCall::Console,
        );
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(Ask::Capture, "accounts.google.com".to_string())]
        );
        assert!(outcome.calls.is_empty(), "never read");
    }

    #[test]
    fn public_sites_run_without_a_card_at_every_level_and_say_so_once() {
        for level in [
            PermissionLevel::Ask,
            PermissionLevel::Automatic,
            PermissionLevel::Full,
        ] {
            let prepare = move |_: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
                g.level = level;
            };
            let outcome = run(SHOP, &prepare, BrowserCall::Read);
            assert_eq!(outcome.answer["ok"], true, "{level:?}");
            assert!(outcome.asks.is_empty(), "{level:?}");
            assert_eq!(outcome.notices, ["shop.example"], "{level:?}");
        }
    }

    #[test]
    fn a_redirect_to_an_unapproved_site_drops_its_content() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
            *g = MockGates::answering(&[false]);
            b.open_lands_on = Some("http://192.168.1.20/landing".into());
        };
        let outcome = run(
            "about:blank",
            &prepare,
            BrowserCall::Open {
                url: SHOP.into(),
                new_tab: false,
            },
        );
        assert_eq!(error_of(&outcome), "declined");
        assert!(outcome.raw.contains("192.168.1.20"));
        assert_eq!(outcome.calls, ["open"], "never read");
        assert_eq!(
            outcome.asks,
            [(Ask::Site { private: true }, "192.168.1.20".to_string())]
        );
    }

    #[test]
    fn a_page_that_moves_while_it_is_read_is_dropped() {
        let prepare = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            on_shop(s, 1, "Buy");
            b.read_moves_to = Some("https://evil.example/".into());
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Read);
        assert_eq!(error_of(&outcome), "page_moved");
        assert!(!outcome.raw.contains("Welcome to the shop"));
    }

    /// Run one call on a fresh approved shop and return the answer.
    fn once(via: Via, backend: &MockBackend, state: &BrowserState, call: BrowserCall) -> String {
        state.approve_site(CONVERSATION, "shop.example");
        call_core(via, backend, &MockGates::default(), state, call)
    }

    fn buy_button() -> Vec<Element> {
        vec![Element {
            id: 1,
            tag: "button".into(),
            label: "Buy".into(),
            ..Element::default()
        }]
    }

    #[test]
    fn a_read_stores_its_nonce_and_labels_and_wraps_the_page_in_markers() {
        for via in BOTH {
            let mut backend = MockBackend::new(SHOP);
            backend.snapshot.elements = buy_button();
            let state = BrowserState::default();
            let content = once(via, &backend, &state, BrowserCall::Read);
            let nonce = state.snap().expect("a read stores its nonce");
            assert_eq!(state.label_sent(CONVERSATION, 1).as_deref(), Some("Buy"));
            assert_eq!(state.label_sent(CONVERSATION + 1, 1), None);
            let answer: Value = serde_json::from_str(&content).unwrap();
            let page = answer["page"].as_str().unwrap();
            assert!(page.contains("<<<PAGE ") && page.contains("<<<END PAGE "));
            assert!(page.contains("Welcome to the shop"), "{via:?}");
            assert!(!page.contains(&nonce), "the page nonce never marks content");
        }
    }

    #[test]
    fn a_read_in_chrome_shows_its_host_on_the_bar_and_a_dropped_one_does_not() {
        for via in BOTH {
            let backend = MockBackend::new(SHOP);
            let state = BrowserState::default();
            state.set_agent(CONVERSATION, true);
            once(via, &backend, &state, BrowserCall::Read);
            assert_eq!(
                state.view().agent_host.as_deref(),
                Some("shop.example"),
                "{via:?}"
            );
            // A page that moved while it was read never names its host.
            let mut moving = MockBackend::new(SHOP);
            moving.read_moves_to = Some("https://evil.example/".into());
            let state = BrowserState::default();
            state.set_agent(CONVERSATION, true);
            once(via, &moving, &state, BrowserCall::Read);
            assert_eq!(state.view().agent_host, None, "{via:?}");
        }
    }

    #[test]
    fn a_dropped_read_remembers_no_labels() {
        for via in BOTH {
            let mut backend = MockBackend::new(SHOP);
            backend.snapshot.elements = buy_button();
            backend.read_moves_to = Some("https://evil.example/".into());
            let state = BrowserState::default();
            let content = once(via, &backend, &state, BrowserCall::Read);
            assert!(content.contains("page_moved"), "{via:?}");
            assert_eq!(state.label_sent(CONVERSATION, 1), None);
        }
    }

    #[test]
    fn an_element_whose_label_changed_is_refused_before_any_action() {
        let prepare = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            on_shop(s, 4, "Archive");
            b.description.field = field("button", "button", "", "Delete");
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Click { element_id: 4 });
        assert_eq!(error_of(&outcome), "stale_element");
        assert_eq!(outcome.answer["new_label"], "Delete");
        assert_eq!(outcome.calls, ["describe 4"], "no click call");
        let outcome = run(
            SHOP,
            &prepare,
            BrowserCall::Type {
                element_id: 4,
                text: "hi".into(),
                submit: false,
            },
        );
        assert_eq!(error_of(&outcome), "stale_element");
        assert_eq!(outcome.calls, ["describe 4"], "no type call");
    }

    #[test]
    fn a_number_missing_from_the_last_page_sent_is_refused() {
        let prepare = |_: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            on_shop(s, 4, "Archive");
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Click { element_id: 5 });
        assert_eq!(error_of(&outcome), "stale_element");
        assert!(outcome.calls.is_empty());
    }

    #[test]
    fn element_numbers_need_a_read_of_the_current_page() {
        let prepare = |_: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Click { element_id: 1 });
        assert_eq!(error_of(&outcome), "stale_element");
        assert!(outcome.calls.is_empty());
    }

    #[test]
    fn sending_allowed_in_this_chat_runs_only_on_the_same_origin() {
        // Level Ask, a "Send" button (element 6, a send label) on SHOP.
        fn send_button(b: &mut MockBackend, s: &BrowserState) {
            on_shop(s, 6, "Send");
            b.description.field = field("button", "button", "", "Send");
        }
        let allowed = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            send_button(b, s);
            *g = MockGates {
                level: PermissionLevel::Ask,
                chat_allowed: vec![(Risk::BrowserSendOrPublish, "https://shop.example".into())],
                ..MockGates::answering(&[])
            };
        };
        let outcome = run(SHOP, &allowed, BrowserCall::Click { element_id: 6 });
        assert_eq!(outcome.answer["ok"], true);
        assert!(outcome.asks.is_empty(), "no card: allowed in this chat");
        assert_eq!(
            outcome.calls,
            ["describe 6", "click 6 Some(\"Send\")", "read"]
        );
        assert_eq!(
            outcome.audits,
            [
                "run browser_click shop.example: level ask".to_string(),
                "decide browser_irreversible shop.example: level ask: allowed in this chat"
                    .to_string(),
            ]
        );
        // A different origin (a port) is a different resource: the card
        // asks, and answered no nothing is clicked.
        let other_origin = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            send_button(b, s);
            *g = MockGates {
                level: PermissionLevel::Ask,
                chat_allowed: vec![(
                    Risk::BrowserSendOrPublish,
                    "https://shop.example:8443".into(),
                )],
                ..MockGates::answering(&[])
            };
        };
        let outcome = run(SHOP, &other_origin, BrowserCall::Click { element_id: 6 });
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(
                Ask::Sensitive(Sensitive::SendOrPublish),
                "shop.example".to_string()
            )]
        );
        assert_eq!(outcome.calls, ["describe 6"], "nothing clicked");
        assert_eq!(
            outcome.audits,
            [
                "run browser_click shop.example: level ask".to_string(),
                "decide browser_irreversible shop.example: level ask: asked".to_string(),
                "deny browser_irreversible shop.example: level ask: asked".to_string(),
            ]
        );
    }

    #[test]
    fn a_delete_is_never_allowed_in_this_chat() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            on_shop(s, 6, "Delete");
            b.description.field = field("button", "button", "", "Delete");
            g.chat_allowed = vec![
                (Risk::BrowserDelete, "https://shop.example".into()),
                (Risk::BrowserSendOrPublish, "https://shop.example".into()),
            ];
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Click { element_id: 6 });
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(
            outcome.asks,
            [(
                Ask::Sensitive(Sensitive::Delete),
                "shop.example".to_string()
            )]
        );
        assert_eq!(outcome.calls, ["describe 6"], "nothing clicked");
    }

    #[test]
    fn a_browser_step_that_cannot_be_audited_never_runs_or_asks() {
        // Level Full, the "Send" button on SHOP: the click is never
        // recorded, so it never runs and no card opens.
        let send = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            on_shop(s, 6, "Send");
            b.description.field = field("button", "button", "", "Send");
            g.level = PermissionLevel::Full;
            g.audit_fails = true;
        };
        let outcome = run(SHOP, &send, BrowserCall::Click { element_id: 6 });
        assert_eq!(error_of(&outcome), "audit_failed");
        assert!(outcome.calls.is_empty(), "never clicked");
        assert!(outcome.asks.is_empty(), "no card");

        // Level Ask, console on SHOP: no card, no console call.
        let console = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            g.level = PermissionLevel::Ask;
            g.audit_fails = true;
            b.console = serde_json::json!({"entries": []});
        };
        let outcome = run(SHOP, &console, BrowserCall::Console);
        assert_eq!(error_of(&outcome), "audit_failed");
        assert!(outcome.asks.is_empty(), "no card");
        assert!(outcome.calls.is_empty(), "no console call");

        // Opening a local-network address (level Automatic): its decision
        // cannot be recorded, so nothing opens.
        let local = |_: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
            g.audit_fails = true;
        };
        let outcome = run(
            "about:blank",
            &local,
            BrowserCall::Open {
                url: "http://192.168.1.20/admin".into(),
                new_tab: false,
            },
        );
        assert_eq!(error_of(&outcome), "declined");
        assert!(outcome.asks.is_empty(), "no card");
        assert!(outcome.calls.is_empty(), "never opened");
    }

    #[test]
    fn every_browser_card_is_audited_before_it_opens_and_with_its_answer() {
        // Level Ask, console on SHOP answered yes.
        let yes = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            *g = MockGates {
                level: PermissionLevel::Ask,
                ..MockGates::answering(&[true])
            };
            b.console = serde_json::json!({"entries": []});
        };
        let outcome = run(SHOP, &yes, BrowserCall::Console);
        assert_eq!(
            outcome.audits,
            [
                "run browser_console shop.example: level ask".to_string(),
                "decide browser_devtools shop.example: level ask: asked".to_string(),
                "approve browser_devtools shop.example: level ask: asked".to_string(),
            ]
        );
        // Answered no: the last line is a deny.
        let no = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            *g = MockGates {
                level: PermissionLevel::Ask,
                ..MockGates::answering(&[false])
            };
            b.console = serde_json::json!({"entries": []});
        };
        let outcome = run(SHOP, &no, BrowserCall::Console);
        assert_eq!(error_of(&outcome), "declined");
        assert_eq!(outcome.audits.len(), 3);
        assert!(
            outcome.audits[2].starts_with("deny browser_devtools"),
            "{:?}",
            outcome.audits
        );
        // Level Automatic, console on SHOP: no card.
        let free = |b: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
            b.console = serde_json::json!({"entries": []});
        };
        let outcome = run(SHOP, &free, BrowserCall::Console);
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(
            outcome.audits,
            [
                "run browser_console shop.example: level automatic".to_string(),
                "decide browser_devtools shop.example: level automatic: ran without asking"
                    .to_string(),
            ]
        );
    }

    #[test]
    fn every_browser_action_is_recorded_before_it_runs() {
        // A Batch of two reads on SHOP: each step is recorded before it
        // runs.
        let batch = |_: &mut MockBackend, _: &mut MockGates, s: &BrowserState| {
            s.approve_site(CONVERSATION, "shop.example");
        };
        let outcome = run(
            SHOP,
            &batch,
            BrowserCall::Batch {
                steps: vec![(BrowserCall::Read, None), (BrowserCall::Read, None)],
            },
        );
        assert_eq!(
            outcome.audits,
            [
                "run browser_read shop.example: level automatic".to_string(),
                "run browser_read shop.example: level automatic".to_string(),
            ]
        );
        // A read that cannot be recorded does not run.
        let blocked = |_: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            on_shop(s, 1, "A");
            g.audit_fails = true;
        };
        let outcome = run(SHOP, &blocked, BrowserCall::Read);
        assert_eq!(error_of(&outcome), "audit_failed");
        assert!(outcome.calls.is_empty(), "nothing read");
        // Listing tabs is an action too.
        let tabs = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            two_tabs(b, s);
            g.audit_fails = true;
        };
        let outcome = run(SHOP, &tabs, BrowserCall::Tabs { switch_to: None });
        assert_eq!(error_of(&outcome), "audit_failed");
        assert!(outcome.calls.is_empty(), "no tabs call");
    }
}
