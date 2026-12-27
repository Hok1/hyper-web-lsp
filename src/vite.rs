//! Extract root-relative @ aliases as data from an already parsed module.
//! Never import Vite, execute plugin code or evaluate environment expressions.
use tree_sitter::Node;

fn children(node: Node) -> impl Iterator<Item = Node> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i))
        .filter(|n| n.kind() != "comment")
}

fn literal(s: &str) -> Option<&str> {
    let q = s.chars().next()?;
    if !matches!(q, '\'' | '"') {
        return None;
    }
    s.strip_prefix(q)?
        .strip_suffix(q)
        .filter(|s| !s.contains('\\'))
}

fn property<'a>(node: Node<'a>, text: &str, wanted: &str) -> Option<Node<'a>> {
    if node.kind() != "object" {
        return None;
    }
    let mut found = None;
    for pair in children(node) {
        if pair.kind() != "pair" {
            return None;
        }
        let key = pair.child_by_field_name("key")?;
        let raw = &text[key.byte_range()];
        let key = match key.kind() {
            "property_identifier" => raw,
            "string" => literal(raw)?,
            _ => return None,
        };
        if key == "__proto__" || (wanted == "@" && key.starts_with("@/")) {
            return None;
        }
        if key == wanted && found.replace(pair.child_by_field_name("value")?).is_some() {
            return None;
        }
    }
    found
}

fn safe_const(n: Node, text: &str) -> bool {
    n.kind() == "lexical_declaration"
        && n.child_by_field_name("kind")
            .is_some_and(|k| k.kind() == "const")
        && children(n).all(|v| {
            v.child_by_field_name("name")
                .is_some_and(|id| safe_names(&text[id.byte_range()]))
        })
}
fn safe_names(names: &str) -> bool {
    !names.contains('\\')
        && !names
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .any(|name| matches!(name, "path" | "defineConfig" | "__dirname"))
}
fn config_object<'a>(arg: Node<'a>, text: &str) -> Option<Node<'a>> {
    if arg.kind() == "object" {
        return Some(arg);
    }
    if arg.kind() != "arrow_function"
        || !safe_names(&text[arg.child_by_field_name("parameters")?.byte_range()])
    {
        return None;
    }
    let block = arg.child_by_field_name("body")?;
    if block.kind() != "statement_block" {
        return None;
    }
    let mut result = None;
    for stmt in children(block) {
        if result.is_some() {
            return None;
        }
        if stmt.kind() == "return_statement" {
            result = children(stmt).next();
        } else if !safe_const(stmt, text) {
            return None;
        }
    }
    result
}

pub(crate) fn alias(root: Node, text: &str) -> Option<String> {
    if root.has_error() {
        return None;
    }
    let mut vite = false;
    let mut path = false;
    let mut export = None;
    for stmt in children(root) {
        match stmt.kind() {
            "import_statement" => {
                let spec = literal(&text[stmt.child_by_field_name("source")?.byte_range()])?;
                let Some(clause) = children(stmt).find(|n| n.kind() == "import_clause") else {
                    continue;
                };
                if stmt.child(1).is_some_and(|c| c.kind() == "type") {
                    return None;
                }
                for binding in children(clause) {
                    if binding.kind() == "named_imports" {
                        for item in children(binding) {
                            let name = item
                                .child_by_field_name("alias")
                                .or_else(|| item.child_by_field_name("name"))?;
                            let local = &text[name.byte_range()];
                            if local == "defineConfig"
                                && spec == "vite"
                                && &text[item.byte_range()] == "defineConfig"
                                && !vite
                            {
                                vite = true;
                            } else if !safe_names(local) {
                                return None;
                            }
                        }
                    } else if binding.kind() == "identifier"
                        && &text[binding.byte_range()] == "path"
                        && matches!(spec, "path" | "node:path")
                        && !path
                    {
                        path = true;
                    } else if !safe_names(&text[binding.byte_range()]) {
                        return None;
                    }
                }
            }
            "export_statement" if export.is_none() && stmt.child(1)?.kind() == "default" => {
                export = stmt.child_by_field_name("value")
            }
            _ if safe_const(stmt, text) => {}
            _ => return None,
        }
    }
    let call = export?;
    if !vite
        || !path
        || call.kind() != "call_expression"
        || &text[call.child_by_field_name("function")?.byte_range()] != "defineConfig"
    {
        return None;
    }
    let mut args = children(call.child_by_field_name("arguments")?);
    let object = config_object(args.next()?, text)?;
    if args.next().is_some() {
        return None;
    }
    let resolve = property(object, text, "resolve")?;
    let aliases = property(resolve, text, "alias")?;
    let value = property(aliases, text, "@")?;
    if value.kind() != "call_expression"
        || &text[value.child_by_field_name("function")?.byte_range()] != "path.resolve"
    {
        return None;
    }
    let mut args = children(value.child_by_field_name("arguments")?);
    if &text[args.next()?.byte_range()] != "__dirname" {
        return None;
    }
    let dir = literal(&text[args.next()?.byte_range()])?.strip_prefix("./")?;
    if args.next().is_some()
        || dir.split('/').any(|part| {
            part.is_empty()
                || !part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        })
    {
        return None;
    }
    Some(dir.into())
}
