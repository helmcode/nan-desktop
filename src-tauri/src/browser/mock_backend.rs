//! A scripted [`BrowserBackend`] and [`Gates`] for the core's tests (D07).
//! Every gate runs in the core, above the trait, and the core never asks
//! which backend it drives: the core's gates are tested here against a
//! mock backend through the `BrowserBackend` trait. The real extension
//! backend joins this matrix in F3.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use serde_json::Value;

use super::backend::{BrowserBackend, Region};
use super::page::{Description, ScrollDirection, Snapshot};
use super::screenshot::Shot;
use super::{Ask, BrowserError, Gates};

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
    pub calls: RefCell<Vec<String>>,
    /// The nonces `read` was given.
    pub snaps: RefCell<Vec<String>>,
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
            calls: RefCell::new(Vec::new()),
            snaps: RefCell::new(Vec::new()),
        }
    }

    fn call(&self, what: impl Into<String>) {
        self.calls.borrow_mut().push(what.into());
    }
}

impl BrowserBackend for MockBackend {
    async fn open(&self, url: &tauri::Url) -> Result<bool, BrowserError> {
        self.call("open");
        let lands_on = self.open_lands_on.clone().unwrap_or(url.to_string());
        *self.url.borrow_mut() = lands_on;
        Ok(true)
    }

    async fn current_url(&self) -> Result<String, BrowserError> {
        Ok(self.url.borrow().clone())
    }

    async fn read(&self, snap: &str) -> Result<Snapshot, BrowserError> {
        self.call("read");
        self.snaps.borrow_mut().push(snap.to_string());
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
        Ok(true)
    }

    async fn screenshot(&self, _region: Option<Region>) -> Result<Shot, BrowserError> {
        self.call("screenshot");
        Err(BrowserError::Closed)
    }

    async fn tabs(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported("mock"))
    }

    async fn console(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported("mock"))
    }

    async fn network(&self) -> Result<Value, BrowserError> {
        Err(BrowserError::Unsupported("mock"))
    }
}

/// The app's side, answered from a script: the browser permission mode
/// and the user's answers to the cards, in order (a missing answer is no).
#[derive(Default)]
pub(super) struct MockGates {
    pub allow_mode: bool,
    pub answers: RefCell<VecDeque<bool>>,
    pub asks: RefCell<Vec<(Ask, String)>>,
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
    fn allows_without_asking(&self) -> bool {
        self.allow_mode
    }

    async fn ask(&self, _conversation_id: i64, ask: Ask, host: &str) -> bool {
        self.asks.borrow_mut().push((ask, host.to_string()));
        self.answers.borrow_mut().pop_front().unwrap_or(false)
    }

    fn site_used(&self, _conversation_id: i64, host: &str) {
        self.notices.borrow_mut().push(host.to_string());
    }
}

mod core_gates {
    use super::super::page::{Element, FieldFacts};
    use super::super::policy::Sensitive;
    use super::super::tools::BrowserCall;
    use super::super::{BrowserState, Caller, run_call};
    use super::*;

    const CONVERSATION: i64 = 7;
    const SHOP: &str = "https://shop.example/";

    /// What one call did: the answer to the model, the browser primitives
    /// (in order), the cards and the notices.
    struct Outcome {
        answer: Value,
        calls: Vec<String>,
        asks: Vec<(Ask, String)>,
        notices: Vec<String>,
        /// The raw answer, as the model gets it.
        raw: String,
    }

    /// One scenario: `prepare` scripts the mock, the state and the gates.
    type Prepare = dyn Fn(&mut MockBackend, &mut MockGates, &BrowserState);

    /// Run one call through the core against the mock backend.
    fn run(url: &str, prepare: &Prepare, call: BrowserCall) -> Outcome {
        let mut backend = MockBackend::new(url);
        let mut gates = MockGates::default();
        let state = BrowserState::default();
        prepare(&mut backend, &mut gates, &state);
        let raw = call_core(&backend, &gates, &state, call);
        let answer: Value = serde_json::from_str(&raw).expect("JSON answer");
        Outcome {
            answer,
            calls: backend.calls.take(),
            asks: gates.asks.take(),
            notices: gates.notices.take(),
            raw,
        }
    }

    /// Run one call through the core and return what the model is told
    /// (the content, or the error text).
    fn call_core(
        backend: &MockBackend,
        gates: &MockGates,
        state: &BrowserState,
        call: BrowserCall,
    ) -> String {
        let caller = Caller {
            backend,
            gates,
            state,
            conversation_id: CONVERSATION,
        };
        match tauri::async_runtime::block_on(run_call(&caller, call)) {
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
    fn a_payment_click_runs_after_a_yes_with_the_described_label() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, s: &BrowserState| {
            on_shop(s, 5, "Pay now");
            *g = MockGates::answering(&[true]);
            b.description.field = field("button", "button", "", "Pay now");
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Click { element_id: 5 });
        assert_eq!(outcome.answer["ok"], true);
        assert_eq!(
            outcome.asks,
            [(
                Ask::Sensitive(Sensitive::Payment),
                "shop.example".to_string()
            )]
        );
        assert_eq!(
            outcome.calls,
            ["describe 5", "click 5 Some(\"Pay now\")", "read"]
        );
    }

    #[test]
    fn a_local_network_address_asks_even_in_allow_mode() {
        let prepare = |_: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
            g.allow_mode = true;
        };
        let outcome = run(
            "about:blank",
            &prepare,
            BrowserCall::Open {
                url: "http://192.168.1.10/admin".into(),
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
    fn allow_mode_runs_public_sites_without_a_card_and_says_so_once() {
        let prepare = |_: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
            g.allow_mode = true;
        };
        let outcome = run(SHOP, &prepare, BrowserCall::Read);
        assert_eq!(outcome.answer["ok"], true);
        assert!(outcome.asks.is_empty());
        assert_eq!(outcome.notices, ["shop.example"]);
    }

    #[test]
    fn a_redirect_to_an_unapproved_site_drops_its_content() {
        let prepare = |b: &mut MockBackend, g: &mut MockGates, _: &BrowserState| {
            *g = MockGates::answering(&[true, false]);
            b.open_lands_on = Some("https://evil.example/landing".into());
        };
        let outcome = run(
            "about:blank",
            &prepare,
            BrowserCall::Open { url: SHOP.into() },
        );
        assert_eq!(error_of(&outcome), "declined");
        assert!(outcome.raw.contains("evil.example"));
        assert_eq!(outcome.calls, ["open"], "never read");
        assert_eq!(
            outcome.asks,
            [
                (Ask::Site { private: false }, "shop.example".to_string()),
                (Ask::Site { private: false }, "evil.example".to_string()),
            ]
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
    fn once(backend: &MockBackend, state: &BrowserState, call: BrowserCall) -> String {
        state.approve_site(CONVERSATION, "shop.example");
        call_core(backend, &MockGates::default(), state, call)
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
        let mut backend = MockBackend::new(SHOP);
        backend.snapshot.elements = buy_button();
        let state = BrowserState::default();
        let content = once(&backend, &state, BrowserCall::Read);
        let snaps = backend.snaps.take();
        assert_eq!(snaps.len(), 1);
        assert_eq!(state.snap().as_deref(), Some(snaps[0].as_str()));
        assert_eq!(state.label_sent(CONVERSATION, 1).as_deref(), Some("Buy"));
        assert_eq!(state.label_sent(CONVERSATION + 1, 1), None);
        let answer: Value = serde_json::from_str(&content).unwrap();
        let page = answer["page"].as_str().unwrap();
        assert!(page.contains("<<<PAGE ") && page.contains("<<<END PAGE "));
        assert!(page.contains("Welcome to the shop"));
        assert!(
            !page.contains(&snaps[0]),
            "the page nonce never marks content"
        );
    }

    #[test]
    fn a_dropped_read_remembers_no_labels() {
        let mut backend = MockBackend::new(SHOP);
        backend.snapshot.elements = buy_button();
        backend.read_moves_to = Some("https://evil.example/".into());
        let state = BrowserState::default();
        let content = once(&backend, &state, BrowserCall::Read);
        assert!(content.contains("page_moved"));
        assert_eq!(state.label_sent(CONVERSATION, 1), None);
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
}
