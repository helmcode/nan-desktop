//! Connector tools as the model sees them: names, definitions and results.
//!
//! Each enabled tool of a connected connector is offered as
//! `c<id8>__<tool>`, within the OpenAI function-name limits (at most 64
//! characters of `[A-Za-z0-9_-]`). [`ToolMap`] maps that name back to the
//! connector and the MCP tool name, and the connector's name leads the
//! description so the model knows where each tool comes from.

use std::collections::{BTreeMap, HashMap};

use rmcp::model::{CallToolResult, ContentBlock, ResourceContents, Tool};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::permissions::Risk;
use crate::tools::MAX_OUTPUT_BYTES;

/// Longest function name the model APIs accept.
const MAX_NAME_LEN: usize = 64;
/// Longest description offered to the model, in characters.
const MAX_DESCRIPTION_CHARS: usize = 1024;
/// Largest image (base64 characters) passed on to a vision model.
const MAX_IMAGE_CHARS: usize = 8 * 1024 * 1024;
/// Image types the model APIs accept.
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// An enabled tool of a connected connector.
#[derive(Debug, Clone)]
pub struct ChatTool {
    pub connector_id: String,
    pub connector: String,
    pub tool: Tool,
}

/// A tool offered in this reply, found by the name the model calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    pub connector_id: String,
    /// What the cards call it.
    pub connector: String,
    /// The MCP tool name sent in `tools/call`.
    pub tool: String,
    /// The tool's risk class from its annotations when it was offered.
    pub risk: Risk,
    /// The tool has an MCP App view.
    pub app: bool,
}

/// The connector tools of one reply: model names in offer order, each with
/// its definition.
#[derive(Debug, Default, Clone)]
pub struct ToolMap {
    by_name: HashMap<String, Offered>,
    definitions: Vec<Value>,
}

impl ToolMap {
    /// Name every tool (see [`unique_name`]). A tool whose name collides
    /// with an earlier one even after the hash suffix is left out.
    pub fn new(tools: &[ChatTool]) -> Self {
        let mut map = Self::default();
        for entry in tools {
            let Some(name) = unique_name(&map.by_name, &entry.connector_id, &entry.tool.name)
            else {
                continue;
            };
            map.definitions.push(definition(&name, entry));
            map.by_name.insert(
                name,
                Offered {
                    connector_id: entry.connector_id.clone(),
                    connector: entry.connector.clone(),
                    tool: entry.tool.name.to_string(),
                    risk: risk_of(&entry.tool),
                    app: super::apps::resource_uri(&entry.tool).is_some(),
                },
            );
        }
        map
    }

    /// Have the cards say which plugin each connector is of, by its id, when
    /// the two are called differently. The model is not told.
    pub fn with_plugins(mut self, names: &BTreeMap<String, String>) -> Self {
        for offered in self.by_name.values_mut() {
            if let Some(plugin) = names.get(&offered.connector_id)
                && *plugin != offered.connector
            {
                offered.connector = format!("{} · {plugin}", offered.connector);
            }
        }
        self
    }

    pub fn get(&self, name: &str) -> Option<&Offered> {
        self.by_name.get(name)
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    pub(super) fn schemas(&self) -> &[Value] {
        &self.definitions
    }

    /// OpenAI function definitions, in offer order.
    pub fn definitions(&self) -> Vec<Value> {
        self.definitions.clone()
    }
}

/// The risk class of `tool` from its annotations. Only explicit hints
/// count: most servers do not annotate their tools, which then write.
pub fn risk_of(tool: &Tool) -> Risk {
    let hints = tool.annotations.as_ref();
    Risk::for_connector(
        hints.and_then(|a| a.read_only_hint) == Some(true),
        hints.and_then(|a| a.destructive_hint) == Some(true),
    )
}

/// `c<id8>__<tool>`: the first 8 characters of the connector id and the
/// tool name with every character outside `[A-Za-z0-9_-]` replaced by `_`,
/// cut to 64 characters.
pub fn model_name(connector_id: &str, tool: &str) -> String {
    let id8: String = connector_id.chars().take(8).map(safe_char).collect();
    let tool: String = tool.chars().map(safe_char).collect();
    let mut name = format!("c{id8}__{tool}");
    name.truncate(MAX_NAME_LEN);
    name
}

fn safe_char(c: char) -> char {
    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
        c
    } else {
        '_'
    }
}

/// [`model_name`] when it is the tool name unchanged and still free;
/// otherwise (characters were replaced, the name was cut, or it is taken)
/// a shorter base with 8 hex characters of a hash of the connector id and
/// the exact tool name. An unchanged name therefore never depends on the
/// order of the tools.
fn unique_name(taken: &HashMap<String, Offered>, connector_id: &str, tool: &str) -> Option<String> {
    let name = model_name(connector_id, tool);
    let id8: String = connector_id.chars().take(8).collect();
    if name == format!("c{id8}__{tool}") && !taken.contains_key(&name) {
        return Some(name);
    }
    let digest = Sha256::digest(format!("{connector_id}\0{tool}").as_bytes());
    let suffix: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    let mut base = name;
    base.truncate(MAX_NAME_LEN - suffix.len() - 1);
    let hashed = format!("{base}_{suffix}");
    (!taken.contains_key(&hashed)).then_some(hashed)
}

fn definition(name: &str, entry: &ChatTool) -> Value {
    let what = entry
        .tool
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .or(entry.tool.title.as_deref())
        .unwrap_or(&entry.tool.name);
    let description: String = format!("{} (connector): {what}", entry.connector)
        .chars()
        .take(MAX_DESCRIPTION_CHARS)
        .collect();
    let mut parameters = Value::Object(entry.tool.input_schema.as_ref().clone());
    if parameters.get("type").is_none() {
        parameters["type"] = "object".into();
    }
    json!({
        "type": "function",
        "function": { "name": name, "description": description, "parameters": parameters },
    })
}

/// A tool result ready for the model and the call card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// The text the model reads (an error object when the tool failed).
    pub content: String,
    /// The newest image as a data URL, only when images may be sent.
    pub image: Option<String>,
    /// The result text the card shows (bounded, without the error wrapper).
    pub preview: String,
    pub truncated: bool,
    pub is_error: bool,
}

/// Turn an MCP result into what the model reads: the text parts joined,
/// embedded text resources inlined, links named, the last image kept for a
/// model that sees images (`images`), and the text cut to
/// `MAX_OUTPUT_BYTES` with a note when longer.
pub fn convert(result: &CallToolResult, images: bool) -> Converted {
    let mut parts: Vec<String> = Vec::new();
    let mut image = None;
    for block in &result.content {
        match block {
            ContentBlock::Text(text) => parts.push(text.text.clone()),
            ContentBlock::Image(picture) => {
                let usable = IMAGE_TYPES.contains(&picture.mime_type.as_str())
                    && picture.data.len() <= MAX_IMAGE_CHARS;
                if images && usable {
                    image = Some(format!(
                        "data:{};base64,{}",
                        picture.mime_type, picture.data
                    ));
                    parts.push("[The tool returned an image, attached below.]".into());
                } else {
                    parts.push("[The tool returned an image that cannot be shown here.]".into());
                }
            }
            ContentBlock::Resource(embedded) => match &embedded.resource {
                ResourceContents::TextResourceContents { uri, text, .. } => {
                    parts.push(format!("[resource: {uri}]\n{text}"));
                }
                ResourceContents::BlobResourceContents { uri, .. } => {
                    parts.push(format!("[binary resource: {uri}]"));
                }
                _ => parts.push("[resource that cannot be shown here]".into()),
            },
            ContentBlock::ResourceLink(link) => {
                parts.push(format!("[resource link: {}]", link.uri))
            }
            _ => parts.push("[The tool returned content that cannot be shown here.]".into()),
        }
    }
    if parts.is_empty()
        && let Some(structured) = &result.structured_content
    {
        parts.push(structured.to_string());
    }
    let text = if parts.is_empty() {
        "(The tool returned no content.)".to_string()
    } else {
        parts.join("\n\n")
    };
    let (mut text, truncated) = cut(text, MAX_OUTPUT_BYTES);
    if truncated {
        text.push_str(&format!(
            "\n\n[Result truncated: only the first {MAX_OUTPUT_BYTES} bytes are shown.]"
        ));
    }
    let is_error = result.is_error == Some(true);
    let content = if is_error {
        crate::browser::tools::error("tool_error", &text)
    } else {
        text.clone()
    };
    Converted {
        content,
        image,
        preview: preview(&text),
        truncated,
        is_error,
    }
}

/// Longest text a call card shows, in bytes.
pub const PREVIEW_BYTES: usize = 4000;

/// `text` cut to [`PREVIEW_BYTES`] for a call card.
pub fn preview(text: &str) -> String {
    let (mut cut_text, cut_short) = cut(text.to_string(), PREVIEW_BYTES);
    if cut_short {
        cut_text.push('…');
    }
    cut_text
}

/// `text` cut to at most `max` bytes on a character boundary, and whether
/// anything was cut.
fn cut(mut text: String, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmcp::model::{ContentBlock, ToolAnnotations};

    use super::*;

    fn tool(name: &str) -> Tool {
        let schema: serde_json::Map<String, Value> = serde_json::from_value(
            json!({"type": "object", "properties": {"q": {"type": "string"}}}),
        )
        .unwrap_or_default();
        Tool::new(name.to_string(), format!("Does {name}"), Arc::new(schema))
    }

    fn entry(id: &str, connector: &str, tool: Tool) -> ChatTool {
        ChatTool {
            connector_id: id.into(),
            connector: connector.into(),
            tool,
        }
    }

    #[test]
    fn names_carry_the_connector_id_and_a_safe_tool_name() {
        assert_eq!(
            model_name("0123456789abcdef", "search"),
            "c01234567__search"
        );
        assert_eq!(
            model_name("0123456789abcdef", "files.read/v2 ñ"),
            "c01234567__files_read_v2__"
        );
        let long = model_name("0123456789abcdef", &"x".repeat(200));
        assert_eq!(long.len(), 64);
        assert!(long.starts_with("c01234567__xxx"));
    }

    #[test]
    fn a_card_says_the_plugin_only_if_it_is_called_differently() {
        let map = ToolMap::new(&[
            entry("aaaaaaaa11", "Docs", tool("search")),
            entry("bbbbbbbb22", "Tickets", tool("search")),
        ]);
        let before = map.definitions();
        let names = [("aaaaaaaa11", "Docs"), ("bbbbbbbb22", "Triage")];
        let names = names.map(|(id, plugin)| (id.to_owned(), plugin.to_owned()));
        let map = map.with_plugins(&names.into());
        let card = |name| map.get(name).map(|o| o.connector.as_str());
        assert_eq!(card("caaaaaaaa__search"), Some("Docs"));
        assert_eq!(card("cbbbbbbbb__search"), Some("Tickets · Triage"));
        assert_eq!(map.definitions(), before);
    }

    #[test]
    fn two_connectors_with_the_same_tool_both_get_a_name() {
        let map = ToolMap::new(&[
            entry("aaaaaaaa11", "Docs", tool("search")),
            entry("bbbbbbbb22", "Tickets", tool("search")),
        ]);
        let docs = map.get("caaaaaaaa__search").map(|o| o.connector.as_str());
        let tickets = map.get("cbbbbbbbb__search").map(|o| o.connector.as_str());
        assert_eq!((docs, tickets), (Some("Docs"), Some("Tickets")));
        let defs = map.definitions();
        assert_eq!(defs.len(), 2);
        assert_eq!(
            defs[0]["function"]["description"],
            "Docs (connector): Does search"
        );
    }

    fn names(map: &ToolMap) -> Vec<String> {
        map.definitions()
            .iter()
            .filter_map(|d| d["function"]["name"].as_str().map(str::to_owned))
            .collect()
    }

    #[test]
    fn changed_names_always_get_a_hash_suffix_whatever_the_order() {
        let dotted = || entry("aaaaaaaa11", "Docs", tool("a.b"));
        let plain = || entry("aaaaaaaa11", "Docs", tool("a_b"));
        for map in [
            ToolMap::new(&[dotted(), plain()]),
            ToolMap::new(&[plain(), dotted()]),
        ] {
            let names = names(&map);
            assert_eq!(names.len(), 2);
            assert_eq!(
                map.get("caaaaaaaa__a_b").map(|o| o.tool.as_str()),
                Some("a_b")
            );
            let hashed = names
                .iter()
                .find(|name| name.as_str() != "caaaaaaaa__a_b")
                .cloned()
                .unwrap_or_default();
            assert!(hashed.starts_with("caaaaaaaa__a_b_") && hashed.len() == 23);
            assert_eq!(map.get(&hashed).map(|o| o.tool.as_str()), Some("a.b"));
        }
        // The suffix is stable across replies.
        let again = ToolMap::new(&[dotted(), plain()]);
        assert_eq!(names(&again), names(&ToolMap::new(&[dotted(), plain()])));
    }

    #[test]
    fn cut_names_get_a_hash_suffix_too() {
        let long = "x".repeat(200);
        let map = ToolMap::new(&[entry("aaaaaaaa11", "Docs", tool(&long))]);
        let names = names(&map);
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].len(), 64);
        assert!(!names[0].ends_with("xxxxxxxx"));
        assert_eq!(map.get(&names[0]).map(|o| o.tool.len()), Some(200));
    }

    #[test]
    fn offered_tools_carry_their_risk_and_schemas_get_an_object_type() {
        let mut wipe = tool("wipe");
        wipe.annotations = Some(ToolAnnotations::new().destructive(true));
        wipe.input_schema = Arc::new(serde_json::Map::new());
        let map = ToolMap::new(&[entry("aaaaaaaa11", "Docs", wipe)]);
        let offered = map.get("caaaaaaaa__wipe");
        assert_eq!(offered.map(|o| o.risk), Some(Risk::ConnectorDestructive));
        assert_eq!(
            map.definitions()[0]["function"]["parameters"]["type"],
            "object"
        );
    }

    #[test]
    fn tools_without_annotations_or_hints_write() {
        let no_hints = ToolAnnotations::new().read_only(false).destructive(false);
        for annotations in [None, Some(no_hints)] {
            let mut t = tool("t");
            t.annotations = annotations.clone();
            assert_eq!(risk_of(&t), Risk::ConnectorWrite, "{annotations:?}");
        }
    }

    #[test]
    fn long_descriptions_are_capped() {
        let mut big = tool("big");
        big.description = Some("d".repeat(5000).into());
        let map = ToolMap::new(&[entry("aaaaaaaa11", "Docs", big)]);
        let description = map.definitions()[0]["function"]["description"]
            .as_str()
            .map(|d| d.chars().count());
        assert_eq!(description, Some(MAX_DESCRIPTION_CHARS));
    }

    #[test]
    fn text_resources_and_links_become_text() {
        let result = CallToolResult::success(vec![
            ContentBlock::text("first"),
            ContentBlock::embedded_text("file:///a.txt", "inside"),
        ]);
        let out = convert(&result, true);
        assert_eq!(out.content, "first\n\n[resource: file:///a.txt]\ninside");
        assert!(!out.is_error && !out.truncated && out.image.is_none());
    }

    #[test]
    fn images_reach_only_models_that_see_them() {
        let result = CallToolResult::success(vec![
            ContentBlock::image("AAAA", "image/png"),
            ContentBlock::image("BBBB", "image/jpeg"),
        ]);
        let seen = convert(&result, true);
        assert_eq!(seen.image.as_deref(), Some("data:image/jpeg;base64,BBBB"));
        let blind = convert(&result, false);
        assert!(blind.image.is_none());
        assert!(blind.content.contains("cannot be shown"));
        let odd = convert(
            &CallToolResult::success(vec![ContentBlock::image("AAAA", "image/svg+xml")]),
            true,
        );
        assert!(odd.image.is_none());
    }

    #[test]
    fn large_results_are_cut_on_a_char_boundary_and_say_so() {
        let text = "é".repeat(MAX_OUTPUT_BYTES);
        let out = convert(
            &CallToolResult::success(vec![ContentBlock::text(text)]),
            true,
        );
        assert!(out.truncated);
        assert!(out.content.ends_with("bytes are shown.]"));
        assert!(out.content.len() < MAX_OUTPUT_BYTES + 100);
        assert!(out.preview.len() <= PREVIEW_BYTES + '…'.len_utf8());
    }

    #[test]
    fn errors_go_back_to_the_model_as_an_error_object() {
        let out = convert(
            &CallToolResult::error(vec![ContentBlock::text("no such issue")]),
            true,
        );
        assert!(out.is_error);
        let value: Value = serde_json::from_str(&out.content).unwrap_or_default();
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], "tool_error");
        assert_eq!(value["message"], "no such issue");
        assert_eq!(out.preview, "no such issue");
    }

    #[test]
    fn structured_content_is_used_when_there_is_no_content() {
        let out = convert(&CallToolResult::structured(json!({"n": 1})), true);
        assert!(out.content.contains("\"n\":1"));
        let empty = convert(&CallToolResult::success(Vec::new()), true);
        assert_eq!(empty.content, "(The tool returned no content.)");
    }
}
