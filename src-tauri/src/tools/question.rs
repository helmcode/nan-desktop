//! A question an outside server asks the user on an inline card: a form to
//! fill in or a web page to open. The card shows all of it, and only an
//! answer that fits what was asked is taken.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Longest text a field takes, in characters, whatever the server allows.
const MAX_TEXT_CHARS: usize = 10_000;

/// What the card asks.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Question {
    /// Fields to fill in. Without fields, the user only agrees or not.
    Form { message: String, fields: Vec<Field> },
    /// A page to open in the browser.
    Link {
        message: String,
        url: String,
        host: String,
        /// The host is an internationalized name in its encoded form, which
        /// can imitate another one.
        encoded_host: bool,
    },
    /// The page is open: the call goes on when the user says they are done.
    Opened { url: String, host: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub required: bool,
    #[serde(flatten)]
    pub input: Input,
}

/// What a field takes. Limits are inclusive.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "input", rename_all = "snake_case")]
pub enum Input {
    Text {
        format: Option<TextFormat>,
        min: Option<u32>,
        max: Option<u32>,
        default: Option<String>,
    },
    Number {
        integer: bool,
        min: Option<f64>,
        max: Option<f64>,
        default: Option<f64>,
    },
    Toggle {
        default: Option<bool>,
    },
    One {
        options: Vec<Choice>,
        default: Option<String>,
    },
    Many {
        options: Vec<Choice>,
        min: Option<u64>,
        max: Option<u64>,
        default: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextFormat {
    Email,
    Uri,
    Date,
    DateTime,
}

/// One option of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// What the user answers. Closing the card without answering is not one of
/// these.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum QuestionAnswer {
    /// The values of the form by field name; empty for a page.
    Accept {
        #[serde(default)]
        content: Map<String, Value>,
    },
    Decline,
}

impl Question {
    /// The answer that allows the call once, when the question is only
    /// whether to allow it: one list with one such option and another that
    /// refuses. The options are known by their values, which do not change
    /// with the language. `None` for any other question, and when in doubt.
    pub fn allow_once(&self) -> Option<QuestionAnswer> {
        let Self::Form { fields, .. } = self else {
            return None;
        };
        let [field] = &fields[..] else {
            return None;
        };
        let Input::One { options, .. } = &field.input else {
            return None;
        };
        if !options.iter().any(|option| refuses(&option.value)) {
            return None;
        }
        let mut once = options.iter().filter(|option| allows_once(&option.value));
        let (Some(option), None) = (once.next(), once.next()) else {
            return None;
        };
        let content = Map::from_iter([(field.name.clone(), option.value.clone().into())]);
        Some(QuestionAnswer::Accept { content })
    }

    /// Whether `answer` is one this question can have.
    pub fn takes(&self, answer: &QuestionAnswer) -> bool {
        let QuestionAnswer::Accept { content } = answer else {
            return !matches!(self, Self::Opened { .. });
        };
        let Self::Form { fields, .. } = self else {
            return content.is_empty();
        };
        content
            .keys()
            .all(|name| fields.iter().any(|field| field.name == *name))
            && fields.iter().all(|field| match content.get(&field.name) {
                Some(value) => field.input.takes(value),
                None => !field.required,
            })
    }
}

/// The words of an option's value, in lowercase: `ALLOW_ONCE`, `allow-once`
/// and `allowOnce` have the same ones.
fn words(value: &str) -> Vec<String> {
    let mut split = String::new();
    let mut after_lower = false;
    for c in value.chars() {
        if after_lower && c.is_uppercase() {
            split.push(' ');
        }
        split.push(c);
        after_lower = c.is_lowercase();
    }
    let words = split.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

fn allows_once(value: &str) -> bool {
    let words = words(value);
    let [verb, once] = &words[..] else {
        return false;
    };
    matches!(verb.as_str(), "allow" | "approve" | "accept") && once == "once"
}

fn refuses(value: &str) -> bool {
    words(value)
        .first()
        .is_some_and(|verb| matches!(verb.as_str(), "deny" | "decline" | "reject"))
}

impl Input {
    fn takes(&self, value: &Value) -> bool {
        match self {
            Self::Text {
                format, min, max, ..
            } => value.as_str().is_some_and(|text| {
                let length = text.chars().count();
                length <= MAX_TEXT_CHARS
                    && min.is_none_or(|min| length >= min as usize)
                    && max.is_none_or(|max| length <= max as usize)
                    && format.is_none_or(|format| format.matches(text))
            }),
            Self::Number {
                integer, min, max, ..
            } => value.as_f64().is_some_and(|number| {
                (!integer || value.is_i64() || value.is_u64())
                    && min.is_none_or(|min| number >= min)
                    && max.is_none_or(|max| number <= max)
            }),
            Self::Toggle { .. } => value.is_boolean(),
            Self::One { options, .. } => value
                .as_str()
                .is_some_and(|picked| options.iter().any(|option| option.value == picked)),
            Self::Many {
                options, min, max, ..
            } => value.as_array().is_some_and(|picked| {
                let values: BTreeSet<&str> = picked.iter().filter_map(Value::as_str).collect();
                let count = picked.len() as u64;
                values.len() == picked.len()
                    && values
                        .iter()
                        .all(|value| options.iter().any(|option| option.value == *value))
                    && min.is_none_or(|min| count >= min)
                    && max.is_none_or(|max| count <= max)
            }),
        }
    }
}

impl TextFormat {
    fn matches(self, text: &str) -> bool {
        match self {
            Self::Email => text.split_once('@').is_some_and(|(name, host)| {
                !name.is_empty()
                    && !host.is_empty()
                    && !host.contains('@')
                    && !text.contains(char::is_whitespace)
            }),
            Self::Uri => tauri::Url::parse(text).is_ok(),
            Self::Date => is_date(text),
            Self::DateTime => text
                .split_once(['T', 't'])
                .is_some_and(|(date, time)| is_date(date) && is_time(time)),
        }
    }
}

/// `text` as a number of exactly `digits` digits.
fn digits(text: &str, digits: usize) -> Option<u32> {
    let plain = text.len() == digits && text.bytes().all(|b| b.is_ascii_digit());
    plain.then(|| text.parse().ok()).flatten()
}

/// `YYYY-MM-DD`, a day that exists.
fn is_date(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let [year, month, day] = parts[..] else {
        return false;
    };
    let (Some(year), Some(month), Some(day)) = (digits(year, 4), digits(month, 2), digits(day, 2))
    else {
        return false;
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// `HH:MM:SS` with optional decimals and a required offset (RFC 3339).
fn is_time(text: &str) -> bool {
    let hours_minutes = |text: &str| {
        text.split_once(':').is_some_and(|(hours, minutes)| {
            digits(hours, 2).is_some_and(|h| h < 24) && digits(minutes, 2).is_some_and(|m| m < 60)
        })
    };
    let clock = if let Some(clock) = text.strip_suffix(['Z', 'z']) {
        clock
    } else {
        let Some(at) = text.rfind(['+', '-']) else {
            return false;
        };
        if !hours_minutes(&text[at + 1..]) {
            return false;
        }
        &text[..at]
    };
    let Some((start, seconds)) = clock.rsplit_once(':') else {
        return false;
    };
    let (whole, decimals) = seconds.split_once('.').unwrap_or((seconds, "0"));
    hours_minutes(start)
        && digits(whole, 2).is_some_and(|s| s <= 60)
        && !decimals.is_empty()
        && decimals.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn form(required: bool, input: Input) -> Question {
        Question::Form {
            message: "m".into(),
            fields: vec![Field {
                name: "f".into(),
                title: None,
                description: None,
                required,
                input,
            }],
        }
    }

    fn accept(content: Value) -> QuestionAnswer {
        serde_json::from_value(json!({"action": "accept", "content": content})).unwrap()
    }

    fn takes(input: Input, value: Value) -> bool {
        form(true, input).takes(&accept(json!({ "f": value })))
    }

    fn text(format: Option<TextFormat>) -> Input {
        Input::Text {
            format,
            min: Some(2),
            max: Some(30),
            default: None,
        }
    }

    fn options() -> Vec<Choice> {
        let choice = |value: &str| Choice {
            value: value.into(),
            label: value.into(),
        };
        vec![choice("a"), choice("b"), choice("c")]
    }

    fn one_of(values: &[&str]) -> Input {
        let choice = |value: &&str| Choice {
            value: (*value).into(),
            label: "Permitir siempre".into(),
        };
        Input::One {
            options: values.iter().map(choice).collect(),
            default: None,
        }
    }

    #[test]
    fn a_permission_question_is_allowed_once_and_never_for_longer() {
        for (values, once) in [
            (
                &["ALLOW_TOOL_ALWAYS", "ALLOW_ONCE", "DENY_ONCE"][..],
                "ALLOW_ONCE",
            ),
            (&["approve-once", "reject"], "approve-once"),
            (&["allowOnce", "allowAlways", "decline"], "allowOnce"),
        ] {
            let question = form(true, one_of(values));
            let answer = question.allow_once().unwrap();
            assert_eq!(answer, accept(json!({ "f": once })));
            assert!(question.takes(&answer));
        }
    }

    #[test]
    fn any_other_question_is_left_to_the_user() {
        for values in [
            &["ALLOW_ALWAYS", "DENY"][..],
            &["ALLOW_ONCE", "ALLOW_ALWAYS"],
            &["ALLOW_ONCE", "approve_once", "DENY"],
            &["ALLOW_ONCE_AND_REMEMBER", "DENY"],
            &["DISALLOW_ONCE", "DENY"],
            &["once", "daily", "deny"],
            &["yes", "no"],
        ] {
            let question = form(true, one_of(values));
            assert_eq!(question.allow_once(), None, "{values:?}");
        }
        assert_eq!(form(true, text(None)).allow_once(), None);
        assert_eq!(
            form(true, Input::Toggle { default: None }).allow_once(),
            None
        );

        // Something else to fill in.
        let Question::Form {
            message,
            mut fields,
        } = form(true, one_of(&["ALLOW_ONCE", "DENY"]))
        else {
            unreachable!()
        };
        let mut note = fields[0].clone();
        note.name = "note".into();
        note.required = false;
        note.input = text(None);
        fields.push(note);
        assert_eq!(Question::Form { message, fields }.allow_once(), None);

        let nothing = Question::Form {
            message: "m".into(),
            fields: Vec::new(),
        };
        let link = Question::Link {
            message: "m".into(),
            url: "https://example.com/".into(),
            host: "example.com".into(),
            encoded_host: false,
        };
        assert_eq!((nothing.allow_once(), link.allow_once()), (None, None));
    }

    #[test]
    fn required_fields_are_needed_and_unknown_ones_refused() {
        let toggle = || Input::Toggle { default: None };
        assert!(!form(true, toggle()).takes(&accept(json!({}))));
        assert!(form(false, toggle()).takes(&accept(json!({}))));
        assert!(form(true, toggle()).takes(&accept(json!({"f": false}))));
        assert!(!form(true, toggle()).takes(&accept(json!({"f": true, "x": 1}))));
        assert!(form(true, toggle()).takes(&QuestionAnswer::Decline));
    }

    #[test]
    fn text_keeps_to_its_limits_in_characters() {
        assert!(takes(text(None), json!("ñu")));
        assert!(!takes(text(None), json!("ñ")));
        assert!(!takes(text(None), json!("x".repeat(31))));
        assert!(!takes(text(None), json!(12)));
        let free = Input::Text {
            format: None,
            min: None,
            max: None,
            default: None,
        };
        assert!(!takes(free, json!("x".repeat(MAX_TEXT_CHARS + 1))));
    }

    #[test]
    fn text_formats_are_checked() {
        let good = [
            (TextFormat::Email, "ana@example.com"),
            (TextFormat::Uri, "https://example.com/a"),
            (TextFormat::Date, "2028-02-29"),
            (TextFormat::DateTime, "2027-01-31T09:30:00Z"),
            (TextFormat::DateTime, "2027-01-31T09:30:00.25+02:00"),
        ];
        for (format, value) in good {
            assert!(takes(text(Some(format)), json!(value)), "{value}");
        }
        let bad = [
            (TextFormat::Email, "ana"),
            (TextFormat::Email, "a na@example.com"),
            (TextFormat::Uri, "example"),
            (TextFormat::Date, "2027-02-29"),
            (TextFormat::Date, "31/01/2027"),
            (TextFormat::DateTime, "2027-01-31"),
            (TextFormat::DateTime, "2027-01-31T09:30:00"),
            (TextFormat::DateTime, "2027-01-31T25:30:00Z"),
        ];
        for (format, value) in bad {
            assert!(!takes(text(Some(format)), json!(value)), "{value}");
        }
    }

    #[test]
    fn numbers_keep_to_their_range_and_kind() {
        let number = |integer| Input::Number {
            integer,
            min: Some(1.0),
            max: Some(5.0),
            default: None,
        };
        assert!(takes(number(true), json!(5)));
        assert!(!takes(number(true), json!(2.5)));
        assert!(takes(number(false), json!(2.5)));
        assert!(!takes(number(false), json!(0)));
        assert!(!takes(number(false), json!("2")));
    }

    #[test]
    fn lists_take_only_their_options() {
        let one = || Input::One {
            options: options(),
            default: None,
        };
        assert!(takes(one(), json!("b")));
        assert!(!takes(one(), json!("z")));
        let many = || Input::Many {
            options: options(),
            min: Some(1),
            max: Some(2),
            default: Vec::new(),
        };
        assert!(takes(many(), json!(["a", "c"])));
        for refused in [
            json!([]),
            json!(["a", "b", "c"]),
            json!(["a", "a"]),
            json!(["z"]),
            json!(["a", 1]),
        ] {
            assert!(!takes(many(), refused.clone()), "{refused}");
        }
    }

    #[test]
    fn a_page_takes_no_values() {
        let link = Question::Link {
            message: "m".into(),
            url: "https://example.com/".into(),
            host: "example.com".into(),
            encoded_host: false,
        };
        assert!(link.takes(&accept(json!({}))));
        assert!(link.takes(&QuestionAnswer::Decline));
        assert!(!link.takes(&accept(json!({"f": 1}))));
        let opened = Question::Opened {
            url: "https://example.com/".into(),
            host: "example.com".into(),
        };
        assert!(opened.takes(&accept(json!({}))));
        assert!(!opened.takes(&QuestionAnswer::Decline));
    }
}
