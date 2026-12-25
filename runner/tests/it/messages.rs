//! The runner's fill of `messages.json`, which the JS target's is held to
//! too (host/web-js/strings.test.mjs), each in the plural data the compiler
//! bakes for its locale.

use exact_plan::strings::{fill, validate_message};
use serde_json::Value;

#[test]
fn every_message_fills_as_the_rows_say() {
    let rows: Value = serde_json::from_str(include_str!("messages.json")).unwrap();
    for row in rows["rows"].as_array().unwrap() {
        let [locale, text, pairs, want] = row.as_array().unwrap().as_slice() else {
            panic!("{row}");
        };
        let text = text.as_str().unwrap();
        validate_message(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        let got = fill(
            text,
            |name| pairs.get(name).and_then(Value::as_str),
            contract_lower::formats::plurals(locale.as_str().unwrap()),
            1000,
        );
        assert_eq!(got.as_deref(), want.as_str(), "{row}");
    }
}
