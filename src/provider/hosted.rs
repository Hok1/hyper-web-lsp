use super::WebProvider;
use hyper_lsp_core::{hosted::*, *};
use std::{collections::BTreeMap, hash::BuildHasher, sync::Arc};
use tree_sitter::{Node, Parser};

struct View<'a> {
    heritage: Vec<(usize, String, bool)>,
    excluded: Vec<usize>,
    overrides: Vec<usize>,
    text: &'a str,
    rows: Vec<Declaration>,
    gap: bool,
    counts: BTreeMap<String, usize>,
    cancel: &'a Cancellation,
}
fn annotation(n: Node, s: &str, key: &str) -> Option<String> {
    let value = s[n.child_by_field_name(key)?.byte_range()]
        .trim_start_matches(':')
        .trim();
    (!value.is_empty()).then(|| value.into())
}
impl View<'_> {
    fn span(&self, n: Node, base: usize) -> std::result::Result<Range, Status> {
        let at = |i| position(self.text, i).map_err(|_| Status::Error);
        Ok(Range {
            start: at(base + n.start_byte())?,
            end: at(base + n.end_byte())?,
        })
    }
    fn visit(
        &mut self,
        n: Node,
        body: &str,
        base: usize,
        parent: Option<usize>,
        module: &str,
        depth: u8,
    ) -> std::result::Result<(), Status> {
        if self.cancel.cancelled() {
            return Err(Status::Cancelled);
        }
        if depth > 80 || self.rows.len() >= 2000 {
            self.gap = true;
            return Ok(());
        }
        let kind = match n.kind() {
            "internal_module" => "namespace",
            "interface_declaration" => "interface",
            "class_declaration" | "abstract_class_declaration" => "class",
            "function_declaration" | "function_signature" | "generator_function_declaration" => {
                "function"
            }
            "method_definition" | "method_signature" | "abstract_method_signature" => "method",
            "type_alias_declaration" => "type",
            "variable_declarator" => "variable",
            "public_field_definition" | "property_signature" => "property",
            "enum_declaration" => "enum",
            _ => "",
        };
        let mut owner = parent;
        if !kind.is_empty()
            && let Some(id) = n.child_by_field_name("name")
        {
            let name = &body[id.byte_range()];
            let mut full = n;
            while let Some(a) = full.parent() {
                if matches!(a.kind(), "export_statement" | "ambient_declaration")
                    || matches!(a.kind(), "lexical_declaration" | "variable_declaration")
                        && a.named_child_count() == 1
                {
                    full = a
                } else {
                    break;
                }
            }
            let callable = n
                .child_by_field_name("value")
                .filter(|v| matches!(v.kind(), "arrow_function" | "function_expression"))
                .unwrap_or(n);
            let params = callable.child_by_field_name("parameters");
            let parameter_types = params.map(|list| {
                list.named_children(&mut list.walk())
                    .filter(|p| p.kind() != "comment")
                    .map(|p| annotation(p, body, "type"))
                    .collect()
            });
            let return_type = annotation(callable, body, "return_type");
            let signature = params.map(|list| {
                let start = callable
                    .child_by_field_name("type_parameters")
                    .unwrap_or(list)
                    .start_byte();
                let end = callable
                    .child_by_field_name("return_type")
                    .unwrap_or(list)
                    .end_byte();
                format!("{name}{}", &body[start..end])
            });
            let parent_id = parent.map(|i| self.rows[i].symbol_id.clone());
            let key = format!(
                "{}/{}:{}:{}",
                parent_id.as_deref().unwrap_or(module),
                kind,
                name,
                signature.as_deref().unwrap_or("")
            );
            if key.len() > 4096 {
                self.gap = true;
                return Ok(());
            }
            let count = self.counts.entry(key.clone()).or_default();
            *count += 1;
            let symbol_id = format!("{key}#{count}");
            let range = self.span(full, base)?;
            let selection = self.span(id, base)?;
            let index = self.rows.len();
            if parent.is_none() && !full.parent().is_some_and(|p| p.kind() == "program") {
                self.excluded.push(index)
            }
            if kind == "class"
                && parent.is_none()
                && n.child_by_field_name("type_parameters").is_none()
            {
                for h in n
                    .named_children(&mut n.walk())
                    .filter(|x| x.kind() == "class_heritage")
                {
                    for clause in h.named_children(&mut h.walk()) {
                        let implements = clause.kind() == "implements_clause";
                        for ty in clause.named_children(&mut clause.walk()) {
                            if matches!(ty.kind(), "identifier" | "type_identifier") {
                                if self.heritage.len() >= 2000 {
                                    self.gap = true;
                                    return Ok(());
                                }
                                self.heritage.push((
                                    index,
                                    body[ty.byte_range()].into(),
                                    implements,
                                ));
                            }
                        }
                    }
                }
            }
            if kind == "method"
                && n.children(&mut n.walk())
                    .any(|x| matches!(&body[x.byte_range()], "private" | "static" | "get" | "set"))
            {
                self.excluded.push(index)
            }
            if kind == "method"
                && n.children(&mut n.walk())
                    .any(|x| matches!(x.kind(), "override" | "override_modifier"))
            {
                self.overrides.push(index)
            }
            owner = Some(index);
            self.rows.push(Declaration {
                symbol_id,
                parent_id,
                name: name.into(),
                kind: kind.into(),
                range,
                selection,
                signature,
                parameter_types,
                return_type,
            });
        }
        for child in n.named_children(&mut n.walk()) {
            self.visit(child, body, base, owner, module, depth + 1)?
        }
        Ok(())
    }
}

impl WebProvider {
    fn window<T>(
        &self,
        h: &Handle,
        q: &HostedQuery,
        c: &Cancellation,
        build: impl FnOnce(View) -> (Vec<T>, Option<String>),
    ) -> HostedResult<T> {
        let s = q.scope();
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let cap = self
            .attached
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(id, _, _)| {
                id == &s.workspace_id && id == &h.workspace && Arc::ptr_eq(&self.host, &h.host)
            })
            .map(|x| x.1)
            .ok_or(Status::Error)?;
        let uri = &s.document.uri;
        let root = self.root.as_ref().ok_or(Status::Error)?;
        if crate::Project::at(root.clone()).relative(uri).is_none()
            || url::Url::parse(uri).ok().is_none_or(|u| {
                !u.as_str().starts_with(root.as_str())
                    || u.fragment().is_some()
                    || u.query().is_some()
            })
        {
            return Err(Status::Error);
        }
        let generation = self.cache.lock().unwrap().generation;
        let snap = h.read(&s.session_id, uri).map_err(|_| Status::Error)?;
        if snap.version != s.document.version || snap.revision != s.revision {
            return Err(Status::Stale);
        }
        let bytes = snap.text.len().saturating_mul(16).saturating_add(4096);
        if bytes > cap {
            return Err(Status::BudgetExceeded);
        }
        // Reuse the existing reservation without keeping both parsed views alive.
        let cached = self.cache.lock().unwrap().snapshot.take();
        let _lease = match cached {
            Some((_, _, lease)) => lease,
            None => h.reserve(bytes).map_err(|_| Status::BudgetExceeded)?,
        };
        let text = &*snap.text;
        let token = self
            .cursor_key
            .hash_one((generation, format!("{s:?}"), text));
        let cursor =
            |offset: usize| format!("{}-{offset}", self.cursor_key.hash_one((token, offset)));
        let offset = match q.cursor() {
            None => 0,
            Some(raw) => raw
                .split_once('-')
                .and_then(|(_, v)| v.parse().ok())
                .filter(|i| cursor(*i) == raw)
                .ok_or(Status::Stale)?,
        };
        let mut view = View {
            heritage: vec![],
            excluded: vec![],
            overrides: vec![],
            text,
            rows: vec![],
            gap: false,
            counts: BTreeMap::new(),
            cancel: c,
        };
        let mut parser = Parser::new();
        let lang = if uri.ends_with("sx") || uri.ends_with(".js") {
            tree_sitter_typescript::LANGUAGE_TSX
        } else {
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT
        };
        parser
            .set_language(&lang.into())
            .map_err(|_| Status::Error)?;
        let module = format!("web:{}:{uri}", s.workspace_id);
        let mut blocks = vec![];
        if uri.ends_with(".vue") {
            let mut rest = text;
            while let Some((_, tag)) = rest.split_once("<script") {
                let Some((attrs, tail)) = tag.split_once('>') else {
                    view.gap = true;
                    break;
                };
                let Some((body, next)) = tail.split_once("</script>") else {
                    view.gap = true;
                    break;
                };
                view.gap |= attrs.contains("src=");
                blocks.push((text.len() - tail.len(), body));
                rest = next;
            }
        } else if matches!(uri.rsplit('.').next(), Some("ts" | "js" | "tsx" | "jsx")) {
            blocks.push((0, text))
        } else {
            return Err(Status::Unsupported);
        }
        for (base, body) in blocks {
            let tree = parser.parse(body, None).ok_or(Status::Error)?;
            view.gap |= tree.root_node().has_error();
            view.visit(tree.root_node(), body, base, None, &module, 0)?;
        }
        let (items, partial_reason) = build(view);
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if h.revision() != s.revision || self.cache.lock().unwrap().generation != generation {
            return Err(Status::Stale);
        }
        let end = offset + s.limit;
        Ok(Batch {
            next_cursor: (end < items.len()).then(|| cursor(end)),
            items: items.into_iter().skip(offset).take(s.limit).collect(),
            partial_reason,
        })
    }
}
fn visible(span: Range, q: &HostedQuery) -> bool {
    q.scope()
        .visible
        .is_none_or(|v| span.start < v.end && span.end > v.start)
}
fn edges(v: View, q: &HostedQuery) -> (Vec<Relation>, Option<String>) {
    use RelationKind::*;
    let mut edges = vec![];
    let endpoint = |d: &Declaration| Endpoint {
        document: q.scope().document.clone(),
        selection: d.selection,
        symbol_id: d.symbol_id.clone(),
    };
    let mut pair = |a: &Declaration, b: &Declaration, k, rev| {
        for (src, dst, kind) in [(a, b, k), (b, a, rev)] {
            if visible(src.selection, q) {
                edges.push(Relation {
                    source: endpoint(src),
                    target: endpoint(dst),
                    kind,
                    confidence: Confidence::Exact,
                })
            }
        }
    };
    let reason = Some("Only explicit same-module relations are covered".into());
    if v.gap {
        return (edges, Some("Incomplete syntax or traversal limit".into()));
    }
    let mut roots = BTreeMap::<_, Vec<_>>::new();
    let mut overrides = BTreeMap::new();
    for i in &v.overrides {
        let method = &v.rows[*i];
        if let Some(parent) = &method.parent_id
            && !v.excluded.contains(i)
        {
            overrides
                .entry(parent)
                .or_insert_with(Vec::new)
                .push(method)
        }
    }
    let mut methods = BTreeMap::<_, Vec<_>>::new();
    for (i, d) in v.rows.iter().enumerate() {
        if v.excluded.contains(&i) {
            continue;
        }
        if d.parent_id.is_none() {
            roots.entry(&d.name).or_default().push(d)
        }
        if d.kind == "method" {
            methods.entry((&d.parent_id, &d.name)).or_default().push(d)
        }
    }
    for (index, name, implements) in &v.heritage {
        if v.excluded.contains(index) {
            continue;
        }
        let source = &v.rows[*index];
        let Some([target]) = roots.get(name).map(Vec::as_slice) else {
            continue;
        };
        if *implements && target.kind == "interface" {
            pair(source, target, Implements, ImplementedBy)
        }
        if !implements && target.kind == "class" && source.symbol_id != target.symbol_id {
            for method in overrides.get(&source.symbol_id).into_iter().flatten() {
                let base_id = Some(target.symbol_id.clone());
                if let Some([base]) = methods.get(&(&base_id, &method.name)).map(Vec::as_slice)
                    && base.signature == method.signature
                    && method.signature.is_some()
                    && base
                        .parameter_types
                        .as_ref()
                        .is_some_and(|p| p.iter().all(Option::is_some))
                    && method.return_type.is_some()
                {
                    pair(method, base, Override, OverriddenBy)
                }
            }
        }
    }
    (edges, reason)
}
impl HostedProvider for WebProvider {
    fn relations(&self, h: &Handle, q: &HostedQuery, c: &Cancellation) -> HostedResult<Relation> {
        self.window(h, q, c, |v| edges(v, q))
    }
    fn structure(
        &self,
        h: &Handle,
        q: &HostedQuery,
        c: &Cancellation,
    ) -> HostedResult<Declaration> {
        self.window(h, q, c, |v| {
            (
                v.rows.into_iter().filter(|d| visible(d.range, q)).collect(),
                v.gap.then(|| "syntax or traversal limit".into()),
            )
        })
    }
}
