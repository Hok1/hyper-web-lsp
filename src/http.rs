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

// JS prints integer values in decimal, not the spelling in the source.
// Leave rounding, legacy octal, exponent notation and BigInt unproven.
fn template_integer(raw: &str) -> Option<u64> {
    let (digits, radix) = match raw.as_bytes() {
        [b'0', b'x' | b'X', ..] => (&raw[2..], 16),
        [b'0', b'o' | b'O', ..] => (&raw[2..], 8),
        [b'0', b'b' | b'B', ..] => (&raw[2..], 2),
        [b'0', _, ..] => return None,
        _ => (raw, 10),
    };
    let mut value = 0u64;
    for part in digits.split('_') {
        if part.is_empty() {
            return None;
        }
        for digit in part.chars() {
            value = value
                .checked_mul(radix.into())?
                .checked_add(digit.to_digit(radix)?.into())?;
        }
    }
    (value < (1u64 << 53)).then_some(value)
}

fn literal(n: Node, s: &str) -> Option<String> {
    if n.has_error() {
        return None;
    }
    // Plain quoted paths and methods do not need a traversal stack.
    if n.kind() == "string" {
        let raw = &s[n.byte_range()];
        return (raw.len() >= 2 && !raw.contains('\\')).then(|| raw[1..raw.len() - 1].into());
    }
    let mut out = String::new();
    let mut pending = vec![(n, false)];
    while let Some((node, numeric)) = pending.pop() {
        let raw = &s[node.byte_range()];
        match node.kind() {
            "string" if raw.len() >= 2 && !raw.contains('\\') => {
                out.push_str(&raw[1..raw.len() - 1])
            }
            "binary_expression" if node.child_by_field_name("operator")?.kind() == "+" => {
                // Both operands must themselves be strings. Never concatenate
                // numeric addition as if it were a string.
                pending.push((node.child_by_field_name("right")?, false));
                pending.push((node.child_by_field_name("left")?, false));
            }
            "template_string" => {
                let start = pending.len();
                pending.extend(
                    node.named_children(&mut node.walk())
                        .map(|part| (part, false)),
                );
                pending[start..].reverse();
            }
            "string_fragment" => out.push_str(raw),
            "template_substitution" | "parenthesized_expression" => {
                let mut cursor = node.walk();
                let mut parts = node
                    .named_children(&mut cursor)
                    .filter(|p| p.kind() != "comment");
                let expr = parts.next()?;
                if parts.next().is_some() {
                    return None;
                }
                pending.push((expr, numeric || node.kind() == "template_substitution"));
            }
            "number" if numeric => out.push_str(&template_integer(raw)?.to_string()),
            _ => return None,
        }
    }
    Some(out)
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
