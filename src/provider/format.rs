use hyper_lsp_core::{editor::*, *};
use tree_sitter::Node;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) enum Hint {
    FlatList(usize, usize, usize),
    Semi(usize),
    Arrow(usize, usize),
    Comma(usize),
    Newline(usize, usize),
    Space(usize, usize),
    Indent(usize, usize, usize),
    Quote(usize, usize),
    BraceSpace(usize, usize),
}

fn indent_level(n: Node) -> usize {
    let mut depth = 0;
    let mut parent = n.parent();
    while let Some(p) = parent {
        if matches!(
            p.kind(),
            "statement_block" | "class_body" | "object" | "interface_body"
        ) {
            depth += 1;
        }
        parent = p.parent();
    }
    depth
}

pub(super) fn collect(n: Node, body: &str, base: usize, out: &mut Vec<Hint>) {
    if n.has_error() {
        return;
    }
    let a = n.start_byte();
    let b = n.end_byte();
    if n.kind() == "program" {
        let mut end = 0;
        for child in n.named_children(&mut n.walk()) {
            newlines(body, base, end, child.start_byte(), out);
            end = child.end_byte();
            if matches!(
                child.kind(),
                "lexical_declaration" | "variable_declaration" | "expression_statement"
            ) && !body[..end].ends_with(';')
            {
                out.push(Hint::Semi(base + end));
            }
        }
        newlines(body, base, end, b, out);
    }
    // A flat argument list of atoms has no internal punctuation or
    // comments to preserve. All other lists retain ordinary spacing hints.
    if n.kind() == "arguments"
        && n.named_child_count() > 1
        && n.parent().is_some_and(|p| p.kind() == "call_expression")
        && n.start_position().row == n.end_position().row
        && n.named_children(&mut n.walk()).all(|v| {
            matches!(
                v.kind(),
                "identifier" | "number" | "true" | "false" | "null"
            )
        })
    {
        out.push(Hint::FlatList(base + a, base + b, indent_level(n)));
    }
    // Commas are separators only for plain specifiers. Skip comments,
    // quoted exports and escapes, which may contain punctuation themselves.
    if n.kind() == "named_imports"
        && n.named_child_count() > 1
        && n.parent().and_then(|p| p.parent()).is_some_and(|stmt| {
            stmt.kind() == "import_statement"
                && stmt.start_position().row == stmt.end_position().row
        })
        && body[a..b].chars().all(|ch| {
            ch.is_alphanumeric() || matches!(ch, '_' | '$' | '{' | '}' | ',' | ' ' | '\t')
        })
        && n.named_children(&mut n.walk())
            .all(|child| child.kind() == "import_specifier")
    {
        out.push(Hint::FlatList(base + a, base + b, indent_level(n)));
    }
    if n.kind() == "arrow_function"
        && let Some(param) = n
            .child_by_field_name("parameter")
            .filter(|v| v.kind() == "identifier")
    {
        out.push(Hint::Arrow(
            base + param.start_byte(),
            base + param.end_byte(),
        ));
    }
    if matches!(n.kind(), "object" | "array")
        && let Some(last) = n.named_children(&mut n.walk()).last()
        && last.kind() != "comment"
        && body[last.end_byte()..b - 1].contains('\n')
        && body[last.end_byte()..b - 1].trim().is_empty()
    {
        out.push(Hint::Comma(base + last.end_byte()));
    }
    if n.kind() == "string"
        && !n.parent().is_some_and(|p| p.kind() == "jsx_attribute")
        && b >= a + 2
        && !body[a + 1..b - 1].contains(['\\', '\r', '\n'])
    {
        out.push(Hint::Quote(base + a, base + b));
    }
    if matches!(
        n.kind(),
        "statement_block" | "class_body" | "object" | "interface_body"
    ) {
        let depth = indent_level(n) + 1;
        for child in n.children(&mut n.walk()) {
            let at = child.start_byte();
            if let Some(line) = body[..at].rfind('\n').map(|i| i + 1)
                && body[line..at].trim_matches([' ', '\t']).is_empty()
            {
                out.push(Hint::Indent(
                    base + line,
                    base + at,
                    depth - usize::from(child.kind() == "}"),
                ));
            }
        }
    }
    // A whole-list wrap above owns the interior when printWidth applies.
    // Only target syntax delimiters, never blocks or literal text.
    let braces = matches!(
        n.kind(),
        "object" | "object_pattern" | "named_imports" | "export_clause"
    ) && n.start_position().row == n.end_position().row
        && n.named_child_count() > 0
        && !n
            .named_children(&mut n.walk())
            .any(|child| child.kind() == "comment");
    let mut prev = None;
    for child in n.children(&mut n.walk()) {
        if let Some((kind, end)) = prev {
            let start = child.start_byte();
            if braces && (kind == "{" || child.kind() == "}") {
                out.push(Hint::BraceSpace(base + end, base + start));
            } else if (matches!(kind, "=" | "=>" | "," | ":")
                || matches!(child.kind(), "=" | "=>" | "statement_block" | "class_body"))
                && body[end..start].trim_matches([' ', '\t']).is_empty()
            {
                out.push(Hint::Space(base + end, base + start));
            }
        }
        prev = Some((child.kind(), child.end_byte()));
    }
}

fn newlines(body: &str, base: usize, a: usize, b: usize, out: &mut Vec<Hint>) {
    for (i, _) in body[a..b].match_indices('\n') {
        let end = a + i + 1;
        let len = if body[..end].ends_with("\r\n") { 2 } else { 1 };
        out.push(Hint::Newline(base + end - len, base + end));
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Rules {
    semi: Option<bool>,
    arrow_parens: Option<String>,
    trailing_comma: Option<String>,
    print_width: Option<usize>,
    tab_width: Option<usize>,
    use_tabs: Option<bool>,
    single_quote: Option<bool>,
    bracket_spacing: Option<bool>,
    end_of_line: Option<String>,
}

pub(super) fn rules(
    h: &Handle,
    q: &Query,
    c: &Cancellation,
    root: &url::Url,
    required: bool,
    uri: &str,
) -> Outcome<Rules> {
    let (files, _) = super::inventory(h, &q.session_id, q.revision, c, required)?;
    let mut dir = uri;
    while let Some((up, _)) = dir.rsplit_once('/') {
        if up.len() < root.as_str().len() - 1 {
            break;
        }
        for name in [".prettierrc", ".prettierrc.json", "package.json"] {
            let path = format!("{up}/{name}");
            if !files.contains(&path) {
                continue;
            }
            let snap = h.read(&q.session_id, &path).map_err(|_| Status::Stale)?;
            if snap.revision != q.revision {
                return Err(Status::Stale);
            }
            let mut config: serde_json::Value =
                serde_json::from_str(&snap.text).map_err(|_| Status::Unsupported)?;
            if name == "package.json" {
                if config.get("prettier").is_none() {
                    continue;
                }
                config = config["prettier"].take();
            }
            if !config.is_object()
                || config.get("plugins").is_some()
                || config.get("overrides").is_some()
            {
                return Err(Status::Unsupported);
            }
            let r: Rules = serde_json::from_value(config).map_err(|_| Status::Unsupported)?;
            if r.print_width == Some(0) || r.tab_width.is_some_and(|w| !(1..=32).contains(&w)) {
                return Err(Status::Unsupported);
            }
            return Ok(r);
        }
        dir = up;
    }
    Ok(Rules::default())
}

pub(super) fn edits(
    text: &str,
    hints: &[Hint],
    selection: Option<Range>,
    newline: &str,
    rules: &Rules,
    c: &Cancellation,
) -> Outcome<Vec<Edit>> {
    let unit = if rules.use_tabs == Some(true) {
        "\t".into()
    } else {
        " ".repeat(rules.tab_width.unwrap_or(2))
    };
    let newline = match rules.end_of_line.as_deref() {
        Some("lf") => "\n",
        Some("crlf") => "\r\n",
        None | Some("auto") => newline,
        _ => return Err(Status::Unsupported),
    };
    if !matches!(newline, "\r\n" | "\n") {
        return Err(Status::Unsupported);
    }
    // Compare against the original byte offsets. Convert only retained
    // patches back to UTF-16, not every hint in a large document.
    let bounds = if let Some(range) = selection {
        let start = byte_offset(text, range.start).map_err(|_| Status::Error)?;
        let end = byte_offset(text, range.end).map_err(|_| Status::Error)?;
        if start == end {
            return Ok(Vec::new());
        }
        Some((start, end))
    } else {
        None
    };
    let mut patches = Vec::new();
    let mut opening_braces = std::collections::BTreeMap::new();
    let mut wrapped_until = 0;
    for hint in hints {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let (a, b, value) = match *hint {
            Hint::FlatList(a, b, depth) => {
                let Some(width) = rules.print_width else {
                    continue;
                };
                let imports = text.as_bytes()[a] == b'{';
                let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
                let end = text[b..].find(['\r', '\n']).map_or(text.len(), |i| b + i);
                let limit = width.saturating_add(1);
                let columns = if imports && let Some(space) = rules.bracket_spacing {
                    // Measure the same normalized delimiters and separators
                    // that would be applied if this import stayed inline.
                    let mut count = text[start..a + 1]
                        .chars()
                        .chain(text[b - 1..end].chars())
                        .take(limit)
                        .count()
                        + 2 * usize::from(space);
                    let inner = text[a + 1..b - 1].trim_end();
                    count += usize::from(inner.ends_with(','));
                    for (idx, part) in inner.trim_end_matches(',').split(',').enumerate() {
                        if c.cancelled() {
                            return Err(Status::Cancelled);
                        }
                        count += 2 * usize::from(idx > 0) + part.trim().chars().count();
                    }
                    count
                } else {
                    text[start..end].chars().take(limit).count()
                };
                if columns <= width
                    || !imports && !text[b..end].trim().is_empty() && text[b..end].trim() != ";"
                {
                    continue;
                }
                let indent = unit.repeat(depth);
                let inner = text[a + 1..b - 1].trim_end();
                let trailing = inner.ends_with(',')
                    || rules.trailing_comma.as_deref() == Some("all")
                    || imports && rules.trailing_comma.as_deref() == Some("es5");
                let mut value = String::from(&text[a..a + 1]);
                for (idx, arg) in inner.trim_end_matches(',').split(',').enumerate() {
                    if c.cancelled() {
                        return Err(Status::Cancelled);
                    }
                    if idx > 0 {
                        value.push(',');
                    }
                    value.push_str(newline);
                    value.push_str(&indent);
                    value.push_str(&unit);
                    value.push_str(arg.trim());
                }
                if trailing {
                    value.push(',');
                }
                value.push_str(newline);
                value.push_str(&indent);
                value.push_str(&text[b - 1..b]);
                (a, b, value)
            }
            Hint::Space(a, _) | Hint::BraceSpace(a, _) if a < wrapped_until => continue,
            Hint::BraceSpace(a, b) => {
                let space = match rules.bracket_spacing {
                    Some(space) => space,
                    // Preserve the original comma separator rule by default.
                    None if text[..a].ends_with(',') => true,
                    None => continue,
                };
                (a, b, if space { " ".into() } else { String::new() })
            }
            Hint::Semi(at) if rules.semi == Some(true) => (at, at, ";".into()),
            Hint::Comma(at) if matches!(rules.trailing_comma.as_deref(), Some("all" | "es5")) => {
                (at, at, ",".into())
            }
            Hint::Arrow(a, b) if rules.arrow_parens.as_deref() == Some("always") => {
                (a, b, format!("({})", &text[a..b]))
            }
            Hint::Newline(a, b) => (a, b, newline.into()),
            Hint::Semi(_) | Hint::Comma(_) | Hint::Arrow(_, _) => continue,
            Hint::Space(a, b) => (a, b, " ".to_owned()),
            Hint::Indent(a, b, d) => {
                let from = if text[..a].ends_with("\r\n") {
                    a - 2
                } else {
                    a - 1
                };
                // A line selection can own the preceding newline without
                // owning any of this line, even when its indent is empty.
                let (start, end) = bounds.unwrap_or((0, text.len()));
                if start <= from && a <= end && &text[from..a] != newline {
                    patches.push((from, a, newline.to_owned()));
                }
                if a >= end || a < start || b > end {
                    continue;
                }
                if text.as_bytes().get(b) == Some(&b'{') {
                    // In preorder the block's own delimiter follows any parent
                    // hint for the same line. Align it with the closing brace.
                    opening_braces.insert((a, b), d.saturating_sub(1));
                    continue;
                }
                (a, b, unit.repeat(d))
            }
            Hint::Quote(a, b) => {
                let Some(single) = rules.single_quote else {
                    continue;
                };
                let quote = if single { '\'' } else { '"' };
                let inner = &text[a + 1..b - 1];
                if inner.contains(quote) {
                    continue;
                }
                (a, b, format!("{quote}{inner}{quote}"))
            }
        };
        if text[a..b] == value {
            continue;
        }
        if bounds.is_none_or(|(start, end)| start <= a && b <= end) {
            if matches!(hint, Hint::FlatList(..)) {
                wrapped_until = b;
            }
            patches.push((a, b, value))
        }
    }
    for ((a, b), depth) in opening_braces {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let indent = unit.repeat(depth);
        if text[a..b] != indent {
            patches.push((a, b, indent));
        }
    }
    patches.sort_by_key(|p| (p.0, p.1));
    // Program and block hints can both own the newline before a bare block.
    patches.dedup();
    let mut edits: Vec<Edit> = Vec::new();
    for (a, b, insert) in patches {
        let range = Range {
            start: position(text, a).map_err(|_| Status::Error)?,
            end: position(text, b).map_err(|_| Status::Error)?,
        };
        if let Some(last) = edits.last_mut()
            && last.range.end == range.start
        {
            last.expected.push_str(&text[a..b]);
            last.insert.push_str(&insert);
            last.range.end = range.end;
        } else {
            edits.push(Edit {
                range,
                expected: text[a..b].into(),
                insert,
            });
        }
    }
    Ok(edits)
}
