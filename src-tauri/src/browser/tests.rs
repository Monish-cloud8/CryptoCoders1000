//! What the browser accepts as an address, and what it believes from a page.

use super::*;

#[test]
fn only_http_addresses_are_opened() {
    assert_eq!(
        validate_url("http://localhost:5173").unwrap(),
        "http://localhost:5173/"
    );
    assert_eq!(
        validate_url("https://example.com/a?b=c").unwrap(),
        "https://example.com/a?b=c"
    );
    // A bare host is the common case and is completed rather than refused.
    assert_eq!(
        validate_url("localhost:3000").unwrap(),
        "http://localhost:3000/"
    );

    for hostile in [
        "file:///etc/passwd",
        "tauri://localhost",
        "javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "  ",
        "",
    ] {
        assert!(
            validate_url(hostile).is_err(),
            "{hostile} should be refused"
        );
    }

    assert!(validate_url("http://exa\u{0}mple.com").is_err());
    assert!(validate_url(&format!("http://{}", "a".repeat(3_000))).is_err());
}

#[test]
fn a_selection_is_read_as_untrusted_text() {
    let payload = serde_json::json!({
        "selector": "#hero > button.cta",
        "snippet": "<button class=\"cta\">Buy</button>",
        "text": "Buy",
        "url": "http://localhost:5173/pricing"
    })
    .to_string();

    // The shape `eval_with_callback` produces: a JSON string holding JSON.
    let wrapped = serde_json::Value::String(payload.clone()).to_string();
    let selection = parse_selection(&wrapped).unwrap();
    assert_eq!(selection.selector, "#hero > button.cta");
    assert_eq!(selection.text, "Buy");
    assert_eq!(selection.url, "http://localhost:5173/pricing");

    // A bare object is accepted too, so the channel's exact wrapping is not
    // something the parser depends on.
    assert_eq!(
        parse_selection(&payload).unwrap().selector,
        "#hero > button.cta"
    );
}

#[test]
fn nothing_selected_is_not_an_error() {
    for empty in ["", "\"\"", "null", "   "] {
        assert!(parse_selection(empty).is_none(), "{empty:?}");
    }
    // Malformed or hostile payloads are "no selection", never a panic.
    assert!(parse_selection("{not json").is_none());
    assert!(parse_selection("\"{\\\"selector\\\":\\\"\\\"}\"").is_none());
    assert!(parse_selection("12345").is_none());
}

#[test]
fn an_oversized_or_control_laden_payload_is_bounded_not_believed() {
    let payload = serde_json::json!({
        "selector": "a".repeat(5_000),
        "snippet": "<p>".to_string() + &"b".repeat(20_000),
        "text": "hello\u{7}\u{0}world",
        "url": "http://localhost/"
    })
    .to_string();

    let selection = parse_selection(&payload).unwrap();
    assert_eq!(selection.selector.chars().count(), MAX_SELECTOR);
    assert_eq!(selection.snippet.chars().count(), MAX_SNIPPET);
    // Control characters are dropped rather than carried into a prompt.
    assert_eq!(selection.text, "helloworld");
}

#[test]
fn the_picker_script_switches_off_as_cleanly_as_it_goes_on() {
    let on = picker_script(true);
    assert!(on.contains("__proofstackPicker"));
    assert!(on.contains("pending"));
    // Re-running it must not stack a second set of listeners.
    assert!(on.contains("if (window.__proofstackPicker) return;"));

    let off = picker_script(false);
    assert!(off.contains("s.off()"));
    assert!(off.contains("delete window.__proofstackPicker"));
}
