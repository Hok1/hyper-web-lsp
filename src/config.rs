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

// Select the rule before testing its files. A missing target must not
// resurrect a less specific mapping. JSON map order is not provenance.
pub(super) fn mapping<'a, 's>(
    config: &'a Value,
    spec: &'s str,
) -> Result<Option<(&'a Value, &'s str)>, ()> {
    let Some(map) = config["compilerOptions"]["paths"].as_object() else {
        return Ok(None);
    };
    if let Some(exact) = map.get(spec) {
        return Ok(Some((exact, "")));
    }
    let mut best = None;
    let mut tied = false;
    for (key, targets) in map {
        let Some((prefix, suffix)) = key.split_once('*') else {
            continue;
        };
        let Some(capture) = spec
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
        else {
            continue;
        };
        let len = prefix.len();
        match best {
            Some((n, _, _)) if n > len => continue,
            Some((n, _, _)) if n == len => tied = true,
            _ => {
                best = Some((len, targets, capture));
                tied = false;
            }
        }
    }
    if tied {
        return Err(());
    }
    Ok(best.map(|(_, targets, capture)| (targets, capture)))
}
