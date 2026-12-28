use serde_json::{Value, json};

use super::connector;
use crate::connectors::model::AuthKind;
use crate::plugins::PluginError;
use crate::plugins::manifest::{MAX_MANIFEST_BYTES, Manifest};

fn parse(value: &Value) -> Result<Manifest, PluginError> {
    Manifest::parse(value.to_string().as_bytes())
}

fn with_connector(slug: &str, connector: Value) -> Value {
    json!({ "format": 1, "name": "P", "connectors": { slug: connector } })
}

fn refused(value: &Value) -> (String, &'static str) {
    match parse(value) {
        Err(PluginError::Invalid { field, reason }) => (field, reason),
        other => panic!("expected an invalid field, got {other:?}"),
    }
}

#[test]
fn round_trips_with_sorted_connectors_and_a_final_newline() {
    let mut manifest = Manifest::new("  Two\nlines ", Some(" "));
    assert_eq!(manifest.name, "Two lines");
    assert_eq!(manifest.description, None);
    manifest.add_connector(connector("Zeta", "https://z.example/mcp"));
    manifest.add_connector(connector("Alfa", "https://a.example/mcp"));
    let bytes = manifest.to_bytes().unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.starts_with("{\n  \"format\": 1,\n  \"name\": \"Two lines\""));
    assert!(text.ends_with("}\n"));
    assert!(text.find("alfa").unwrap() < text.find("zeta").unwrap());
    assert_eq!(Manifest::parse(&bytes).unwrap(), manifest);
}

#[test]
fn unknown_keys_survive_a_rewrite_at_every_level() {
    let source = json!({
        "format": 1, "name": "P", "homepage": "https://example.com",
        "connectors": { "a": {
            "name": "A", "url": "https://a.example/mcp", "auth": "automatic", "icon": "x",
            "oauth": { "client_id": "abc", "audience": "b" }
        }}
    });
    let mut manifest = parse(&source).unwrap();
    let mut def = manifest.connectors["a"].to_def("id", false);
    def.name = "Renamed".to_owned();
    manifest.connectors.get_mut("a").unwrap().apply(&def);
    let written: Value = serde_json::from_slice(&manifest.to_bytes().unwrap()).unwrap();
    let mut expected = source;
    expected["connectors"]["a"]["name"] = json!("Renamed");
    assert_eq!(written, expected);
}

#[test]
fn a_newer_format_has_its_own_error_whatever_its_shape() {
    assert_eq!(
        parse(&json!({ "format": 2, "connectors": [] })),
        Err(PluginError::NewerFormat)
    );
    for format in [json!(0), json!("1"), json!(1.5), Value::Null] {
        let value = json!({ "format": format, "name": "P" });
        assert_eq!(refused(&value), ("format".to_owned(), "invalid"));
    }
}

#[test]
fn text_fields_are_bounded() {
    let named = |name: &str| json!({ "format": 1, "name": name });
    assert_eq!(refused(&named("  ")).1, "required");
    assert_eq!(refused(&named(&"x".repeat(121))).1, "too_long");
    assert_eq!(refused(&named("a\nb")).1, "invalid");
    let long = json!({ "format": 1, "name": "P", "description": "x".repeat(1025) });
    assert_eq!(refused(&long), ("description".to_owned(), "too_long"));
}

#[test]
fn a_file_that_is_too_large_or_not_utf8_is_refused() {
    let big = vec![b' '; MAX_MANIFEST_BYTES + 1];
    assert!(matches!(
        Manifest::parse(&big),
        Err(PluginError::TooLarge { .. })
    ));
    assert!(Manifest::parse(b"{\"format\":1,\"name\":\"\xff\"}").is_err());
}

#[test]
fn connector_rules_are_those_of_the_connector_dialog() {
    let ok = json!({ "name": "A", "url": "https://a.example/mcp" });
    assert_eq!(refused(&with_connector("Bad Key", ok.clone())).1, "invalid");
    let cases = [
        (
            json!({ "name": "", "url": "https://a.example" }),
            "name",
            "required",
        ),
        (
            json!({ "name": "A", "url": "http://a.example" }),
            "url",
            "not_https",
        ),
        (
            json!({ "name": "A", "url": "https://u:p@a.example" }),
            "url",
            "invalid",
        ),
        (
            json!({ "name": "A", "url": "https://a.example", "auth": "headers" }),
            "header_names",
            "required",
        ),
        (
            json!({ "name": "A", "url": "https://a.example", "auth": "headers",
                    "header_names": ["X-Key", "x-key"] }),
            "header_names",
            "duplicate",
        ),
        (
            json!({ "name": "A", "url": "https://a.example", "auth": "headers",
                    "header_names": ["Host"] }),
            "header_names",
            "reserved",
        ),
        (
            json!({ "name": "A", "url": "https://a.example", "header_names": ["x-key"] }),
            "header_names",
            "invalid",
        ),
        (
            json!({ "name": "A", "url": "https://a.example", "auth": "none",
                    "oauth": { "client_id": "abc" } }),
            "oauth",
            "invalid",
        ),
        (
            json!({ "name": "A", "url": "https://a.example",
                    "oauth": { "scopes": ["read write"] } }),
            "oauth.scopes",
            "invalid",
        ),
    ];
    for (connector, field, reason) in cases {
        assert_eq!(
            refused(&with_connector("a", connector)),
            (format!("connectors.a.{field}"), reason)
        );
    }
}

#[test]
fn repeated_names_and_too_many_connectors_are_refused() {
    let repeated = json!({ "format": 1, "name": "P", "connectors": {
        "a": { "name": "Linear", "url": "https://a.example" },
        "b": { "name": " linear ", "url": "https://b.example" }
    }});
    assert_eq!(
        refused(&repeated),
        ("connectors.b.name".to_owned(), "taken")
    );
    let bearer = |url: &str| format!(r#"{{"name":"A","url":"{url}","auth":"none"}}"#);
    let (first, last) = (bearer("https://a.example"), bearer("https://b.example"));
    let one = format!(r#"{{"format":1,"name":"P","connectors":{{"a":{first}}}}}"#);
    assert!(Manifest::parse(one.as_bytes()).is_ok());
    for twice in [
        r#"{"format":1,"name":"P","connectors":{},"connectors":{}}"#.to_owned(),
        r#"{"format":1,"name":"P","other":1,"other":2}"#.to_owned(),
        r#"{"format":1,"name":"P","other":[{"a":null,"a":1.5}]}"#.to_owned(),
        format!(r#"{{"format":1,"name":"P","connectors":{{"a":{first},"a":{last}}}}}"#),
    ] {
        let refused = Manifest::parse(twice.as_bytes());
        assert_eq!(
            refused.unwrap_err(),
            crate::plugins::invalid("plugin.json", "invalid")
        );
    }

    let mut manifest = Manifest::new("P", None);
    for n in 0..11 {
        manifest.add_connector(connector(&format!("C{n}"), "https://a.example"));
    }
    assert!(matches!(
        manifest.to_bytes(),
        Err(PluginError::Invalid {
            reason: "too_many",
            ..
        })
    ));
}

#[test]
fn a_slug_is_free_and_never_empty() {
    let mut manifest = Manifest::new("P", None);
    let url = "https://a.example";
    assert_eq!(manifest.add_connector(connector("Año Ñ", url)), "ano-n");
    assert_eq!(manifest.add_connector(connector("ano n", url)), "ano-n-2");
    assert_eq!(manifest.add_connector(connector("日本", url)), "connector");
}

#[test]
fn a_definition_takes_its_id_and_secret_flag_from_the_person() {
    let mut spec = connector(" A ", "https://a.example/mcp");
    spec.auth = AuthKind::Headers;
    spec.header_names = vec!["X-Key".to_owned()];
    let def = spec.to_def("some-id", true);
    assert_eq!((def.id.as_str(), def.name.as_str()), ("some-id", "A"));
    assert_eq!(def.header_names, ["x-key"]);
    assert!(def.oauth.has_secret);
}

#[test]
fn credentials_are_found_in_urls_and_unknown_keys() {
    let secret = [
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example/mcp?token=abc" }),
        ),
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example/mcp?x=1&apiKey=abc" }),
        ),
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example/mcp#access_token=abc" }),
        ),
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example", "bearer_token": "abc" }),
        ),
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example",
                                    "oauth": { "client_secret": "abc" } }),
        ),
        json!({ "format": 1, "name": "P", "env": { "PASSWORD": "abc" } }),
    ];
    for value in secret {
        let manifest = parse(&value).unwrap();
        assert!(
            matches!(
                manifest.refuse_secrets(),
                Err(PluginError::SecretDetected { .. })
            ),
            "{value}"
        );
    }
    let clean = [
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example/mcp?project=1&token=" }),
        ),
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example", "auth": "headers",
                                    "header_names": ["x-api-key"] }),
        ),
        with_connector(
            "a",
            json!({ "name": "A", "url": "https://a.example",
                                    "oauth": { "client_id": "public" } }),
        ),
    ];
    for value in clean {
        assert_eq!(parse(&value).unwrap().refuse_secrets(), Ok(()), "{value}");
    }
}
