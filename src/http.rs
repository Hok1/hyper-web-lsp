use super::*;

// Necessary condition only. Include direct client names and recognized import sources.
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
// Script-local evidence only. Keep call nodes until the declaration walk has
// also seen later lexical declarations and hoisted var bindings.
#[derive(Clone, Copy)]
struct Client {
    name: &'static str,
    proven: bool,
}
fn conventional(name: &str, proven: bool) -> Option<Client> {
    let name = match name {
        "fetch" => "fetch",
        "request" => "request",
        "axios" => "axios",
        _ => return None,
    };
    Some(Client { name, proven })
}

#[derive(Default)]
pub(super) struct Clients<'s, 'tree> {
    imports: BTreeMap<&'s str, Option<Client>>,
    blocked: BTreeMap<&'s str, Vec<std::ops::Range<usize>>>,
    pending: Vec<Node<'tree>>,
}

impl<'s, 'tree> Clients<'s, 'tree> {
    pub(super) fn new(
        root: Node<'tree>,
        s: &'s str,
        cancel: Option<&hyper_lsp_core::Cancellation>,
    ) -> Option<Self> {
        if root.kind() != "program" || !may_call(s) {
            return None;
        }
        let mut clients = Self::default();
        for stmt in root
            .named_children(&mut root.walk())
            .filter(|n| n.kind() == "import_statement")
        {
            if cancel.is_some_and(hyper_lsp_core::Cancellation::cancelled) {
                return None;
            }
            let Some(source) = stmt.child_by_field_name("source") else {
                continue;
            };
            let client = match s[source.byte_range()].trim_matches(['\'', '"']) {
                "axios" => Some("axios"),
                "@/utils/request" | "@/utils/request.js" => Some("request"),
                _ => None,
            };
            let type_only = stmt.children(&mut stmt.walk()).any(|n| n.kind() == "type");
            for (part, entering) in named_events(stmt) {
                if !entering {
                    continue;
                }
                let (id, default) = match part.kind() {
                    "identifier" if part.parent().is_some_and(|n| n.kind() == "import_clause") => {
                        (part, true)
                    }
                    "import_specifier" => {
                        let Some(name) = part.child_by_field_name("name") else {
                            continue;
                        };
                        (
                            part.child_by_field_name("alias").unwrap_or(name),
                            &s[name.byte_range()] == "default",
                        )
                    }
                    "namespace_import" => {
                        let Some(name) = part.named_child(0) else {
                            continue;
                        };
                        (name, false)
                    }
                    _ => continue,
                };
                let local = &s[id.byte_range()];
                let binding =
                    if type_only || part.children(&mut part.walk()).any(|n| n.kind() == "type") {
                        None
                    } else if let Some(name) = client.filter(|_| default) {
                        Some(Client { name, proven: true })
                    } else {
                        // Preserve conventional calls to opaque wrappers as candidates.
                        conventional(local, false)
                    };
                clients
                    .imports
                    .entry(local)
                    .and_modify(|v| *v = None)
                    .or_insert(binding);
            }
        }
        Some(clients)
    }

    fn client(&self, name: &str) -> Option<Client> {
        self.imports
            .get(name)
            .copied()
            .unwrap_or_else(|| conventional(name, true))
    }

    pub(super) fn observe(&mut self, n: Node<'tree>, s: &'s str) {
        if n.kind() == "call_expression" {
            if let Some(fun) = n.child_by_field_name("function")
                && self
                    .client(s[fun.byte_range()].split('.').next().unwrap_or(""))
                    .is_some()
            {
                self.pending.push(n);
            }
            return;
        }
        let mut hoist = false;
        let pattern = match n.kind() {
            "variable_declarator" => {
                hoist = n
                    .parent()
                    .is_some_and(|p| p.kind() == "variable_declaration");
                n.child_by_field_name("name")
            }
            "class_declaration" | "function_declaration" | "generator_function_declaration" => {
                n.child_by_field_name("name")
            }
            "required_parameter" | "optional_parameter" => n.child_by_field_name("pattern"),
            "arrow_function" | "catch_clause" => n.child_by_field_name("parameter"),
            "function_expression" | "generator_function" | "class" => n.child_by_field_name("name"),
            "for_in_statement" if n.child_by_field_name("kind").is_some() => {
                hoist = n
                    .child_by_field_name("kind")
                    .is_some_and(|k| k.kind() == "var");
                n.child_by_field_name("left")
            }
            _ => None,
        };
        let Some(pattern) = pattern else { return };
        for (binding, entering) in named_events(pattern) {
            if !entering
                || !matches!(
                    binding.kind(),
                    "identifier" | "shorthand_property_identifier_pattern" | "type_identifier"
                )
            {
                continue;
            }
            let word = &s[binding.byte_range()];
            if self.client(word).is_none() {
                continue;
            }
            let mut scope = n;
            if matches!(
                n.kind(),
                "function_declaration" | "generator_function_declaration" | "class_declaration"
            ) {
                scope = n.parent().unwrap_or(n);
            }
            while !matches!(
                scope.kind(),
                "program"
                    | "function_declaration"
                    | "function_expression"
                    | "arrow_function"
                    | "method_definition"
                    | "generator_function"
                    | "generator_function_declaration"
            ) && (hoist
                || !matches!(
                    scope.kind(),
                    "statement_block"
                        | "for_in_statement"
                        | "for_statement"
                        | "catch_clause"
                        | "class"
                        | "switch_body"
                ))
            {
                let Some(p) = scope.parent() else { break };
                scope = p;
            }
            self.blocked
                .entry(word)
                .or_default()
                .push(scope.byte_range());
        }
    }

    pub(super) fn finish(
        mut self,
        f: &mut File,
        s: &str,
        base: usize,
        cancel: Option<&hyper_lsp_core::Cancellation>,
    ) {
        // Calls are in source order. Remove expired scopes once, including
        // for files with many separate handlers shadowing the same identifier.
        for ranges in self.blocked.values_mut() {
            ranges.sort_unstable_by_key(|r| std::cmp::Reverse(r.start));
        }
        for &n in &self.pending {
            if cancel.is_some_and(hyper_lsp_core::Cancellation::cancelled) {
                return;
            }
            let Some(fun) = n.child_by_field_name("function") else {
                continue;
            };
            let raw = &s[fun.byte_range()];
            let (name, verb) = raw
                .split_once('.')
                .map_or((raw, None), |(k, v)| (k, Some(v)));
            if let Some(ranges) = self.blocked.get_mut(name) {
                while ranges.last().is_some_and(|r| r.end <= n.start_byte()) {
                    ranges.pop();
                }
                if ranges.last().is_some_and(|r| r.contains(&n.start_byte())) {
                    continue;
                }
            }
            if let Some(client) = self.client(name) {
                call(f, n, s, base, client, verb);
            }
        }
    }
}
// Verb helpers take their URL positionally. Only inspect the config's
// own keys, never the data payload or nested request parameters.
fn preserves_axios_endpoint(config: Node, s: &str) -> bool {
    config.kind() == "object"
        && config.named_children(&mut config.walk()).all(|part| {
            let key = match part.kind() {
                "comment" => return true,
                "shorthand_property_identifier" => part,
                "pair" => match part.child_by_field_name("key") {
                    Some(k) if k.kind() != "computed_property_name" => k,
                    _ => return false,
                },
                _ => return false,
            };
            let name = s[key.byte_range()].trim_matches(['\'', '"']);
            !name.contains('\\') && !matches!(name, "baseURL" | "__proto__")
        })
}

fn call(
    f: &mut File,
    n: Node,
    s: &str,
    base: usize,
    client: Client,
    verb: Option<&str>,
) -> Option<()> {
    let fun = client.name;
    let args = n.child_by_field_name("arguments")?;
    let mut walk = args.walk();
    let mut values = args
        .named_children(&mut walk)
        .filter(|n| n.kind() != "comment");
    let mut arg = values.next()?;
    let mut method = match (fun, verb) {
        ("fetch", None) => "GET".into(),
        ("request" | "axios", None) => "ANY".into(),
        (
            "axios",
            Some(value @ ("get" | "post" | "put" | "delete" | "patch" | "head" | "options")),
        ) => value.to_ascii_uppercase(),
        _ => return None,
    };
    let mut certain = client.proven;
    if let Some(verb) = verb {
        // POST, PUT and PATCH accept a body before the optional config.
        if matches!(verb, "post" | "put" | "patch")
            && values
                .next()
                .is_some_and(|body| body.kind() == "spread_element")
        {
            certain = false;
        }
        if let Some(config) = values.next() {
            certain &= preserves_axios_endpoint(config, s);
        }
    }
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
