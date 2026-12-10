use super::served::{ServedModel, fetch_served, parse_served_models};
use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

fn ids(catalog: &ModelCatalog) -> Vec<String> {
    catalog.models.iter().map(|m| m.id.clone()).collect()
}

fn served(id: &str) -> ServedModel {
    ServedModel {
        id: id.to_string(),
        ..ServedModel::default()
    }
}

/// The raw `/v1/models` ids `test/mock-chat.mjs` serves: 6 chat and 6
/// non-chat models, only 2 of them in the allowlist.
fn mock_served() -> Vec<ServedModel> {
    [
        "deepseek-v4-flash",
        "glm5.3-flash",
        "mimo-v2.6-flash",
        "qwen3.8-flash",
        "gemma4",
        "qwen3.6",
        "kokoro",
        "whisper",
        "qwen3-embedding",
        "rerank",
        "qwen-image-2.1",
        "flux-2-klein",
    ]
    .into_iter()
    .map(served)
    .collect()
}

fn listed(id: &str, intelligence: Option<u32>, vision: bool) -> ModelInfo {
    ModelInfo::listed(id.to_string(), intelligence, vision)
}

// ---- the embedded chat-models.json -------------------------------------------

#[test]
fn the_embedded_file_parses_and_is_what_the_app_starts_with() {
    let parsed = parse_catalog(CHAT_MODELS_JSON).expect("src-tauri/chat-models.json must be valid");
    assert_eq!(parsed.headliner, "deepseek-v4-flash");
    assert_eq!(parsed.headliner, crate::chat::DEFAULT_MODEL);
    assert_eq!(
        ids(&parsed),
        vec!["deepseek-v4-flash", "glm5.3", "glm5.3-flash"]
    );
    assert_eq!(parsed.vision_fallback.as_deref(), Some("glm5.3-flash"));
    assert!(!parsed.is_vision("glm5.3"), "glm5.3 is text-only");
    assert!(parsed.is_vision("deepseek-v4-flash") && parsed.is_vision("glm5.3-flash"));
    assert_eq!(embedded(), &parsed);
}

#[test]
fn the_embedded_file_ranks_the_models_from_fastest_to_smartest() {
    let rank = |id: &str| embedded().get(id).and_then(|m| m.intelligence);
    assert_eq!(rank("glm5.3-flash"), Some(1));
    assert_eq!(rank("deepseek-v4-flash"), Some(2));
    assert_eq!(rank("glm5.3"), Some(3));
}

#[test]
fn the_file_carries_no_server_data() {
    for model in &embedded().models {
        let bare = listed(&model.id, model.intelligence, model.vision);
        assert_eq!(
            model, &bare,
            "{} comes from the server, not the file",
            model.id
        );
    }
}

// ---- parse_catalog -------------------------------------------------------------

#[test]
fn every_model_field_but_the_id_is_optional() {
    let catalog = parse_catalog(r#"{"headliner":"a","models":[{"id":"a"}]}"#).expect("parse");
    assert_eq!(catalog.models, vec![listed("a", None, false)]);
    assert_eq!(catalog.vision_fallback, None);
    let full =
        parse_catalog(r#"{"headliner":"a","models":[{"id":"a","intelligence":4,"vision":true}]}"#)
            .expect("parse");
    assert_eq!(full.models, vec![listed("a", Some(4), true)]);
}

#[test]
fn the_headliner_goes_first_and_duplicates_are_dropped() {
    let catalog = parse_catalog(
        r#"{"headliner":"b","models":[{"id":"a"},{"id":"b"},{"id":"a","vision":true},{"id":"c"}]}"#,
    )
    .expect("parse");
    assert_eq!(ids(&catalog), vec!["b", "a", "c"]);
    assert!(!catalog.is_vision("a"), "the first entry of an id wins");
}

#[test]
fn the_vision_fallback_must_be_a_listed_vision_model() {
    let ok = parse_catalog(
        r#"{"headliner":"a","models":[{"id":"a"},{"id":"b","vision":true}],"vision_fallback":"b"}"#,
    )
    .expect("parse");
    assert_eq!(ok.vision_fallback.as_deref(), Some("b"));
    let null = parse_catalog(r#"{"headliner":"a","models":[{"id":"a"}],"vision_fallback":null}"#)
        .expect("parse");
    assert_eq!(null.vision_fallback, None);
}

#[test]
fn a_malformed_file_is_rejected_never_guessed() {
    for bad in [
        "",
        "not json",
        "[]",
        r#"{"models":[{"id":"a"}]}"#,
        r#"{"headliner":"","models":[{"id":"a"}]}"#,
        r#"{"headliner":"a"}"#,
        r#"{"headliner":"a","models":"a"}"#,
        r#"{"headliner":"a","models":["a"]}"#,
        r#"{"headliner":"a","models":[{"id":""}]}"#,
        r#"{"headliner":"a","models":[{"id":"b"}]}"#,
        r#"{"headliner":"a","models":[{"id":"a","vision":"yes"}]}"#,
        r#"{"headliner":"a","models":[{"id":"a","intelligence":1.5}]}"#,
        r#"{"headliner":"a","models":[{"id":"a","intelligence":-1}]}"#,
        r#"{"headliner":"a","models":[{"id":"a"},{"id":"b"}],"vision_fallback":"b"}"#,
        r#"{"headliner":"a","models":[{"id":"a","vision":true}],"vision_fallback":"z"}"#,
        r#"{"headliner":"a","models":[{"id":"a","vision":true}],"vision_fallback":3}"#,
    ] {
        assert_eq!(parse_catalog(bad), None, "{bad:?}");
    }
}

#[test]
fn a_broken_file_falls_back_to_the_default_model_alone() {
    let fallback = catalog_or_fallback("broken");
    assert_eq!(fallback.headliner, crate::chat::DEFAULT_MODEL);
    assert_eq!(ids(&fallback), vec![crate::chat::DEFAULT_MODEL]);
    assert_eq!(fallback.vision_fallback, None);
}

// ---- the /v1/models body -----------------------------------------------------------

#[test]
fn every_served_field_is_read() {
    let body = r#"{"object":"list","data":[
        {"id":"deepseek-v4-flash","object":"model","owned_by":"nan",
         "display_name":"DeepSeek V4 Flash","mode":"chat",
         "context_window":1048576,"max_output_tokens":393216,
         "supports_vision":true,"supports_audio_input":false,
         "supports_function_calling":true,"supports_tool_choice":true,
         "supports_reasoning":true,"supports_response_schema":false,
         "reasoning_effort_levels":["low","medium","high"],
         "litellm_provider":"ignored"},
        {"id":"flux-2-klein","mode":"image_generation"}
    ]}"#;
    assert_eq!(
        parse_served_models(body),
        Ok(vec![
            ServedModel {
                id: "deepseek-v4-flash".into(),
                display_name: Some("DeepSeek V4 Flash".into()),
                mode: Some("chat".into()),
                context_window: Some(1_048_576),
                max_output_tokens: Some(393_216),
                supports_vision: Some(true),
                supports_audio_input: Some(false),
                supports_function_calling: Some(true),
                supports_tool_choice: Some(true),
                supports_reasoning: Some(true),
                supports_response_schema: Some(false),
                reasoning_effort_levels: Some(vec!["low".into(), "medium".into(), "high".into()]),
            },
            ServedModel {
                mode: Some("image_generation".into()),
                ..served("flux-2-klein")
            },
        ])
    );
}

#[test]
fn a_bare_openai_list_still_parses() {
    let body = r#"{"object":"list","data":[{"id":"kokoro","object":"model"},{"id":42},{"object":"model"}]}"#;
    assert_eq!(parse_served_models(body), Ok(vec![served("kokoro")]));
}

#[test]
fn a_wrongly_typed_served_value_costs_only_that_value() {
    let body = r#"{"data":[{"id":"a","context_window":"32768","max_output_tokens":0,
        "supports_vision":"yes","supports_reasoning":null,"display_name":"","mode":3,
        "reasoning_effort_levels":["low",2]}]}"#;
    assert_eq!(parse_served_models(body), Ok(vec![served("a")]));
    let empty = r#"{"data":[{"id":"a","reasoning_effort_levels":[]}]}"#;
    assert_eq!(parse_served_models(empty), Ok(vec![served("a")]));
}

#[test]
fn a_malformed_models_body_is_a_protocol_error() {
    for bad in [
        "",
        "<html>nope</html>",
        r#"{"data":42}"#,
        r#"{"objects":[]}"#,
    ] {
        assert_eq!(
            parse_served_models(bad),
            Err(ErrorKind::Protocol),
            "{bad:?}"
        );
    }
}

// ---- filter_served ----------------------------------------------------------------

#[test]
fn the_picker_gets_the_allowlisted_models_in_file_order() {
    let mut list = mock_served();
    list.insert(3, served("glm5.3"));
    list.reverse();
    assert_eq!(
        filter_served(&list, embedded()),
        vec!["deepseek-v4-flash", "glm5.3", "glm5.3-flash"]
    );
}

#[test]
fn only_the_served_allowlisted_ids_pass_exactly() {
    assert_eq!(
        filter_served(&mock_served(), embedded()),
        vec!["deepseek-v4-flash", "glm5.3-flash"]
    );
    let variants: Vec<_> = [
        "DeepSeek-V4-Flash",
        "GLM5.3",
        "glm5.3-flash",
        "qwen3.8-flash",
    ]
    .into_iter()
    .map(served)
    .collect();
    assert_eq!(filter_served(&variants, embedded()), vec!["glm5.3-flash"]);
    assert!(filter_served(&[served("zeta")], embedded()).is_empty());
    assert!(filter_served(&[], embedded()).is_empty());
    assert_eq!(
        filter_served(&mock_served(), embedded())[0],
        crate::chat::DEFAULT_MODEL
    );
}

// ---- with_served -------------------------------------------------------------------

#[test]
fn the_server_describes_each_listed_model() {
    let base = embedded();
    let merged = with_served(
        base,
        &[
            ServedModel {
                display_name: Some("GLM 5.3".into()),
                mode: Some("chat".into()),
                context_window: Some(1_048_576),
                max_output_tokens: Some(131_072),
                supports_vision: Some(false),
                supports_function_calling: Some(true),
                supports_reasoning: Some(true),
                reasoning_effort_levels: Some(vec!["high".into()]),
                ..served("glm5.3")
            },
            served("glm5.3-flash"),
        ],
    );
    let glm = merged.get("glm5.3").expect("glm5.3");
    assert_eq!(glm.display_name.as_deref(), Some("GLM 5.3"));
    assert_eq!(glm.mode.as_deref(), Some("chat"));
    assert_eq!(glm.context_window, Some(1_048_576));
    assert_eq!(glm.max_output_tokens, Some(131_072));
    assert_eq!(glm.function_calling, Some(true));
    assert_eq!(glm.reasoning, Some(true));
    assert_eq!(glm.tool_choice, None, "not given: unknown");
    assert_eq!(glm.reasoning_effort_levels, Some(vec!["high".to_string()]));
    assert_eq!(glm.intelligence, Some(3), "the rank stays the file's");
    let flash = merged.get("glm5.3-flash").expect("flash");
    assert!(flash.vision, "no supports_vision: the file's default stays");
    assert_eq!(flash.context_window, None);
    assert_eq!(
        merged.get("deepseek-v4-flash"),
        base.get("deepseek-v4-flash")
    );
    assert_eq!(ids(&merged), ids(base));
    assert_eq!(merged.headliner, base.headliner);
    assert_eq!(
        base,
        &parse_catalog(CHAT_MODELS_JSON).expect("parse"),
        "the base is untouched"
    );
}

#[test]
fn the_server_decides_vision() {
    let merged = with_served(
        embedded(),
        &[ServedModel {
            supports_vision: Some(true),
            ..served("glm5.3")
        }],
    );
    assert!(merged.is_vision("glm5.3"));
}

#[test]
fn models_outside_the_allowlist_are_ignored() {
    let merged = with_served(
        embedded(),
        &[ServedModel {
            context_window: Some(9),
            ..served("qwen3.8-flash")
        }],
    );
    assert_eq!(&merged, embedded());
}

#[test]
fn the_server_can_take_vision_away_and_with_it_the_fallback() {
    let merged = with_served(
        embedded(),
        &[ServedModel {
            supports_vision: Some(false),
            ..served("glm5.3-flash")
        }],
    );
    assert!(!merged.is_vision("glm5.3-flash"));
    assert_eq!(merged.vision_fallback, None);
}

// ---- the shared store ------------------------------------------------------------------

#[test]
fn the_store_hands_out_the_latest_catalog() {
    let store = CatalogStore::new(embedded().clone());
    let before = store.get();
    assert_eq!(&*before, embedded());
    let merged = with_served(
        embedded(),
        &[ServedModel {
            context_window: Some(7),
            ..served("glm5.3-flash")
        }],
    );
    store.set(merged.clone());
    assert_eq!(*store.get(), merged);
    assert_eq!(
        &*before,
        embedded(),
        "a snapshot already handed out does not change"
    );
}

// ---- the request ---------------------------------------------------------------------

/// Serve one `(status, body)` reply and return the raw request.
fn serve_once(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}/v1", listener.local_addr().expect("addr"));
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).expect("read");
            buf.extend_from_slice(&chunk[..n]);
            if n == 0 || String::from_utf8_lossy(&buf).contains("\r\n\r\n") {
                break;
            }
        }
        let reply = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(reply.as_bytes()).expect("write");
        String::from_utf8_lossy(&buf).to_string()
    });
    (base, handle)
}

#[test]
fn the_models_are_requested_with_the_bearer_key() {
    let (base, server) = serve_once(200, r#"{"data":[{"id":"glm5.3","context_window":9}]}"#);
    let result = tauri::async_runtime::block_on(fetch_served(&base, "sk-test"));
    let request = server.join().expect("server");
    assert!(request.starts_with("GET /v1/models "), "{request}");
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer sk-test")
    );
    assert_eq!(
        result,
        Ok(vec![ServedModel {
            context_window: Some(9),
            ..served("glm5.3")
        }])
    );
}

#[test]
fn a_rejected_request_keeps_its_error_kind() {
    let (base, server) = serve_once(401, r#"{"error":"unauthorized"}"#);
    assert_eq!(
        tauri::async_runtime::block_on(fetch_served(&base, "sk-test")),
        Err(ErrorKind::Unauthorized)
    );
    server.join().expect("server");
}
