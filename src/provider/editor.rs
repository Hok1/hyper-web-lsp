use super::{WebProvider, hosted};
use hyper_lsp_core::{Cancellation, Handle, Range, Status, byte_offset, editor::*, position};
use std::{hash::BuildHasher, sync::Arc};

pub(super) fn span(text: &str, a: usize, b: usize) -> Outcome<Range> {
    Ok(Range {
        start: position(text, a).map_err(|_| Status::Error)?,
        end: position(text, b).map_err(|_| Status::Error)?,
    })
}
fn ident(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}
impl EditorProvider for WebProvider {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: "web".into(),
            language: "web".into(),
            major: 1,
            config: "ts-tsx-vue".into(),
            index_version: super::shared_web::FACT_VERSION.into(),
            operations: vec![
                Kind::Completion,
                Kind::SignatureHelp,
                Kind::Hover,
                Kind::Diagnostics,
                Kind::CodeActions,
                Kind::Format,
            ],
            max_page: 200,
        }
    }
    fn query(&self, h: &Handle, q: &Query, c: &Cancellation) -> Outcome<Batch> {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let cap = self
            .attached
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(id, _, _)| {
                id == &q.workspace_id && id == &h.workspace && Arc::ptr_eq(&self.host, &h.host)
            })
            .map(|x| x.1)
            .ok_or(Status::Error)?;
        if q.limit == 0 || q.limit > 200 {
            return Err(Status::Error);
        }
        if let Action::Diagnostics(scope @ (Scope::Project | Scope::Affected(_))) = &q.action {
            if q.document.is_some() {
                return Err(Status::Error);
            }
            return self.diagnostics(h, q, c, scope);
        }
        let doc = q.document.as_ref().ok_or(Status::Unsupported)?;
        let uri = &doc.uri;
        let root = self.root.as_ref().ok_or(Status::Error)?;
        if crate::Project::at(root.clone()).relative(uri).is_none() || uri.contains(['?', '#']) {
            return Err(Status::Error);
        }
        let snap = h.read(&q.session_id, uri).map_err(|_| Status::Stale)?;
        if snap.version != doc.version || snap.revision != q.revision {
            return Err(Status::Stale);
        }
        let text = &*snap.text;
        if let Action::Hover(p) | Action::SignatureHelp(p) = &q.action {
            if q.cursor.is_some() {
                return Err(Status::Stale);
            }
            let at = byte_offset(text, *p).map_err(|_| Status::Error)?;
            let hover = matches!(q.action, Action::Hover(_));
            let generation = || q.generation;
            let hosted =
                hyper_lsp_core::hosted::Hosted::new(h, &q.session_id, &generation, Some(self));
            let ticket = hosted.query(&q.request_id, doc.clone(), None, 1);
            if ticket.scope().revision != q.revision {
                return Err(Status::Stale);
            }
            let page = self.window(
                h,
                &ticket,
                c,
                hosted::Search::Call { at, hover },
                |view, others, project, available| {
                    let mut items = Vec::new();
                    if let Some((a, b, _, _, commas)) = view.call_at(at, hover)
                        && let Some(name) = text.get(*a..*b)
                        && let Ok(declaration) = span(text, *a, *b)
                        && let Some((target, row)) =
                            hosted::callable(name, doc, &view, others, project, available)
                        && let Some(sig) = &row.signature
                    {
                        if hover {
                            items.push(Entry::Hover {
                                declaration,
                                signature: sig.clone(),
                                summary: row.kind.clone(),
                                source: Location {
                                    document: target.clone(),
                                    range: row.selection,
                                },
                            });
                        } else {
                            let idx = commas.partition_point(|i| *i < at);
                            items.push(Entry::SignatureHelp {
                                signatures: vec![sig.clone()],
                                active_signature: 0,
                                active_parameter: row
                                    .parameter_types
                                    .as_ref()
                                    .and_then(|ps| (idx < ps.len()).then_some(idx)),
                            });
                        }
                    }

                    (
                        items,
                        Some("Only uniquely resolved direct calls are covered".into()),
                    )
                },
            )?;
            return Ok(Batch {
                items: page.items,
                next_cursor: None,
                partial_reason: page.partial_reason,
            });
        }
        let token = self.cursor_key.hash_one((
            &q.session_id,
            q.generation,
            q.revision,
            uri,
            doc.version,
            format!("{:?}", q.action),
            q.limit,
        ));
        let cursor = |i: usize| format!("{i}-{}", self.cursor_key.hash_one((token, i)));
        let skip = match &q.cursor {
            None => 0,
            Some(raw) => raw
                .split_once('-')
                .and_then(|(i, _)| i.parse().ok())
                .filter(|i| cursor(*i) == *raw)
                .ok_or(Status::Stale)?,
        };
        let mut items = vec![];
        let mut next_cursor = None;
        let mut count = 0;
        let mut emit = |item| {
            if count >= skip {
                if items.len() == q.limit {
                    next_cursor = Some(cursor(count));
                    return false;
                }
                items.push(item);
            }
            count += 1;
            true
        };
        if let Action::Completion { position: p, .. } = &q.action {
            let at = byte_offset(text, *p).map_err(|_| Status::Error)?;
            let a = text[..at].trim_end_matches(ident).len();
            let b = text.len() - text[at..].trim_start_matches(ident).len();
            if text[..a].ends_with('.') {
                let range = span(text, a, b)?;
                let generation = || q.generation;
                let hosted =
                    hyper_lsp_core::hosted::Hosted::new(h, &q.session_id, &generation, Some(self));
                let ticket = hosted.query(&q.request_id, doc.clone(), None, 1);
                if ticket.scope().revision != q.revision {
                    return Err(Status::Stale);
                }
                self.window(
                    h,
                    &ticket,
                    c,
                    hosted::Search::Members { at },
                    |view, others, project, available| {
                        if let Some((owner, ty)) =
                            hosted::members(at, doc, &view, others, project, available)
                        {
                            for (i, row) in owner.rows.iter().enumerate() {
                                if c.cancelled() {
                                    break;
                                }
                                if row.parent_id.as_ref() == Some(&ty.symbol_id)
                                    && matches!(row.kind.as_str(), "property" | "method")
                                    && row.name.starts_with(&text[a..at])
                                    && row.name.chars().all(ident)
                                    && !emit(Entry::Completion {
                                        id: row.symbol_id.clone(),
                                        label: row.name.clone(),
                                        qualified_name: format!("{}.{}", ty.name, row.name),
                                        kind: row.kind.clone(),
                                        type_name: owner
                                            .field_types
                                            .get(&i)
                                            .or(row.return_type.as_ref())
                                            .cloned(),
                                        sort_key: row.name.clone(),
                                        replace: Edit {
                                            range,
                                            expected: text[a..b].into(),
                                            insert: row.name.clone(),
                                        },
                                        imports: vec![],
                                    })
                                {
                                    break;
                                }
                            }
                        }
                        (Vec::<()>::new(), None)
                    },
                )?;
                return Ok(Batch {
                    items,
                    next_cursor,
                    partial_reason: Some("Explicit interface members only".into()),
                });
            }
        }
        let mut imported_call = None;
        let mut auto = None;
        let mut render = |view: hosted::View| -> Outcome<()> {
            match &q.action {
                Action::Completion { position: p, .. } => {
                    let at = byte_offset(text, *p).map_err(|_| Status::Error)?;
                    let a = text[..at].trim_end_matches(ident).len();
                    let b = text.len() - text[at..].trim_start_matches(ident).len();
                    let range = span(text, a, b)?;
                    if view
                        .scripts
                        .iter()
                        .any(|&(start, end)| start <= a && b <= end)
                        && (!view
                            .literals
                            .iter()
                            .any(|&(start, end)| start < at && at <= end)
                            || view.interpolated_call(text, a, b))
                        && !text[..a].trim_end().ends_with('.')
                    {
                        // Only an existing, lexically proven callee can reuse the
                        // imported binding. A partial spelling alone is not proof.
                        if a < at && view.imported_call_at(&text[a..b], a, b) {
                            imported_call = Some((a, b, range));
                        } else if at == b && a < at {
                            auto = view.import_site(uri, text, a, b);
                        }
                        for row in &view.rows {
                            if c.cancelled() {
                                return Err(Status::Cancelled);
                            }
                            if row.parent_id.is_none()
                                && row.name.starts_with(&text[a..at])
                                && !emit(Entry::Completion {
                                    id: row.symbol_id.clone(),
                                    label: row.name.clone(),
                                    qualified_name: row.name.clone(),
                                    kind: row.kind.clone(),
                                    type_name: row.return_type.clone(),
                                    sort_key: row.name.clone(),
                                    replace: Edit {
                                        range,
                                        expected: text[a..b].into(),
                                        insert: row.name.clone(),
                                    },
                                    imports: vec![],
                                })
                            {
                                // A local overflow already proved there is another page.
                                imported_call = None;
                                auto = None;
                                break;
                            }
                        }
                    }
                }
                Action::Diagnostics(Scope::File) | Action::CodeActions { .. } => {
                    // A project diagnostic and its file repair use different requests
                    // but must still refer to the same authorized editor snapshot.
                    let diagnostic_scope = (
                        &q.workspace_id,
                        &q.session_id,
                        q.generation,
                        q.revision,
                        uri,
                        doc.version,
                    );
                    for &at in &view.redundant {
                        let range = span(text, at, at + 1)?;
                        let id = format!(
                            "web-extra-semicolon-{}",
                            self.cursor_key.hash_one((diagnostic_scope, at))
                        );
                        if let Action::CodeActions {
                            diagnostic_id,
                            range: r,
                        } = &q.action
                        {
                            if *diagnostic_id == id && *r == range {
                                emit(Entry::CodeAction {
                                    id,
                                    title: "Remove redundant semicolon".into(),
                                    edits: vec![Edit {
                                        range,
                                        expected: ";".into(),
                                        insert: String::new(),
                                    }],
                                });
                                break;
                            }
                        } else if !emit(Entry::Diagnostic {
                            id: id.clone(),
                            location: Location {
                                document: doc.clone(),
                                range,
                            },
                            severity: Severity::Hint,
                            rule: "web.extra-semicolon".into(),
                            message: "Redundant semicolon".into(),
                            related: vec![],
                            fix_ids: vec![id],
                        }) {
                            break;
                        }
                    }
                    if matches!(q.action, Action::Diagnostics(_)) {
                        for &(a, b, kind, ref message) in &view.mismatches {
                            if c.cancelled() {
                                return Err(Status::Cancelled);
                            }
                            let category = match kind {
                                hosted::Mismatch::Initializer => "initializer",
                                hosted::Mismatch::Return => "return",
                                hosted::Mismatch::Argument => "argument",
                            };
                            if !emit(Entry::Diagnostic {
                                id: format!(
                                    "web-{category}-{}",
                                    self.cursor_key.hash_one((diagnostic_scope, a, b))
                                ),
                                location: Location {
                                    document: doc.clone(),
                                    range: span(text, a, b)?,
                                },
                                severity: Severity::Error,
                                rule: format!("web.incompatible-{category}"),
                                message: message.clone(),
                                related: vec![],
                                fix_ids: vec![],
                            }) {
                                break;
                            }
                        }
                        for &(a, b) in &view.syntax {
                            if c.cancelled() {
                                return Err(Status::Cancelled);
                            }
                            if !emit(Entry::Diagnostic {
                                id: format!(
                                    "web-syntax-{}",
                                    self.cursor_key.hash_one((diagnostic_scope, a, b))
                                ),
                                location: Location {
                                    document: doc.clone(),
                                    range: span(text, a, b)?,
                                },
                                severity: Severity::Error,
                                rule: "web.syntax".into(),
                                message: if a == b {
                                    "Missing syntax token"
                                } else {
                                    "Invalid script syntax"
                                }
                                .into(),
                                related: vec![],
                                fix_ids: vec![],
                            }) {
                                break;
                            }
                        }
                    }
                }
                Action::Format {
                    selection,
                    style,
                    newline,
                } if matches!(style.as_str(), "" | "default") => {
                    let rules = super::format::rules(h, q, c, root, self.require_manifest, uri)?;
                    let edits =
                        super::format::edits(text, &view.format, *selection, newline, &rules, c)?;
                    if !edits.is_empty() {
                        emit(Entry::Format {
                            id: "web-script-format".into(),
                            edits,
                        });
                    }
                }
                _ => return Err(Status::Unsupported),
            }
            Ok(())
        };
        if matches!(q.action, Action::Diagnostics(Scope::File)) {
            let generation = || q.generation;
            let hosted =
                hyper_lsp_core::hosted::Hosted::new(h, &q.session_id, &generation, Some(self));
            let ticket = hosted.query(&q.request_id, doc.clone(), None, 1);
            if ticket.scope().revision != q.revision {
                return Err(Status::Stale);
            }
            let mut result = Err(Status::Error);
            self.window(
                h,
                &ticket,
                c,
                hosted::Search::Diagnostics,
                |view, _, _, _| {
                    result = render(view);
                    (Vec::<()>::new(), None)
                },
            )?;
            result?;
        } else {
            let cached = self.cache.lock().unwrap().snapshot.take();
            let _lease = match cached {
                Some((_, _, lease)) => lease,
                None => h.reserve(cap).map_err(|_| Status::BudgetExceeded)?,
            };
            let mut remaining = cap;
            let _source = super::source_lease(h, text.len(), &mut remaining)?;
            let mut live = Vec::new();
            let view = match &self.shared {
                Some(b) => b.view(h, &q.session_id, (uri, text), c, &mut live, false)?,
                None => hosted::parse(
                    uri,
                    text,
                    c,
                    &q.workspace_id,
                    None,
                    &mut |bytes, temporary| {
                        let lease = h.reserve(bytes)?;
                        if temporary {
                            return Ok(Some(lease));
                        }
                        live.push(lease);
                        Ok(None)
                    },
                )?,
            };
            render(view)?;
        }
        // Release the local projection before opening the same dependency
        // window as hover. Append through the existing signed page cursor.
        if let Some((a, b, range)) = imported_call {
            let name = &text[a..b];
            let generation = || q.generation;
            let hosted =
                hyper_lsp_core::hosted::Hosted::new(h, &q.session_id, &generation, Some(self));
            let ticket = hosted.query(&q.request_id, doc.clone(), None, 1);
            if ticket.scope().revision != q.revision {
                return Err(Status::Stale);
            }
            self.window(
                h,
                &ticket,
                c,
                hosted::Search::Call { at: a, hover: true },
                |view, others, project, available| {
                    if view.imported_call_at(name, a, b)
                        && let Some((_, row)) =
                            hosted::callable(name, doc, &view, others, project, available)
                        && row.signature.is_some()
                    {
                        emit(Entry::Completion {
                            id: row.symbol_id.clone(),
                            label: name.into(),
                            qualified_name: row.name.clone(),
                            kind: row.kind.clone(),
                            type_name: row.return_type.clone(),
                            sort_key: name.into(),
                            replace: Edit {
                                range,
                                expected: name.into(),
                                insert: name.into(),
                            },
                            imports: vec![],
                        });
                    }
                    (Vec::<()>::new(), None)
                },
            )?;
        }
        if let Some(site) = auto {
            let generation = || q.generation;
            let service =
                hyper_lsp_core::hosted::Hosted::new(h, &q.session_id, &generation, Some(self));
            let ticket = service.query(&q.request_id, doc.clone(), None, 1);
            if ticket.scope().revision != q.revision {
                return Err(Status::Stale);
            }
            self.window(
                h,
                &ticket,
                c,
                hosted::Search::Imports {
                    start: site.start,
                    end: site.end,
                },
                |view, others, project, available| {
                    if let Some(from) = project.relative(uri) {
                        site.suggestions(
                            &view, text, &from, others, project, available, c, &mut emit,
                        );
                    }
                    (Vec::<()>::new(), None)
                },
            )?;
        }
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if h.revision() != q.revision {
            return Err(Status::Stale);
        }
        Ok(Batch {
            items,
            next_cursor,
            partial_reason: Some(
                if matches!(q.action, Action::Diagnostics(_)) {
                    "Partial script checks and proven direct literal calls"
                } else if auto.is_some() {
                    "Local declarations and unique named imports within this project only"
                } else if imported_call.is_some() {
                    "Local declarations and proven imported calls only"
                } else {
                    "Local script declarations only"
                }
                .into(),
            ),
        })
    }
}

impl WebProvider {
    fn diagnostics(
        &self,
        h: &Handle,
        q: &Query,
        c: &Cancellation,
        scope: &Scope,
    ) -> Outcome<Batch> {
        let key = self.cursor_key.hash_one((
            &q.workspace_id,
            &q.session_id,
            q.revision,
            q.generation,
            q.limit,
            format!("{scope:?}"),
        ));
        let cursor = |idx: usize, inner: &str| {
            format!(
                "{}:{idx}:{inner}",
                self.cursor_key.hash_one((key, idx, inner))
            )
        };
        let (start, mut inner) = if let Some(raw) = &q.cursor {
            let (_, tail) = raw.split_once(':').ok_or(Status::Stale)?;
            let (n, part) = tail.split_once(':').ok_or(Status::Stale)?;
            let idx = n.parse().map_err(|_| Status::Stale)?;
            if cursor(idx, part) != *raw {
                return Err(Status::Stale);
            }
            (idx, (!part.is_empty()).then(|| part.to_owned()))
        } else {
            (0, None)
        };
        let docs = match scope {
            Scope::Affected(docs) => docs.clone(),
            Scope::Project => {
                let (mut uris, _) =
                    super::inventory(h, &q.session_id, q.revision, c, self.require_manifest)?;
                uris.sort_unstable();
                uris.dedup();
                uris.into_iter()
                    .filter(|uri| {
                        matches!(
                            uri.rsplit('.').next(),
                            Some("ts" | "tsx" | "js" | "jsx" | "vue")
                        )
                    })
                    .map(|uri| hyper_lsp_core::Document { uri, version: 0 })
                    .collect()
            }
            Scope::File => return Err(Status::Error),
        };
        let mut items = vec![];
        let mut next_cursor = None;
        for (idx, mut doc) in docs.into_iter().enumerate().skip(start) {
            if c.cancelled() {
                return Err(Status::Cancelled);
            }
            if matches!(scope, Scope::Project) {
                doc.version = h
                    .read(&q.session_id, &doc.uri)
                    .map_err(|_| Status::Stale)?
                    .version;
            }
            // Keep the file limit stable across continuations; restart a file
            // on the next page if its first batch cannot fit.
            let file = Query {
                action: Action::Diagnostics(Scope::File),
                document: Some(doc),
                cursor: inner.take(),
                workspace_id: q.workspace_id.clone(),
                session_id: q.session_id.clone(),
                request_id: q.request_id.clone(),
                revision: q.revision,
                generation: q.generation,
                limit: q.limit,
            };

            let page = self.query(h, &file, c)?;
            if items.len() + page.items.len() > q.limit {
                next_cursor = Some(cursor(idx, ""));
                break;
            }
            items.extend(page.items);
            if let Some(raw) = page.next_cursor {
                next_cursor = Some(cursor(idx, &raw));
                break;
            }
        }
        if h.revision() != q.revision {
            return Err(Status::Stale);
        }
        Ok(Batch {
            items,
            next_cursor,
            partial_reason: Some(
                "Only supported script rules checked; type coverage incomplete".into(),
            ),
        })
    }
}
