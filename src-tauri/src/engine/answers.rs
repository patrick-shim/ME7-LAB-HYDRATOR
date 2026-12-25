//! Reads text out of the JSON Microsoft answers with. A value that is missing
//! or not text reads as empty.

use serde_json::Value;

/// The text under `key`.
pub fn field(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The text at a JSON pointer, such as `/properties/provisioningState`.
pub fn text(value: &Value, pointer: &str) -> String {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_owned()
}
