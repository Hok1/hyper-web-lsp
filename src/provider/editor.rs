use super::{WebProvider, hosted};
use hyper_lsp_core::{Cancellation, Handle, Range, Status, byte_offset, editor::*, position};
use std::{hash::BuildHasher, sync::Arc};

fn span(text: &str, a: usize, b: usize) -> Outcome<Range> {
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
            index_version: 5,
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
        let doc = q.document.as_ref().ok_or(Status::Unsupported)?;
        let uri = &doc.uri;
        let root = self.root.as_ref().ok_or(Status::Error)?;
        if crate::Project::at(root.clone()).relative(uri).is_none()
            || uri.contains(['?', '#'])
            || q.limit == 0
            || q.limit > 200
        {
            return Err(Status::Error);
        }
        let snap = h.read(&q.session_id, uri).map_err(|_| Status::Stale)?;
        if snap.version != doc.version || snap.revision != q.revision {
            return Err(Status::Stale);
        }
        let text = &*snap.text;
        let bytes = text.len().saturating_mul(16).saturating_add(4096);
        if bytes > cap {
            return Err(Status::BudgetExceeded);
        }
        let _lease = h.reserve(bytes).map_err(|_| Status::BudgetExceeded)?;
        let view = match &self.shared {
            Some(b) => b.view(uri, c)?,
            None => hosted::parse(uri, snap.text.clone(), c, &q.workspace_id, None)?,
        };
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
                    && !view
                        .literals
                        .iter()
                        .any(|&(start, end)| start < at && at <= end)
                    && !text[..a].trim_end().ends_with('.')
                {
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
                            break;
                        }
                    }
                }
            }
            Action::Diagnostics(Scope::File) | Action::CodeActions { .. } => {
                for &at in &view.redundant {
                    let range = span(text, at, at + 1)?;
                    let id = format!(
                        "web-extra-semicolon-{}",
                        self.cursor_key.hash_one((uri, doc.version, q.revision, at))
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
            }
            Action::Format {
                selection, style, ..
            } if style.is_empty() => {
                let mut edits = vec![];
                for &at in &view.assigns {
                    if c.cancelled() {
                        return Err(Status::Cancelled);
                    }
                    let range = span(text, at, at + 1)?;
                    if selection.is_none_or(|r| r.start <= range.start && range.end <= r.end) {
                        edits.push(Edit {
                            range,
                            expected: "=".into(),
                            insert: " = ".into(),
                        });
                    }
                }
                if !edits.is_empty() {
                    emit(Entry::Format {
                        id: "web-assignment-spacing".into(),
                        edits,
                    });
                }
            }
            Action::Hover(p) | Action::SignatureHelp(p) => {
                let at = byte_offset(text, *p).map_err(|_| Status::Error)?;
                let hover = matches!(q.action, Action::Hover(_));
                if let Some((a, b, _, _, commas)) =
                    view.calls.iter().rev().find(|(a, b, l, r, _)| {
                        if hover {
                            *a <= at && at < *b
                        } else {
                            *l < at && at < *r
                        }
                    })
                {
                    let mut matches = view
                        .rows
                        .iter()
                        .filter(|d| d.parent_id.is_none() && d.name == text[*a..*b]);
                    if let Some(row) = matches.next()
                        && matches.next().is_none()
                        && let Some(sig) = &row.signature
                    {
                        if hover {
                            emit(Entry::Hover {
                                declaration: span(text, *a, *b)?,
                                signature: sig.clone(),
                                summary: row.kind.clone(),
                                source: Location {
                                    document: doc.clone(),
                                    range: row.selection,
                                },
                            });
                        } else {
                            let idx = commas.partition_point(|i| *i < at);
                            emit(Entry::SignatureHelp {
                                signatures: vec![sig.clone()],
                                active_signature: 0,
                                active_parameter: row
                                    .parameter_types
                                    .as_ref()
                                    .and_then(|ps| (idx < ps.len()).then_some(idx)),
                            });
                        }
                    }
                }
            }
            _ => return Err(Status::Unsupported),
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
            partial_reason: Some("Local script declarations only".into()),
        })
    }
}
