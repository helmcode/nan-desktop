use super::super::tools::ChatTool;
use super::*;
use rmcp::model::Tool;
use std::sync::Arc;

fn tools(count: usize) -> Vec<ChatTool> {
    (0..count)
        .map(|i| ChatTool {
            connector_id: format!("{:08}", i % 10),
            connector: format!("Service {}", i % 10),
            tool: Tool::new(
                format!("reports_{i}"),
                if i == 3 {
                    "Export notes"
                } else {
                    "List reports"
                },
                Arc::new(
                    serde_json::from_value(
                        json!({"type":"object","properties":{"customer_id":{"type":"string"}}}),
                    )
                    .unwrap_or_default(),
                ),
            ),
        })
        .collect()
}

#[test]
fn thresholds_and_explicit_exemptions() {
    let fifteen = ToolMap::new(&tools(15));
    let sixteen = ToolMap::new(&tools(16));
    let mut hints = Hints::default();
    let exact = schema_tokens(&fifteen) * 10;
    assert!(!Catalog::new(&fifteen, &hints, Some(exact)).active());
    assert!(Catalog::new(&fifteen, &hints, Some(exact - 1)).active());
    assert!(!Catalog::new(&fifteen, &hints, None).active());
    hints.always.insert("00000000".into());
    let catalog = Catalog::new(&sixteen, &hints, None);
    let shown = catalog.definitions(&sixteen);
    assert_eq!(shown.len(), 4);
    assert_eq!(shown[0]["function"]["name"], "c00000000__reports_0");
    assert!(!catalog.prompt.contains("Service 0"));
    assert!(
        catalog
            .unpack(r#"{"name":"c00000000__reports_0","arguments":{}}"#)
            .is_err()
    );
    assert!(
        catalog
            .unpack(r#"{"name":"missing","arguments":{}}"#)
            .is_err()
    );
    assert!(
        catalog
            .unpack(r#"{"name":"c00000001__reports_1","arguments":[]}"#)
            .is_err()
    );
    assert!(
        catalog
            .unpack(r#"{"name":"c00000001__reports_1","arguments":{}}"#)
            .is_ok()
    );
}

#[test]
fn ten_connectors_have_a_stable_compact_catalog_and_ranked_search() {
    let mut entries = tools(660);
    let mut hints = Hints::default();
    hints
        .instructions
        .insert("00000000".into(), "á".repeat(400));
    let map = ToolMap::new(&entries);
    let catalog = Catalog::new(&map, &hints, None);
    entries.reverse();
    let other = Catalog::new(&ToolMap::new(&entries), &hints, None);
    assert_eq!(catalog.prompt, other.prompt);
    assert_eq!(catalog.prompt.matches('á').count(), 300);
    let shown = catalog.definitions(&map);
    assert_eq!(shown.len(), 2);
    let mut request = crate::chat::offered_tool_definitions(None, "test", Default::default());
    request.extend(shown);
    let system = format!("{}\n{}", crate::chat::system_prompt(None), catalog.prompt);
    assert!(usage::request(&[json!({"role":"system","content":system})], &request) < 15_000);
    let find = |q| serde_json::from_str::<Value>(&catalog.search(&map, q)).unwrap_or_default();
    assert_eq!(
        find(r#"{"query":"reports_3","limit":1}"#)[0]["function"]["name"],
        "c00000003__reports_3"
    );
    assert_eq!(
        find(r#"{"query":"notes"}"#)[0]["function"]["name"],
        "c00000003__reports_3"
    );
    assert_eq!(
        find(r#"{"query":"customer_id","connector":"Service 1","limit":1}"#)[0]["function"]["parameters"]
            ["type"],
        "object"
    );
    let query = r#"{"query":"reports"}"#;
    assert_eq!(find(query).as_array().map(Vec::len), Some(5));
    assert_eq!(
        catalog.search(&map, query),
        other.search(&ToolMap::new(&entries), query)
    );
}
