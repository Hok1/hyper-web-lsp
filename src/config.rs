use serde_json::Value;
use std::sync::LazyLock;

pub(super) fn tsconfig(input: &str) -> Value {
    if let Ok(value) = serde_json::from_str(input) {
        return value;
    }
    // Keep quoted strings intact, including path wildcards and URL separators.
    static TOKEN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?s)"(?:\\.|[^"\\])*"|//[^\r\n]*|/\*.*?\*/|\S"#).unwrap()
    });
    let mut json = String::new();
    for token in TOKEN
        .find_iter(input.trim_start_matches('\u{feff}'))
        .map(|m| m.as_str())
    {
        if token.starts_with('/') {
            json.push(' ');
            continue;
        }
        if matches!(token, "]" | "}") && json.trim_end().ends_with(',') {
            json.truncate(json.trim_end().len() - 1);
        }
        json.push_str(token)
    }
    serde_json::from_str(&json).unwrap_or_default()
}
