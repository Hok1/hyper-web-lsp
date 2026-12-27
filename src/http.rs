use super::*;

// Necessary condition only. Keep in sync with the exact callee spellings in call().
// Accept comments, optional chaining, generics, template expressions and broken syntax.
// A longer identifier such as requestAnimationFrame cannot be an exact callee.
pub(super) fn may_call(s: &str) -> bool {
    ["request", "axios", "fetch"].iter().any(|word| {
        s.match_indices(word).any(|(start, _)| {
            !matches!(
                s.as_bytes().get(start + word.len()),
                Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'$')
            )
        })
    })
}

pub(super) fn matches_query(url: &str, query: &str) -> bool {
    url.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .contains(query)
}

fn literal(n: Node, s: &str) -> Option<String> {
    let raw = &s[n.byte_range()];
    match n.kind() {
        "string" if raw.len() >= 2 && !raw.contains('\\') => Some(raw[1..raw.len() - 1].into()),
        "binary_expression"
            if n.child_by_field_name("operator")?.kind() == "+"
                && n.named_child(0)?.kind() != "number" =>
        {
            Some(literal(n.named_child(0)?, s)? + &literal(n.named_child(1)?, s)?)
        }
        "template_string" => {
            let mut out = String::new();
            for part in n.named_children(&mut n.walk()) {
                match part.kind() {
                    "string_fragment" => out.push_str(&s[part.byte_range()]),
                    "template_substitution" => {
                        let x = part.named_child(0)?;
                        if x.kind() == "number" {
                            out.push_str(&s[x.byte_range()])
                        } else {
                            out += &literal(x, s)?
                        }
                    }
                    _ => return None,
                }
            }
            Some(out)
        }
        _ => None,
    }
}
pub(super) fn call(f: &mut File, n: Node, s: &str, base: usize) -> Option<()> {
    let fun = &s[n.child_by_field_name("function")?.byte_range()];
    let args = n.child_by_field_name("arguments")?;
    let mut walk = args.walk();
    let mut values = args
        .named_children(&mut walk)
        .filter(|n| n.kind() != "comment");
    let mut arg = values.next()?;
    let mut method = match fun {
        "fetch" => "GET".into(),
        "request" | "axios" => "ANY".into(),
        "axios.get" | "axios.post" | "axios.put" | "axios.delete" | "axios.patch"
        | "axios.head" | "axios.options" => fun[6..].to_ascii_uppercase(),
        _ => return None,
    };
    let mut certain = true;
    let options = if arg.kind() == "object" {
        Some(arg)
    } else if fun == "fetch" {
        values.next()
    } else {
        None
    };
    if let Some(opts) = options {
        if opts.kind() != "object" {
            method = "ANY".into()
        }
        for pair in opts.named_children(&mut opts.walk()) {
            // Object properties apply left to right. A later spread or
            // computed key can replace method, including fetch's default.
            // Preserve the original URL as a candidate when it may change.
            match pair.kind() {
                "comment" => continue,
                "shorthand_property_identifier" => {
                    certain = false;
                    match &s[pair.byte_range()] {
                        "method" => method = "ANY".into(),
                        "url" if fun != "fetch" => arg = pair,
                        _ => {}
                    }
                    continue;
                }
                "pair" => {}
                _ => {
                    certain = false;
                    method = "ANY".into();
                    continue;
                }
            }
            let field = pair.child_by_field_name("key")?;
            let key = s[field.byte_range()].trim_matches(['\'', '"']);
            if field.kind() == "computed_property_name" || key.contains('\\') || key == "__proto__"
            {
                certain = false;
                method = "ANY".into();
                continue;
            }
            let val = pair.child_by_field_name("value")?;
            match key {
                "method" => {
                    method = literal(val, s)
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| "ANY".into())
                        .to_ascii_uppercase()
                }
                "url" if fun != "fetch" => arg = val,
                "baseURL" => certain = false,
                _ => {}
            }
        }
    }
    if arg.kind() == "object" {
        return None;
    }
    let value = literal(arg, s);
    certain &= value.is_some() && method != "ANY";
    let trim = usize::from(
        matches!(arg.kind(), "string" | "template_string") && arg.byte_range().len() >= 2,
    );
    let start = arg.start_byte() + trim;
    let end = arg.end_byte() - trim;
    f.calls.push((
        method,
        value.unwrap_or_else(|| s[start..end].into()),
        base + start,
        end - start,
        certain,
    ));
    Some(())
}
