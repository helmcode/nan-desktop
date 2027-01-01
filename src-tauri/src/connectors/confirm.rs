//! A question the server asks the user before it finishes a tool call.
//!
//! A server with the current protocol can answer `tools/call` with
//! `input_required`: a form to show the user and an opaque state. The app
//! shows the form as a card and repeats the call with the answer. Only the
//! form a confirmation needs is understood: one question with one required
//! field, whose value is picked from a list. Anything else is refused, so
//! the user is never shown a question with parts missing.

use std::collections::BTreeSet;

use rmcp::model::{
    CallToolResult, ElicitRequestParams, ElicitResult, ElicitationAction, EnumSchema, InputRequest,
    InputRequiredResult, InputResponses, PrimitiveSchemaDefinition, SingleSelectEnumSchema,
};
use serde_json::json;

use crate::tools::ConfirmChoice;

/// Longest message shown, in characters. A longer one is refused: cut, it
/// could hide what the user agrees to.
const MAX_MESSAGE_CHARS: usize = 8000;
const MAX_CHOICES: usize = 12;
/// Longest option value or label, in characters.
const MAX_CHOICE_CHARS: usize = 200;

/// What a server answers to a tool call.
#[derive(Debug, Clone)]
pub enum CallAnswer {
    Done(Box<CallToolResult>),
    /// The call waits for the user.
    Asks(Box<InputRequiredResult>),
}

/// The user's answer, to send with the repeated call.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub responses: InputResponses,
    /// The server's state, exactly as it came.
    pub state: Option<String>,
}

/// A question the card can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The server's text, Markdown.
    pub message: String,
    /// The server's options, in its order.
    pub choices: Vec<ConfirmChoice>,
    request: String,
    field: String,
    state: Option<String>,
}

impl Question {
    /// The question in `asked`, or `None` when the app cannot show all of it.
    pub fn read(asked: InputRequiredResult) -> Option<Self> {
        let mut requests = asked.input_requests?.into_iter();
        let (request, InputRequest::Elicitation(form)) = requests.next()? else {
            return None;
        };
        let ElicitRequestParams::FormElicitationParams {
            message,
            requested_schema,
            ..
        } = form.params
        else {
            return None;
        };
        let required = requested_schema.required.unwrap_or_default();
        let mut fields = requested_schema.properties.into_iter();
        let (field, PrimitiveSchemaDefinition::Enum(options)) = fields.next()? else {
            return None;
        };
        let alone = requests.next().is_none() && fields.next().is_none() && required == [&*field];
        let choices = choices_of(options)?;
        let shown = !message.trim().is_empty() && message.chars().count() <= MAX_MESSAGE_CHARS;
        (alone && shown).then_some(Self {
            message,
            choices,
            request,
            field,
            state: asked.request_state,
        })
    }

    /// The reply that picks `value`, and its place among the options (from
    /// 1); `None` when the server did not offer it.
    pub fn pick(self, value: &str) -> Option<(Reply, usize)> {
        let place = self.choices.iter().position(|c| c.value == value)? + 1;
        let result =
            ElicitResult::new(ElicitationAction::Accept).with_content(json!({ self.field: value }));
        let result = serde_json::to_value(result).ok()?;
        let reply = Reply {
            responses: InputResponses::from([(self.request, result)]),
            state: self.state,
        };
        Some((reply, place))
    }
}

/// The options of a pick-one list, each with the server's label or, without
/// one, its value. `None` when two could be confused or one cannot be shown.
fn choices_of(options: EnumSchema) -> Option<Vec<ConfirmChoice>> {
    let pairs: Vec<(String, String)> = match options {
        EnumSchema::Single(SingleSelectEnumSchema::Titled(list)) => {
            let titled = list.one_of.into_iter();
            titled.map(|option| (option.const_, option.title)).collect()
        }
        EnumSchema::Single(SingleSelectEnumSchema::Untitled(list)) => {
            list.enum_.into_iter().map(|v| (v.clone(), v)).collect()
        }
        EnumSchema::Legacy(list) => {
            let labels = list.enum_names.unwrap_or_else(|| list.enum_.clone());
            if labels.len() != list.enum_.len() {
                return None;
            }
            list.enum_.into_iter().zip(labels).collect()
        }
        _ => return None,
    };
    let readable = |text: &str| !text.trim().is_empty() && text.chars().count() <= MAX_CHOICE_CHARS;
    let values: BTreeSet<&str> = pairs.iter().map(|(value, _)| value.as_str()).collect();
    let labels: BTreeSet<&str> = pairs.iter().map(|(_, label)| label.trim()).collect();
    let clear = (1..=MAX_CHOICES).contains(&pairs.len())
        && values.len() == pairs.len()
        && labels.len() == pairs.len()
        && pairs.iter().all(|(v, l)| readable(v) && readable(l));
    let choice = |(value, label)| ConfirmChoice { value, label };
    clear.then(|| pairs.into_iter().map(choice).collect())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::super::test_support::confirmation;
    use super::*;

    fn read(asked: Value) -> Option<Question> {
        Question::read(serde_json::from_value(asked).unwrap())
    }

    /// The mock's question with its one field replaced by `field`.
    fn with_field(field: Value) -> Value {
        let mut asked = confirmation();
        asked["inputRequests"]["approval"]["params"]["requestedSchema"]["properties"]["choice"] =
            field;
        asked
    }

    fn labels(question: &Question) -> Vec<(&str, &str)> {
        let choices = question.choices.iter();
        choices.map(|c| (&*c.value, &*c.label)).collect()
    }

    #[test]
    fn the_options_are_the_servers_with_its_labels_and_order() {
        let question = read(confirmation()).unwrap();
        assert!(question.message.contains("**someone@example.com**"));
        let expected = [
            ("ONCE", "Allow once"),
            ("ALWAYS", "Always allow"),
            ("DENY", "Deny"),
        ];
        assert_eq!(labels(&question), expected);

        let titled = json!({"type": "string", "oneOf": [
            {"const": "y", "title": "Yes"}, {"const": "n", "title": "No"}
        ]});
        let question = read(with_field(titled)).unwrap();
        assert_eq!(labels(&question), [("y", "Yes"), ("n", "No")]);

        let plain = json!({"type": "string", "enum": ["Yes", "No"]});
        let question = read(with_field(plain)).unwrap();
        assert_eq!(labels(&question), [("Yes", "Yes"), ("No", "No")]);
    }

    #[test]
    fn a_pick_carries_the_value_and_the_state_untouched() {
        let (reply, place) = read(confirmation()).unwrap().pick("DENY").unwrap();
        assert_eq!(place, 3);
        assert_eq!(reply.state.as_deref(), Some("opaque-state"));
        assert_eq!(
            json!(reply.responses),
            json!({"approval": {"action": "accept", "content": {"choice": "DENY"}}})
        );
        assert!(read(confirmation()).unwrap().pick("OTHER").is_none());
    }

    #[test]
    fn a_question_the_card_cannot_show_whole_is_refused() {
        for field in [
            json!({"type": "string"}),
            json!({"type": "boolean"}),
            json!({"type": "array", "items": {"type": "string", "enum": ["a", "b"]}}),
            json!({"type": "string", "enum": []}),
            json!({"type": "string", "enum": ["a", "a"]}),
            json!({"type": "string", "enum": ["a", "b"], "enumNames": ["Yes"]}),
            json!({"type": "string", "enum": ["a", "b"], "enumNames": ["Yes", "Yes "]}),
            json!({"type": "string", "enum": ["a", " "]}),
        ] {
            assert_eq!(read(with_field(field.clone())), None, "{field}");
        }

        let params = |change: &dyn Fn(&mut Value)| {
            let mut asked = confirmation();
            change(&mut asked["inputRequests"]["approval"]["params"]);
            asked
        };
        let second_field = params(&|p| {
            p["requestedSchema"]["properties"]["why"] = json!({"type": "string"});
        });
        let optional = params(&|p| p["requestedSchema"]["required"] = json!([]));
        let empty = params(&|p| p["message"] = json!(" "));
        let long = params(&|p| p["message"] = json!("x".repeat(MAX_MESSAGE_CHARS + 1)));
        let page = params(&|p| {
            *p = json!({"mode": "url", "message": "Open", "url": "https://example.com"});
        });
        let mut two = confirmation();
        two["inputRequests"]["other"] = two["inputRequests"]["approval"].clone();
        let mut none = confirmation();
        none["inputRequests"] = json!({});
        for asked in [second_field, optional, empty, long, page, two, none] {
            assert_eq!(read(asked.clone()), None, "{asked}");
        }
    }
}
