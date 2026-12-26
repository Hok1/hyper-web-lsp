//! Scope script-setup member completions without changing HTTP expression scanning.
use hyper_lsp_core::{Cancellation, Status};

#[derive(Default)]
struct Scope<'a> {
    tag: &'a str,
    locals: Vec<&'a str>,
    opaque: bool,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn loop_parts(value: &str) -> Option<(&str, &str)> {
    value
        .split_once(" in ")
        .or_else(|| value.split_once(" of "))
}

impl<'a> Scope<'a> {
    // Only the local side of a flat property alias shadows script setup.
    // Nested patterns, rest, defaults and computed keys remain opaque.
    fn slot_object(&mut self, fields: &'a str) {
        let simple = |s: &str| {
            s.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'))
                && s.chars().all(ident)
        };
        let fields = fields.trim();
        if fields.is_empty() {
            return;
        }
        for field in fields.strip_suffix(',').unwrap_or(fields).split(',') {
            let (key, local) = field.split_once(':').unwrap_or((field, field));
            let local = local.trim();
            if !simple(key.trim()) || !simple(local) || self.locals.contains(&local) {
                self.opaque = true;
                return;
            }
            self.locals.push(local);
        }
    }

    fn bind(&mut self, key: &str, value: &'a str) {
        let names = match key {
            "v-pre" => {
                self.opaque = true;
                return;
            }
            "v-for" => {
                let Some((names, _)) = loop_parts(value) else {
                    self.opaque = true;
                    return;
                };
                names.trim().trim_start_matches('(').trim_end_matches(')')
            }
            _ if key.starts_with('#') || key.starts_with("v-slot") || key == "slot-scope" => {
                let value = value.trim();
                if let Some(fields) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
                    self.slot_object(fields);
                    return;
                }
                if value.is_empty() {
                    return;
                }
                value
            }
            _ => return,
        };
        for name in names.split(',').map(str::trim) {
            if name.is_empty() || !name.chars().all(ident) {
                self.opaque = true;
                return;
            }
            self.locals.push(name);
        }
    }
}

fn access(base: usize, expr: &str, stack: &[Scope], out: &mut Vec<(usize, usize, String)>) {
    let Some((obj, prop)) = expr.trim().split_once('.') else {
        return;
    };
    if obj.is_empty()
        || !obj.chars().chain(prop.chars()).all(ident)
        || stack.iter().any(|s| s.opaque || s.locals.contains(&obj))
    {
        return;
    }
    let end = base + expr.trim_end().len();
    out.push((end - prop.len(), end, obj.to_owned()));
}

pub(super) fn members(
    text: &str,
    c: &Cancellation,
    out: &mut Vec<(usize, usize, String)>,
) -> Result<(), Status> {
    let Some((_, body)) = text.split_once("<template") else {
        return Ok(());
    };
    let Some((_, mut rest)) = body.split_once('>') else {
        return Ok(());
    };
    let Some((body, _)) = rest.rsplit_once("</template>") else {
        return Ok(());
    };
    let total = text.len() - rest.len() + body.len();
    rest = body;
    let mut stack = Vec::<Scope>::new();
    while !rest.is_empty() {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if let Some(tail) = rest.strip_prefix("<!--") {
            let Some((_, after)) = tail.split_once("-->") else {
                break;
            };
            rest = after;
        } else if let Some(tail) = rest.strip_prefix("{{") {
            let Some((expr, after)) = tail.split_once("}}") else {
                break;
            };
            access(total - tail.len(), expr, &stack, out);
            rest = after;
        } else if let Some(tail) = rest.strip_prefix("</") {
            let Some((tag, after)) = tail.split_once('>') else {
                break;
            };
            if stack.pop().is_none_or(|s| s.tag != tag.trim()) {
                break;
            }
            rest = after;
        } else if let Some(tail) = rest.strip_prefix('<') {
            let Some(i) = tail.find([' ', '\n', '\r', '\t', '/', '>']) else {
                break;
            };
            let tag = &tail[..i];
            if tag.is_empty() {
                break;
            }
            let mut scope = Scope {
                tag,
                ..Default::default()
            };
            rest = tail[i..].trim_start();
            let mut expressions = Vec::new();
            let mut collection = None;
            while !rest.starts_with(['>', '/']) {
                let Some(i) = rest.find([' ', '\n', '\r', '\t', '=', '/', '>']) else {
                    return Ok(());
                };
                if i == 0 {
                    return Ok(());
                }
                let key = &rest[..i];
                rest = rest[i..].trim_start();
                let mut value = "";
                let mut offset = 0;
                if let Some(tail) = rest.strip_prefix('=') {
                    let tail = tail.trim_start();
                    offset = total - tail.len();
                    if let Some(quote @ ('\'' | '"')) = tail.chars().next() {
                        let Some((v, after)) = tail[1..].split_once(quote) else {
                            return Ok(());
                        };
                        offset += 1;
                        value = v;
                        rest = after.trim_start();
                    } else {
                        let Some(i) = tail.find([' ', '\t', '\n', '\r', '>']) else {
                            return Ok(());
                        };
                        value = &tail[..i];
                        rest = tail[i..].trim_start();
                    }
                }
                scope.bind(key, value);
                if key == "v-for" {
                    if collection.is_some() {
                        scope.opaque = true;
                    }
                    if let Some((_, source)) = loop_parts(value) {
                        collection = Some((offset + value.len() - source.len(), source));
                    }
                } else if key.starts_with([':', '@'])
                    || key.starts_with("v-") && key != "v-pre" && !key.starts_with("v-slot")
                {
                    expressions.push((offset, value));
                }
            }
            // Evaluate the collection before introducing the loop aliases,
            // but after all attributes have had a chance to set v-pre.
            if !scope.opaque
                && let Some((offset, source)) = collection
            {
                access(offset, source, &stack, out);
            }
            stack.push(scope);
            for (offset, expr) in expressions {
                access(offset, expr, &stack, out);
            }
            let void = matches!(
                tag,
                "area"
                    | "base"
                    | "br"
                    | "col"
                    | "embed"
                    | "hr"
                    | "img"
                    | "input"
                    | "link"
                    | "meta"
                    | "param"
                    | "source"
                    | "track"
                    | "wbr"
            );
            if rest.starts_with('/') || void {
                stack.pop();
            }
            let Some(after) = rest.strip_prefix("/>").or_else(|| rest.strip_prefix('>')) else {
                break;
            };
            rest = after;
        } else {
            let n = rest.chars().next().unwrap().len_utf8();
            rest = &rest[n..];
            rest = &rest[rest.find(['<', '{']).unwrap_or(rest.len())..];
        }
    }
    Ok(())
}
