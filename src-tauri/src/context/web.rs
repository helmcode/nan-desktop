use crate::browser::{DIALOG_TEXT_LABEL, page::wrap_fragment};
use serde_json::{Map, Value};

/// Fields of a browser result that the app writes itself: status, errors,
/// progress and notices that tell the model how to help the user.
const APP_FIELDS: [&str; 9] = [
    "ok",
    "summary",
    "error",
    "message",
    "timed_out",
    "done",
    "of",
    "download_blocked",
    "download_note",
];

/// The preview of a large browser result. The app's own fields come first,
/// outside the content markers. The rest of the result, website content
/// included, follows between fresh markers under the website warning, cut to
/// `chars` characters. A dialog note keeps its app part outside and the
/// dialog's text inside. A result that is not a JSON object is all fenced.
pub(super) fn preview(content: &str, chars: usize) -> String {
    let Ok(Value::Object(mut site)) = serde_json::from_str::<Value>(content) else {
        return wrap_fragment(&take(content, chars));
    };
    let mut app = Map::new();
    for key in APP_FIELDS {
        if let Some(value) = site.remove(key) {
            app.insert(key.to_owned(), value);
        }
    }
    if let Some(Value::Array(notes)) = site.get_mut("dialogs") {
        let mut guidance = Vec::new();
        for note in notes.iter_mut() {
            let Some((head, text)) = note.as_str().and_then(|n| n.split_once(DIALOG_TEXT_LABEL))
            else {
                continue;
            };
            guidance.push(Value::String(format!(
                "{head}Its text is website content, shown between the markers below."
            )));
            *note = Value::String(text.to_owned());
        }
        if !guidance.is_empty() {
            app.insert("dialogs".to_owned(), guidance.into());
        }
    }
    let fenced = wrap_fragment(&take(&Value::Object(site).to_string(), chars));
    if app.is_empty() {
        fenced
    } else {
        format!("{}\n{fenced}", Value::Object(app))
    }
}

fn take(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}
