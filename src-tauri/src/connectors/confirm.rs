//! The questions a server asks the user during a tool call (elicitation):
//! a form to fill in or a page to open.
//!
//! A server asks in one of three ways. With the current protocol it answers
//! `tools/call` with `input_required`, and the app repeats the call with the
//! answers. After `initialize` it sends a request of its own while the call
//! runs, or refuses the call until the user has been to a page. All of them
//! end up as a [`Question`] on a card. One the card cannot show whole is
//! refused, so the user is never shown a question with parts missing.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rmcp::model::{
    CallToolResult, ElicitRequestParams, ElicitResult, ElicitationAction, ElicitationSchema,
    EnumSchema, ErrorData, InputRequest, InputRequiredResult, InputResponses,
    MultiSelectEnumSchema, PrimitiveSchemaDefinition, SingleSelectEnumSchema, StringFormat,
};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use super::oauth::secure_page;
use crate::tools::question::{Choice, Field, Input, Question, QuestionAnswer, TextFormat};

/// Longest message shown, in characters. A longer one is refused: cut, it
/// could hide what the user agrees to.
const MAX_MESSAGE_CHARS: usize = 8000;
const MAX_FIELDS: usize = 30;
const MAX_CHOICES: usize = 200;
/// Longest option value or label and field name or title, in characters.
const MAX_LABEL_CHARS: usize = 200;
/// Longest field description, in characters.
const MAX_DESCRIPTION_CHARS: usize = 1000;
/// Longest page address, in characters.
const MAX_URL_CHARS: usize = 4000;
/// The error of a call that needs the user to visit a page first.
const URL_REQUIRED: i32 = -32042;

/// What a server answers to a tool call.
#[derive(Debug, Clone)]
pub enum CallAnswer {
    Done(Box<CallToolResult>),
    /// The call waits for the user.
    Asks(Pending),
}

/// What a server needs before it finishes a call.
#[derive(Debug, Clone)]
pub struct Pending {
    /// The questions, by the key their answers go under. Without any, the
    /// server only wants the call again.
    pub requests: Vec<(String, ElicitRequestParams)>,
    /// The server takes the answers with the repeated call.
    pub answers: bool,
    state: Option<String>,
}

/// What to send with the repeated call.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub responses: Option<InputResponses>,
    /// The server's state, exactly as it came.
    pub state: Option<String>,
}

impl Pending {
    /// The questions in `asked`, or `None` when one is not for the user.
    pub fn read(asked: InputRequiredResult) -> Option<Self> {
        let requests = asked.input_requests.unwrap_or_default().into_iter();
        let requests = requests
            .map(|(key, request)| match request {
                InputRequest::Elicitation(asked) => Some((key, asked.params)),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            requests,
            answers: true,
            state: asked.request_state,
        })
    }

    /// The pages a refused call needs the user to visit, when that is why
    /// it was refused.
    pub fn refused(error: &ErrorData) -> Option<Self> {
        if error.code.0 != URL_REQUIRED {
            return None;
        }
        let asked = error.data.as_ref()?.get("elicitations")?.as_array()?;
        let requests = asked
            .iter()
            .enumerate()
            .map(|(place, asked)| {
                let request = serde_json::from_value(asked.clone()).ok()?;
                let page = matches!(request, ElicitRequestParams::UrlElicitationParams { .. });
                page.then(|| (place.to_string(), request))
            })
            .collect::<Option<Vec<_>>>()?;
        (!requests.is_empty()).then_some(Self {
            requests,
            answers: false,
            state: None,
        })
    }

    /// The reply with the `results` of the questions.
    pub fn reply(self, results: InputResponses) -> Reply {
        Reply {
            responses: (self.answers && !results.is_empty()).then_some(results),
            state: self.state,
        }
    }
}

/// The question `asked` puts to the user, or `None` when the card cannot
/// show all of it.
pub fn question(asked: ElicitRequestParams) -> Option<Question> {
    match asked {
        ElicitRequestParams::FormElicitationParams {
            message,
            requested_schema,
            ..
        } => Some(Question::Form {
            message: shown(message, MAX_MESSAGE_CHARS)?,
            fields: fields_of(requested_schema)?,
        }),
        ElicitRequestParams::UrlElicitationParams { message, url, .. } => {
            let message = shown(message, MAX_MESSAGE_CHARS)?;
            let page = reqwest::Url::parse(&url).ok()?;
            let plain = page.username().is_empty() && page.password().is_none();
            if !secure_page(&page) || !plain || page.as_str().len() > MAX_URL_CHARS {
                return None;
            }
            let host = page.host_str()?.to_owned();
            Some(Question::Link {
                message,
                url: page.into(),
                encoded_host: host.split('.').any(|label| label.starts_with("xn--")),
                host,
            })
        }
        _ => None,
    }
}

/// The protocol's result for the user's answer to `question`.
pub fn result_of(question: &Question, answer: QuestionAnswer) -> ElicitResult {
    match (question, answer) {
        (_, QuestionAnswer::Decline) => ElicitResult::new(ElicitationAction::Decline),
        (Question::Form { .. }, QuestionAnswer::Accept { content }) => {
            ElicitResult::new(ElicitationAction::Accept).with_content(Value::Object(content))
        }
        (_, QuestionAnswer::Accept { .. }) => ElicitResult::new(ElicitationAction::Accept),
    }
}

/// `text` when it can be read whole on the card.
fn shown(text: String, max: usize) -> Option<String> {
    (!text.trim().is_empty() && text.chars().count() <= max).then_some(text)
}

/// An optional text: absent when empty, `None` when too long.
fn optional(text: Option<impl Into<String>>, max: usize) -> Option<Option<String>> {
    match text.map(Into::into).filter(|text| !text.trim().is_empty()) {
        Some(text) => shown(text, max).map(Some),
        None => Some(None),
    }
}

/// The fields of a form in the server's order. `None` when one cannot be
/// shown, or a required one is missing.
fn fields_of(schema: ElicitationSchema) -> Option<Vec<Field>> {
    let required: BTreeSet<String> = schema.required.unwrap_or_default().into_iter().collect();
    let mut properties = schema.properties;
    if properties.len() > MAX_FIELDS || !required.iter().all(|name| properties.contains_key(name)) {
        return None;
    }
    let mut ordered = Vec::new();
    for name in schema.property_order.unwrap_or_default() {
        ordered.extend(properties.remove_entry(&name));
    }
    ordered.extend(properties);
    let fields = ordered.into_iter().map(|(name, definition)| {
        let (title, description, input) = input_of(definition)?;
        Some(Field {
            required: required.contains(&name),
            name: shown(name, MAX_LABEL_CHARS)?,
            title: optional(title, MAX_LABEL_CHARS)?,
            description: optional(description, MAX_DESCRIPTION_CHARS)?,
            input,
        })
    });
    fields.collect()
}

type Described = (Option<String>, Option<String>, Input);

fn input_of(definition: PrimitiveSchemaDefinition) -> Option<Described> {
    let owned = |text: Option<std::borrow::Cow<'static, str>>| text.map(Into::into);
    Some(match definition {
        PrimitiveSchemaDefinition::String(text) => {
            let format = match text.format {
                None => None,
                Some(StringFormat::Email) => Some(TextFormat::Email),
                Some(StringFormat::Uri) => Some(TextFormat::Uri),
                Some(StringFormat::Date) => Some(TextFormat::Date),
                Some(StringFormat::DateTime) => Some(TextFormat::DateTime),
                Some(_) => return None,
            };
            let input = Input::Text {
                format,
                min: text.min_length,
                max: text.max_length,
                default: text.default,
            };
            (owned(text.title), owned(text.description), input)
        }
        PrimitiveSchemaDefinition::Number(number) => {
            let input = Input::Number {
                integer: false,
                min: number.minimum,
                max: number.maximum,
                default: number.default,
            };
            (owned(number.title), owned(number.description), input)
        }
        PrimitiveSchemaDefinition::Integer(number) => {
            let input = Input::Number {
                integer: true,
                min: number.minimum.map(|n| n as f64),
                max: number.maximum.map(|n| n as f64),
                default: number.default.map(|n| n as f64),
            };
            (owned(number.title), owned(number.description), input)
        }
        PrimitiveSchemaDefinition::Boolean(toggle) => {
            let input = Input::Toggle {
                default: toggle.default,
            };
            (owned(toggle.title), owned(toggle.description), input)
        }
        PrimitiveSchemaDefinition::Enum(list) => return list_of(list),
        _ => return None,
    })
}

fn list_of(list: EnumSchema) -> Option<Described> {
    let owned = |text: Option<std::borrow::Cow<'static, str>>| text.map(Into::into);
    let same = |values: Vec<String>| values.into_iter().map(|v| (v.clone(), v)).collect();
    let one = |pairs, default| {
        let options = options_of(pairs)?;
        Some(Input::One { options, default })
    };
    let many = |pairs, min, max, default: Option<Vec<String>>| {
        let options = options_of(pairs)?;
        let default = default.unwrap_or_default();
        Some(Input::Many {
            options,
            min,
            max,
            default,
        })
    };
    Some(match list {
        EnumSchema::Single(SingleSelectEnumSchema::Titled(list)) => {
            let pairs = list.one_of.into_iter().map(|o| (o.const_, o.title));
            let input = one(pairs.collect(), list.default)?;
            (owned(list.title), owned(list.description), input)
        }
        EnumSchema::Single(SingleSelectEnumSchema::Untitled(list)) => {
            let input = one(same(list.enum_), list.default)?;
            (owned(list.title), owned(list.description), input)
        }
        EnumSchema::Multi(MultiSelectEnumSchema::Titled(list)) => {
            let pairs = list.items.any_of.into_iter().map(|o| (o.const_, o.title));
            let input = many(
                pairs.collect(),
                list.min_items,
                list.max_items,
                list.default,
            )?;
            (owned(list.title), owned(list.description), input)
        }
        EnumSchema::Multi(MultiSelectEnumSchema::Untitled(list)) => {
            let pairs = same(list.items.enum_);
            let input = many(pairs, list.min_items, list.max_items, list.default)?;
            (owned(list.title), owned(list.description), input)
        }
        EnumSchema::Legacy(list) => {
            let labels = list.enum_names.unwrap_or_else(|| list.enum_.clone());
            if labels.len() != list.enum_.len() {
                return None;
            }
            let input = one(list.enum_.into_iter().zip(labels).collect(), list.default)?;
            (owned(list.title), owned(list.description), input)
        }
        _ => return None,
    })
}

/// The options of a list, each with the server's label or, without one, its
/// value. `None` when two could be confused or one cannot be shown.
fn options_of(pairs: Vec<(String, String)>) -> Option<Vec<Choice>> {
    let readable = |text: &str| !text.trim().is_empty() && text.chars().count() <= MAX_LABEL_CHARS;
    let values: BTreeSet<&str> = pairs.iter().map(|(value, _)| value.as_str()).collect();
    let labels: BTreeSet<&str> = pairs.iter().map(|(_, label)| label.trim()).collect();
    let clear = (1..=MAX_CHOICES).contains(&pairs.len())
        && values.len() == pairs.len()
        && labels.len() == pairs.len()
        && pairs.iter().all(|(v, l)| readable(v) && readable(l));
    let choice = |(value, label)| Choice { value, label };
    clear.then(|| pairs.into_iter().map(choice).collect())
}

/// How a question ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    Answered(ElicitResult),
    /// The user closed it or let it expire.
    Unanswered,
    /// The card cannot show it, or the call asked too many.
    Unsupported,
    /// The answer could not be recorded in the audit log.
    Unaudited,
}

/// Who puts to the user what a server asks while a call runs.
pub trait Asker: Sync {
    fn ask(&self, asked: ElicitRequestParams) -> impl Future<Output = Asked> + Send;
}

/// A question a server sent while a call runs, and where its answer goes.
pub struct Incoming {
    pub asked: ElicitRequestParams,
    pub answer: oneshot::Sender<Asked>,
}

/// The calls running on a session, each with where it takes questions.
#[derive(Clone, Default)]
pub struct Calls(Arc<Running>);

#[derive(Default)]
struct Running {
    next: AtomicU64,
    calls: Mutex<BTreeMap<u64, mpsc::UnboundedSender<Incoming>>>,
}

/// A call's place among the running ones, until it is dropped.
pub struct Listening {
    calls: Calls,
    id: u64,
    pub questions: mpsc::UnboundedReceiver<Incoming>,
}

impl Calls {
    /// Take the questions of the server for a call about to run.
    pub fn listen(&self) -> Listening {
        let (sender, questions) = mpsc::unbounded_channel();
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut calls) = self.0.calls.lock() {
            calls.insert(id, sender);
        }
        Listening {
            calls: self.clone(),
            id,
            questions,
        }
    }

    /// Put `asked` to the user through the call that is running. The server
    /// does not say which call it asks for, so with none or several nobody
    /// is asked: the question could show in the wrong conversation.
    pub async fn ask(&self, asked: ElicitRequestParams) -> Asked {
        let only = self.0.calls.lock().ok().and_then(|calls| {
            let mut running = calls.values();
            running.next().filter(|_| calls.len() == 1).cloned()
        });
        let Some(call) = only else {
            return Asked::Unanswered;
        };
        let (answer, answered) = oneshot::channel();
        if call.send(Incoming { asked, answer }).is_err() {
            return Asked::Unanswered;
        }
        answered.await.unwrap_or(Asked::Unanswered)
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        if let Ok(mut calls) = self.calls.0.calls.lock() {
            calls.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::test_support::confirmation;
    use super::*;

    fn read(asked: Value) -> Option<Question> {
        question(serde_json::from_value(asked).unwrap())
    }

    fn form(properties: Value, required: Value) -> Value {
        json!({"mode": "form", "message": "Tell me", "requestedSchema": {
            "type": "object", "properties": properties, "required": required
        }})
    }

    fn page(url: &str) -> Value {
        json!({"mode": "url", "message": "Sign in", "url": url})
    }

    fn fields(question: Option<Question>) -> Vec<Field> {
        match question {
            Some(Question::Form { fields, .. }) => fields,
            other => panic!("not a form: {other:?}"),
        }
    }

    fn one(field: Value) -> Option<Input> {
        let question = read(form(json!({ "f": field }), json!([])))?;
        fields(Some(question)).pop().map(|field| field.input)
    }

    fn pairs(options: &[Choice]) -> Vec<(&str, &str)> {
        options.iter().map(|c| (&*c.value, &*c.label)).collect()
    }

    #[test]
    fn every_kind_of_field_is_read() {
        let text =
            json!({"type": "string", "format": "date-time", "maxLength": 40, "default": "x"});
        assert_eq!(
            one(text),
            Some(Input::Text {
                format: Some(TextFormat::DateTime),
                min: None,
                max: Some(40),
                default: Some("x".into()),
            })
        );
        let integer = json!({"type": "integer", "minimum": 1, "maximum": 9, "default": 3});
        assert_eq!(
            one(integer),
            Some(Input::Number {
                integer: true,
                min: Some(1.0),
                max: Some(9.0),
                default: Some(3.0),
            })
        );
        let number = one(json!({"type": "number", "minimum": 0.5}));
        assert!(matches!(
            number,
            Some(Input::Number { integer: false, min: Some(min), .. }) if min == 0.5
        ));
        let toggle = one(json!({"type": "boolean", "default": true}));
        assert_eq!(
            toggle,
            Some(Input::Toggle {
                default: Some(true)
            })
        );
    }

    #[test]
    fn every_kind_of_list_is_read_with_its_labels_and_order() {
        let titled = json!([{"const": "b", "title": "Blue"}, {"const": "a", "title": "Amber"}]);
        let named = [("b", "Blue"), ("a", "Amber")];
        let plain = [("b", "b"), ("a", "a")];
        let singles = [
            (json!({"type": "string", "oneOf": titled}), named),
            (json!({"type": "string", "enum": ["b", "a"]}), plain),
            (
                json!({"type": "string", "enum": ["b", "a"], "enumNames": ["Blue", "Amber"]}),
                named,
            ),
        ];
        for (field, expected) in singles {
            let Some(Input::One { options, .. }) = one(field) else {
                panic!("a pick-one list");
            };
            assert_eq!(pairs(&options), expected);
        }
        let multiples = [
            (json!({"anyOf": titled}), named),
            (json!({"type": "string", "enum": ["b", "a"]}), plain),
        ];
        for (items, expected) in multiples {
            let field = json!({"type": "array", "items": items, "minItems": 1, "default": ["a"]});
            let Some(Input::Many {
                options,
                min,
                default,
                ..
            }) = one(field)
            else {
                panic!("a pick-several list");
            };
            assert_eq!(pairs(&options), expected);
            assert_eq!((min, default), (Some(1), vec!["a".to_owned()]));
        }
    }

    #[test]
    fn fields_say_what_is_required_and_a_form_may_have_none() {
        let asked = form(
            json!({"name": {"type": "string", "title": "Name"}, "age": {"type": "integer"}}),
            json!(["name"]),
        );
        let read_fields = fields(read(asked));
        let required = |name: &str| {
            read_fields
                .iter()
                .find(|f| f.name == name)
                .unwrap()
                .required
        };
        assert!(required("name") && !required("age"));
        assert!(fields(read(form(json!({}), json!([])))).is_empty());
    }

    #[test]
    fn a_question_the_card_cannot_show_whole_is_refused() {
        let text = || json!({"f": {"type": "string"}});
        let mut long = form(text(), json!([]));
        long["message"] = "x".repeat(MAX_MESSAGE_CHARS + 1).into();
        let mut empty = form(text(), json!([]));
        empty["message"] = " ".into();
        let many: serde_json::Map<String, Value> = (0..=MAX_FIELDS)
            .map(|n| (n.to_string(), json!({"type": "string"})))
            .collect();
        let title = "x".repeat(MAX_LABEL_CHARS + 1);
        for refused in [
            long,
            empty,
            form(many.into(), json!([])),
            form(text(), json!(["missing"])),
            form(json!({"f": {"type": "string", "title": title}}), json!([])),
            form(json!({"f": {"type": "string", "enum": []}}), json!([])),
            form(
                json!({"f": {"type": "string", "enum": ["a", "a"]}}),
                json!([]),
            ),
            form(
                json!({"f": {"type": "string", "enum": ["a", "b"], "enumNames": ["Yes", "Yes "]}}),
                json!([]),
            ),
        ] {
            assert_eq!(read(refused.clone()), None, "{refused}");
        }
    }

    #[test]
    fn only_a_safe_page_is_offered() {
        let asked = read(page("https://Auth.Example.com/start?id=1"));
        let Some(Question::Link {
            url,
            host,
            encoded_host,
            ..
        }) = asked
        else {
            panic!("a page");
        };
        assert_eq!(url, "https://auth.example.com/start?id=1");
        assert_eq!((host.as_str(), encoded_host), ("auth.example.com", false));
        // A name in another alphabet is flagged.
        assert!(matches!(
            read(page("https://\u{430}pple.com/")),
            Some(Question::Link { encoded_host: true, host, .. }) if host.starts_with("xn--")
        ));
        assert!(read(page("http://localhost:3000/")).is_some());
        for refused in [
            "http://example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://user:pass@example.com/",
            "nope",
        ] {
            assert_eq!(read(page(refused)), None, "{refused}");
        }
    }

    #[test]
    fn answers_go_back_under_their_keys_with_the_untouched_state() {
        let asked = serde_json::from_value(confirmation()).unwrap();
        let pending = Pending::read(asked).unwrap();
        let (key, asked) = pending.requests[0].clone();
        let question = question(asked).unwrap();
        let content = serde_json::Map::from_iter([("choice".to_owned(), json!("ONCE"))]);
        let result = result_of(&question, QuestionAnswer::Accept { content });
        let results = InputResponses::from([(key, serde_json::to_value(result).unwrap())]);
        let reply = pending.reply(results);
        assert_eq!(reply.state.as_deref(), Some("opaque-state"));
        assert_eq!(
            serde_json::to_value(reply.responses).unwrap(),
            json!({"approval": {"action": "accept", "content": {"choice": "ONCE"}}})
        );
    }

    #[test]
    fn a_page_is_accepted_without_content_and_a_refusal_says_so() {
        let link = read(page("https://example.com/")).unwrap();
        let accept = QuestionAnswer::Accept {
            content: Default::default(),
        };
        let sent = |answer| serde_json::to_value(result_of(&link, answer)).unwrap();
        assert_eq!(sent(accept), json!({"action": "accept"}));
        assert_eq!(sent(QuestionAnswer::Decline), json!({"action": "decline"}));
    }

    #[test]
    fn a_state_alone_asks_nothing_and_goes_back() {
        let asked = json!({"resultType": "input_required", "requestState": "s"});
        let pending = Pending::read(serde_json::from_value(asked).unwrap()).unwrap();
        assert!(pending.requests.is_empty());
        let reply = pending.reply(InputResponses::new());
        assert_eq!((reply.responses, reply.state), (None, Some("s".into())));
    }

    #[test]
    fn what_is_not_for_the_user_is_not_answered() {
        let asked = json!({"resultType": "input_required", "inputRequests": {
            "roots": {"method": "roots/list"}
        }});
        let asked = serde_json::from_value(asked).unwrap();
        assert!(Pending::read(asked).is_none());
    }

    #[test]
    fn a_call_refused_until_a_page_is_visited_names_the_pages() {
        let error = |code: i32, data: Value| {
            serde_json::from_value::<ErrorData>(json!({"code": code, "message": "m", "data": data}))
                .unwrap()
        };
        let mut asked = page("https://example.com/");
        asked["elicitationId"] = "e-1".into();
        let pending = Pending::refused(&error(-32042, json!({"elicitations": [asked]}))).unwrap();
        assert_eq!(pending.requests.len(), 1);
        assert!(!pending.answers);
        let reply = pending.reply(InputResponses::from([("0".into(), json!({}))]));
        assert_eq!((reply.responses, reply.state), (None, None));
        for other in [
            error(
                -32000,
                json!({"elicitations": [page("https://example.com/")]}),
            ),
            error(-32042, json!({"elicitations": []})),
            error(
                -32042,
                json!({"elicitations": [form(json!({}), json!([]))]}),
            ),
            error(-32042, json!(null)),
        ] {
            assert!(Pending::refused(&other).is_none(), "{other:?}");
        }
    }

    #[tokio::test]
    async fn a_question_reaches_the_only_running_call() {
        let calls = Calls::default();
        let asked = || serde_json::from_value(page("https://example.com/")).unwrap();
        assert_eq!(calls.ask(asked()).await, Asked::Unanswered);

        let mut call = calls.listen();
        let declined = ElicitResult::new(ElicitationAction::Decline);
        let (answer, ()) = tokio::join!(calls.ask(asked()), async {
            let incoming = call.questions.recv().await.unwrap();
            let _ = incoming.answer.send(Asked::Answered(declined.clone()));
        });
        assert_eq!(answer, Asked::Answered(declined.clone()));

        // With two, the server does not say which one it asks for.
        let other = calls.listen();
        assert_eq!(calls.ask(asked()).await, Asked::Unanswered);
        assert!(call.questions.try_recv().is_err());
        drop(other);
        drop(call);
        assert_eq!(calls.ask(asked()).await, Asked::Unanswered);
    }
}
