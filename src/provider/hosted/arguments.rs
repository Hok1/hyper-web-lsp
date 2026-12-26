//! Evidence for direct, module-level calls. Never infer a binding inside
//! a function, block, callback or template from its spelling.
use super::*;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Argument {
    start: usize,
    end: usize,
    actual: String,
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Calls(pub(super) BTreeMap<String, Vec<Vec<Argument>>>);

impl Calls {
    pub(super) fn retain_imports(&mut self, root: Node, body: &str, imports: &crate::File) {
        self.0.retain(|name, _| {
            imports.imports.contains_key(name) && !imports.type_imports.contains(name)
        });
        if self.0.is_empty() {
            return;
        }
        // Reject conflicting declarations in the module, not unrelated
        // block-scoped locals that happen to share the alias.
        for stmt in root.named_children(&mut root.walk()) {
            let node = stmt.child_by_field_name("declaration").unwrap_or(stmt);
            if let Some(name) = node.child_by_field_name("name") {
                self.0.remove(&body[name.byte_range()]);
            }
            if matches!(node.kind(), "lexical_declaration" | "variable_declaration") {
                for var in node.named_children(&mut node.walk()) {
                    if let Some(name) = var.child_by_field_name("name") {
                        self.0.retain(|alias, _| {
                            !body[name.byte_range()]
                                .split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$')
                                .any(|w| w == alias)
                        });
                    }
                }
            }
        }
    }
    pub(super) fn observe(&mut self, n: Node, f: Node, args: Node, body: &str, base: usize) {
        if !n.parent().is_some_and(|stmt| {
            stmt.kind() == "expression_statement"
                && stmt.parent().is_some_and(|p| p.kind() == "program")
        }) || n.child_by_field_name("type_arguments").is_some()
            || args.named_child_count() == 0
            || suppressed(body, n.start_byte())
        {
            return;
        }
        let literals: Option<Vec<_>> = args
            .named_children(&mut args.walk())
            .map(|value| {
                Some(Argument {
                    start: base + value.start_byte(),
                    end: base + value.end_byte(),
                    actual: primitive(value, body)?.into(),
                })
            })
            .collect();
        if let Some(values) = literals {
            self.0
                .entry(body[f.byte_range()].into())
                .or_default()
                .push(values);
        }
    }
}

impl View<'_> {
    pub(super) fn check_arguments(
        &mut self,
        doc: &Document,
        others: &BTreeMap<String, (Document, View)>,
        project: &crate::Project,
        available: &std::collections::BTreeSet<String>,
        c: &Cancellation,
    ) -> std::result::Result<(), Status> {
        let source = project.relative(&doc.uri).ok_or(Status::Error)?;
        let modules = others
            .iter()
            .map(|(key, (d, v))| (key.as_str(), (d, v)))
            .collect();
        for (name, calls) in &self.arguments.0 {
            if c.cancelled() {
                return Err(Status::Cancelled);
            }
            let Some((spec, id)) = self.imports.imports.get(name) else {
                continue;
            };
            if self.imports.type_imports.contains(name) || self.namespaces.contains_key(name) {
                continue;
            }
            let Some((_, owner, row)) =
                resolve_export(project, &modules, available, &source, spec, id, false)
            else {
                continue;
            };
            if row.kind != "function"
                || owner.scripts.len() != 1
                || !owner
                    .plain_parameters
                    .iter()
                    .any(|&i| std::ptr::eq(&owner.rows[i], row))
            {
                continue;
            }
            let Some(params) = &row.parameter_types else {
                continue;
            };
            for values in calls {
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                if values.len() != params.len() {
                    continue;
                }
                for (idx, (arg, ty)) in values.iter().zip(params).enumerate() {
                    let Some(expected @ ("boolean" | "string" | "number" | "bigint")) =
                        ty.as_deref()
                    else {
                        continue;
                    };
                    if expected != arg.actual {
                        self.mismatches.push((
                            arg.start,
                            arg.end,
                            Mismatch::Argument,
                            format!(
                                "Argument {} expects {expected}, received {}",
                                idx + 1,
                                arg.actual
                            ),
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}
