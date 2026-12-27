//! On-demand, same-project named imports. Never execute a resolver.
use super::*;
use hyper_lsp_core::editor;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub(in crate::provider) struct Site {
    pub start: usize,
    pub end: usize,
    pub insert: usize,
    pub types: bool,
}
// Inserting before a directive or a triple-slash reference changes its
// meaning. Skip arbitrary leading comments only to inspect the first token.
fn safe_head(mut body: &str) -> bool {
    loop {
        body = body.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}');
        if body.starts_with("///") || body.starts_with('#') || body.starts_with(['\'', '"']) {
            return false;
        }
        if let Some(tail) = body.strip_prefix("//") {
            let Some((_, rest)) = tail.split_once(['\r', '\n', '\u{2028}', '\u{2029}']) else {
                return false;
            };
            body = rest;
        } else if let Some(tail) = body.strip_prefix("/*") {
            let Some((_, rest)) = tail.split_once("*/") else {
                return false;
            };
            body = rest;
        } else {
            return true;
        }
    }
}
fn separator(ch: char) -> bool {
    !ch.is_alphanumeric() && ch != '_' && ch != '$'
}
fn binding(name: &str) -> bool {
    const RESERVED: &str = "arguments eval await break case catch class const continue debugger default delete do else enum export extends false finally for function if implements import in instanceof interface let new null package private protected public return static super switch this throw true try typeof var void while with yield";
    !RESERVED.split_whitespace().any(|w| w == name)
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
}

impl View<'_> {
    // v33 records complete literals (including nested strings, regexps and
    // comments) in preorder. Only balance braces in the intervening code.
    // A frame holds the template end and the current substitution depth.
    fn code_spans<'a>(
        &'a self,
        text: &'a str,
        span: std::ops::Range<usize>,
    ) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        let mut literals = self.literals.iter().copied().peekable();
        let mut templates = Vec::<(usize, usize)>::new();
        let bytes = text.as_bytes();
        let mut at = span.start;
        std::iter::from_fn(move || {
            while at < span.end {
                while literals.peek().is_some_and(|&(a, _)| a < at) {
                    literals.next();
                }
                if let Some(&(a, b)) = literals.peek()
                    && a == at
                {
                    literals.next();
                    if bytes[a] == b'`' && b <= span.end {
                        templates.push((b, 0));
                        at += 1;
                    } else {
                        at = b;
                    }
                    continue;
                }
                let limit = literals.peek().map_or(span.end, |&(a, _)| a.min(span.end));
                let start = at;
                let Some((end, depth)) = templates.last_mut() else {
                    at = limit;
                    return Some(start..at);
                };
                if *depth == 0 {
                    while at < *end {
                        match bytes[at] {
                            b'\\' => at += 2,
                            b'$' if bytes.get(at + 1) == Some(&b'{') => {
                                at += 2;
                                *depth = 1;
                                break;
                            }
                            _ => at += 1,
                        }
                    }
                    if at >= *end {
                        templates.pop();
                    }
                    continue;
                }
                while at < limit {
                    match bytes[at] {
                        b'{' => *depth += 1,
                        b'}' => *depth -= 1,
                        _ => {}
                    }
                    at += 1;
                    if *depth == 0 {
                        break;
                    }
                }
                return Some(start..at);
            }
            None
        })
    }
    pub(in crate::provider) fn set_scopes(
        &mut self,
        scopes: BTreeMap<usize, std::ops::Range<usize>>,
    ) {
        self.imports.scopes = scopes;
    }

    // Skip a word only inside a proven local binding whose extent does
    // not contain the edit. Free uses elsewhere must still veto the import.
    fn disjoint<'a>(
        &'a self,
        text: &'a str,
        site: Site,
    ) -> BTreeMap<&'a str, Vec<std::ops::Range<usize>>> {
        let prefix = &text[site.start..site.end];
        let mut locals = BTreeMap::<&str, Vec<std::ops::Range<usize>>>::new();
        let [(base, tail)] = self.scripts.as_slice() else {
            return locals;
        };
        // A value binding does not prove that a type reference is local.
        if site.types {
            return locals;
        }
        let mut checked = *base;
        let mut switch = None;
        for (&decl, scope) in &self.imports.scopes {
            if self.cancel.is_some_and(Cancellation::cancelled) {
                return locals;
            }
            if scope.contains(&site.start)
                || scope.start < *base
                || scope.end > *tail
                || !scope.contains(&decl)
            {
                continue;
            }
            let Some(rest) = text.get(decl..scope.end) else {
                continue;
            };
            if !rest.starts_with(prefix) {
                continue;
            }
            // A switch body has its own block even where navigation only
            // recorded the enclosing function's statement block.
            if let Some(idx) = text[checked..decl].rfind("switch") {
                switch = Some(checked + idx);
            }
            checked = decl;
            if switch.is_some_and(|at| scope.start <= at) {
                continue;
            }
            let name = rest.split(separator).next().unwrap_or_default();
            // A combining mark or joiner can continue a JS identifier.
            if !rest[name.len()..].starts_with(|ch: char| {
                ch.is_whitespace() || matches!(ch, '=' | ':' | ',' | ';' | '!' | '}')
            }) {
                continue;
            }
            locals.entry(name).or_default().push(scope.clone());
        }
        // Plain parameters bind throughout their function. Complex patterns,
        // default initializers and generics stay conservative.
        // Source-ordered sibling declarations allow a single pass for
        // converting UTF-16 endpoints, even for many matching parameters.
        let mut last = Position {
            line: 0,
            character: 0,
        };
        let mut byte = 0;
        let mut advance = |p: Position| {
            let line = p.line.checked_sub(last.line)?;
            let character = if line == 0 {
                p.character.checked_sub(last.character)?
            } else {
                p.character
            };
            byte += byte_offset(&text[byte..], Position { line, character }).ok()?;
            last = p;
            Some(byte)
        };
        for row in &self.rows {
            if self.cancel.is_some_and(Cancellation::cancelled) {
                return locals;
            }
            if row.kind != "function" || row.parent_id.is_some() {
                continue;
            }
            let Some(signature) = row.signature.as_deref().filter(|s| s.contains(prefix)) else {
                continue;
            };
            let Some(params) = signature
                .strip_prefix(&row.name)
                .and_then(|s| s.strip_prefix('('))
                .and_then(|s| s.strip_suffix(')'))
            else {
                continue;
            };
            let (Some(start), Some(end)) = (advance(row.selection.end), advance(row.range.end))
            else {
                continue;
            };
            if (start..end).contains(&site.start) {
                continue;
            }
            let plain = |s: &str| !s.is_empty() && s.chars().all(|ch| !separator(ch));
            if !params.split(',').all(|s| {
                let mut parts = s.split(':').map(str::trim);
                plain(parts.next().unwrap_or_default())
                    && parts.next().is_none_or(plain)
                    && parts.next().is_none()
            }) {
                continue;
            }
            for param in params.split(',') {
                let name = param.split(':').next().unwrap_or_default().trim();
                if name.starts_with(prefix) {
                    locals.entry(name).or_default().push(start..end);
                }
            }
        }
        for scopes in locals.values_mut() {
            scopes.sort_unstable_by_key(|r| r.start);
            scopes.dedup_by(|next, prev| {
                if next.start > prev.end {
                    return false;
                }
                prev.end = prev.end.max(next.end);
                true
            });
        }
        locals
    }

    // Calls inside variable initializers are not necessarily in the
    // top-level call table. Require the identifier to start a real
    // substitution, never just a textual ${ in a comment or string.
    pub(in crate::provider) fn interpolated_call(&self, text: &str, a: usize, b: usize) -> bool {
        !self.gap
            && a < b
            && text[b..].starts_with('(')
            && self.code_spans(text, 0..text.len()).any(|code| {
                code.start <= a
                    && b < code.end
                    && text[..code.start].ends_with("${")
                    && text[code.start..a].trim().is_empty()
            })
    }

    pub(in crate::provider) fn import_site(
        &self,
        uri: &str,
        text: &str,
        start: usize,
        end: usize,
    ) -> Option<Site> {
        let [(base, tail)] = self.scripts.as_slice() else {
            return None;
        };
        let prefix = &text[start..end];
        if self.gap
            || start < *base
            || end > *tail
            || prefix.is_empty()
            || self.imports.imports.contains_key(prefix)
            || self.rows.iter().enumerate().any(|(i, row)| {
                row.name == prefix && row.parent_id.is_none() && !self.excluded.contains(&i)
            })
            || !prefix.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$')
        {
            return None;
        }
        let script = &text[*base..*tail];
        if script.contains("\\u") || !safe_head(script) {
            return None;
        }
        let insert =
            *base + script.len() - script.trim_start_matches(['\r', '\n', '\u{feff}']).len();
        // H1 requires disjoint edit starts. At the first byte, include
        // the import with the replacement instead of overlapping it.
        if insert > start {
            return None;
        }
        // Only a direct statement in a top-level function. Nested object
        // methods and continuation expressions have different syntax spans.
        let handler = text[end..*tail].starts_with('(')
            && self.format.iter().any(
                |hint| matches!(hint,crate::provider::format::Hint::Indent(_,at,1) if *at==start),
            )
            && position(text, start).is_ok_and(|at| {
                self.rows.iter().any(|row| {
                    row.parent_id.is_none()
                        && row.kind == "function"
                        && row.range.start.line < at.line
                        && row.range.end.line >= at.line
                })
            });
        let types = if handler
            || self.interpolated_call(text, start, end)
            || self
                .call_at(start, true)
                .is_some_and(|(a, b, ..)| (*a, *b) == (start, end))
        {
            false
        } else {
            let line = text[*base..start].rsplit('\n').next()?.trim();
            let mut parts = line.strip_suffix(':')?.split_whitespace();
            let name = matches!(parts.next()?, "let" | "const" | "var")
                && parts
                    .next()?
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                && parts.next().is_none();
            let typed = uri.ends_with(".ts")
                || uri.ends_with(".tsx")
                || (uri.ends_with(".vue")
                    && text[..*base]
                        .rsplit_once("<script")
                        .is_some_and(|(_, tag)| {
                            tag.split_whitespace().any(|attr| {
                                matches!(attr.trim_end_matches('>'), "lang='ts'" | "lang=\"ts\"")
                            })
                        }));
            if !typed || !name {
                return None;
            }
            true
        };
        Some(Site {
            start,
            end,
            insert,
            types,
        })
    }
}

fn package<'a>(path: &'a str, available: &BTreeSet<String>) -> &'a str {
    let mut parent = path;
    while let Some((dir, _)) = parent.rsplit_once('/') {
        if available.contains(&format!("{dir}/package.json")) {
            return dir;
        }
        parent = dir;
    }
    ""
}
pub(super) fn same_project(
    project: &crate::Project,
    from: &str,
    to: &str,
    available: &BTreeSet<String>,
) -> bool {
    package(from, available) == package(to, available)
        && project.alias_owner(from, Some(available)) == project.alias_owner(to, Some(available))
}

fn specifier(
    project: &crate::Project,
    available: &BTreeSet<String>,
    from: &str,
    path: &str,
) -> Option<String> {
    let (stem, ext) = path.rsplit_once('.')?;
    if !matches!(ext, "ts" | "js" | "tsx" | "jsx")
        || stem.ends_with(".d")
        || stem.split('/').any(|p| {
            p.is_empty()
                || p == "."
                || p == ".."
                || !p
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        })
    {
        return None;
    }
    if [
        ".ts",
        ".tsx",
        ".js",
        ".jsx",
        ".vue",
        ".d.ts",
        "/index.ts",
        "/index.js",
        "/index.vue",
    ]
    .iter()
    .filter(|ext| available.contains(&format!("{stem}{ext}")))
    .nth(1)
    .is_some()
    {
        return None;
    }
    let resolves = |s: &str| matches!(project.candidates(from,s,true,Some(available)).as_slice(),[target] if target==path);
    // Only use a conventional alias after round-tripping through the
    // effective config. A directory called src is not proof of an alias.
    if let Some((_, tail)) = stem
        .rsplit_once("/src/")
        .or_else(|| stem.strip_prefix("src/").map(|s| ("", s)))
    {
        let alias = format!("@/{tail}");
        if resolves(&alias) {
            return Some(alias);
        }
    }
    let mut parent = from.split('/').collect::<Vec<_>>();
    parent.pop();
    let target = stem.split('/').collect::<Vec<_>>();
    let common = parent
        .iter()
        .zip(&target)
        .take_while(|(a, b)| a == b)
        .count();
    if common == target.len() {
        return None;
    }
    let mut rel = if common == parent.len() {
        "./".into()
    } else {
        "../".repeat(parent.len() - common)
    };
    rel.push_str(&target[common..].join("/"));
    resolves(&rel).then_some(rel)
}

impl Site {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::provider) fn suggestions(
        self,
        view: &View,
        text: &str,
        from: &str,
        others: &BTreeMap<String, (Document, View)>,
        project: &crate::Project,
        available: &BTreeSet<String>,
        c: &Cancellation,
        emit: &mut impl FnMut(editor::Entry) -> bool,
    ) {
        let prefix = &text[self.start..self.end];
        let modules: Modules = others
            .iter()
            .map(|(k, (d, v))| (k.as_str(), (d, v)))
            .collect();
        let mut matches: BTreeMap<&str, Option<(String, &Declaration)>> = BTreeMap::new();
        for (path, (_, v)) in others {
            if c.cancelled() {
                return;
            }
            if !same_project(project, from, path, available) {
                continue;
            }
            let spec = specifier(project, available, from, path);
            let names = v
                .exported
                .iter()
                .map(|i| &v.rows[*i].name)
                .chain(v.imports.exports.keys());
            for name in
                names.filter(|n| n.starts_with(prefix) && n.len() > prefix.len() && binding(n))
            {
                if c.cancelled() {
                    return;
                }
                let found = spec.as_ref().and_then(|spec| {
                    let (origin, _, row) =
                        resolve_export(project, &modules, available, from, spec, name, self.types)?;
                    if !same_project(project, from, &project.relative(&origin.uri)?, available) {
                        return None;
                    }
                    let supported = if self.types {
                        matches!(row.kind.as_str(), "interface" | "type" | "class")
                    } else {
                        row.kind == "function" && row.signature.is_some()
                    };
                    supported.then(|| (spec.clone(), row))
                });
                matches
                    .entry(name)
                    .and_modify(|prev| {
                        let same = match (&*prev, &found) {
                            (Some((_, a)), Some((_, b))) => std::ptr::eq(*a, *b),
                            _ => false,
                        };
                        if !same {
                            *prev = None;
                        }
                    })
                    .or_insert(found);
            }
        }
        let Ok(range) = super::super::editor::span(text, self.start, self.end) else {
            return;
        };
        let Ok(at) = position(text, self.insert) else {
            return;
        };
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let modifier = if self.types { " type" } else { "" };

        // Reject even later hoisted or destructured names, without
        // scanning the whole document again per completion.
        let locals = view.disjoint(text, self);
        for code in view.code_spans(text, 0..text.len()) {
            let mut at = code.start;
            for part in text[code].split_inclusive(separator) {
                if c.cancelled() {
                    return;
                }
                let offset = at;
                at += part.len();
                let word = part.trim_end_matches(separator);
                if !word.starts_with(prefix)
                    || offset == self.start
                    || locals.get(word).is_some_and(|ranges| {
                        ranges
                            .get(ranges.partition_point(|r| r.end <= offset))
                            .is_some_and(|r| r.contains(&offset))
                    })
                {
                    continue;
                }
                if word == prefix {
                    return;
                }
                matches.remove(word);
            }
        }
        for (name, found) in matches {
            if c.cancelled() {
                return;
            }
            let Some((spec, row)) = found else { continue };
            let statement = format!("import{modifier} {{ {name} }} from '{spec}';{newline}");
            let (insert, imports) = if self.insert == self.start {
                (format!("{statement}{name}"), vec![])
            } else {
                (
                    name.into(),
                    vec![editor::Edit {
                        range: Range { start: at, end: at },
                        expected: String::new(),
                        insert: statement,
                    }],
                )
            };
            if !emit(editor::Entry::Completion {
                id: format!("auto:{}:{name}", row.symbol_id),
                label: name.into(),
                qualified_name: format!("{spec}::{name}"),
                kind: row.kind.clone(),
                type_name: row.return_type.clone(),
                sort_key: name.into(),
                replace: editor::Edit {
                    range,
                    expected: prefix.into(),
                    insert,
                },
                imports,
            }) {
                break;
            }
        }
    }
}
