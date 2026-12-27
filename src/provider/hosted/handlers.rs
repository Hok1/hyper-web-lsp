//! Direct invocation at the base of a statement chain in a module function.
use super::*;

fn invocation(stmt: Node) -> Option<(Node, Node)> {
    if !matches!(stmt.kind(), "expression_statement" | "return_statement") {
        return None;
    }
    let mut expr = stmt.named_child(0)?;
    loop {
        match expr.kind() {
            "await_expression" | "parenthesized_expression" => expr = expr.named_child(0)?,
            "call_expression" => {
                let f = expr.child_by_field_name("function")?;
                if f.kind() == "identifier" {
                    return Some((f, expr.child_by_field_name("arguments")?));
                }
                // Follow only the receiver, never the callback arguments.
                if f.kind() != "member_expression" {
                    return None;
                }
                expr = f.child_by_field_name("object")?;
            }
            _ => return None,
        }
    }
}

impl View<'_> {
    pub(super) fn record_call(&mut self, f: Node, args: Node, base: usize) {
        let commas = args
            .children(&mut args.walk())
            .filter(|t| t.kind() == ",")
            .map(|t| base + t.start_byte())
            .collect();
        self.calls.push((
            base + f.start_byte(),
            base + f.end_byte(),
            base + args.start_byte(),
            base + args.end_byte(),
            commas,
        ));
    }

    pub(super) fn handler_calls(
        &mut self,
        n: Node,
        body: &str,
        base: usize,
        index: usize,
        loop_start: usize,
    ) -> std::result::Result<(), Status> {
        let (Some(params), Some(block)) = (
            n.child_by_field_name("parameters"),
            n.child_by_field_name("body"),
        ) else {
            return Ok(());
        };
        if self.plain_parameters.binary_search(&index).is_ok() && !self.gap {
            self.parameter_members(params, block, body, base, index, loop_start)?;
        }
        if self.imports.imports.is_empty() {
            return Ok(());
        }
        // The declaration walk has finished the whole function, including
        // later declarations and hoisted var bindings in nested blocks.
        // Treat every name in a destructuring pattern as a possible binding.
        let mut shadowed = std::collections::BTreeSet::new();
        let names = std::iter::once(&body[params.byte_range()])
            .chain(self.rows[index..].iter().map(|r| r.name.as_str()))
            .chain(
                self.loop_bindings[loop_start..]
                    .iter()
                    .map(|r| &body[r.clone()]),
            );
        for pattern in names {
            if self.cancel.is_some_and(Cancellation::cancelled) {
                return Err(Status::Cancelled);
            }
            if pattern.contains('\\') {
                return Ok(());
            }
            for token in pattern.split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$') {
                if let Some((name, _)) = self.imports.imports.get_key_value(token) {
                    shadowed.insert(name.clone());
                }
            }
        }
        for stmt in block.named_children(&mut block.walk()) {
            if self.cancel.is_some_and(Cancellation::cancelled) {
                return Err(Status::Cancelled);
            }
            let Some((f, args)) = invocation(stmt) else {
                continue;
            };
            let name = &body[f.byte_range()];
            if name != "arguments"
                && self.imports.imports.contains_key(name)
                && !shadowed.contains(name)
            {
                // Share the same lexical proof as hover and signature help.
                if self.check_literals {
                    self.arguments.observe(f, args, body, base);
                }
                self.record_call(f, args, base);
            }
        }
        Ok(())
    }

    // Record the parameter slot, not the result of resolving a dependency.
    // This lets a saved handler reuse its facts after a barrel changes.
    fn parameter_members(
        &mut self,
        params: Node,
        block: Node,
        body: &str,
        base: usize,
        index: usize,
        loop_start: usize,
    ) -> std::result::Result<(), Status> {
        let mut bindings = BTreeMap::new();
        for (slot, p) in params.named_children(&mut params.walk()).enumerate() {
            let Some(id) = p.child_by_field_name("pattern") else {
                return Ok(());
            };
            let name = &body[id.byte_range()];
            if bindings.insert(name, (slot, None::<&str>)).is_some() {
                return Ok(());
            }
        }
        if bindings.is_empty() {
            return Ok(());
        }
        let locals = self.rows[index + 1..]
            .iter()
            .map(|r| r.name.as_str())
            .chain(
                self.loop_bindings[loop_start..]
                    .iter()
                    .map(|r| &body[r.clone()]),
            );
        let mut counts = BTreeMap::new();
        for pattern in locals {
            if pattern.contains('\\') {
                return Ok(());
            }
            for name in pattern.split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$') {
                if !name.is_empty() {
                    *counts.entry(name).or_insert(0usize) += 1;
                    bindings.remove(name);
                }
            }
        }
        if bindings.is_empty() {
            return Ok(());
        }
        // Descend only through expressions that cannot introduce a scope.
        let mut cursor = block.walk();
        if !cursor.goto_first_child() {
            return Ok(());
        }
        loop {
            if self.cancel.is_some_and(Cancellation::cancelled) {
                return Err(Status::Cancelled);
            }
            let node = cursor.node();
            // The cursor visits direct statements in source order. Accept
            // only a fresh, immutable alias and at most one static field.
            if node.kind() == "variable_declarator"
                && node.parent().is_some_and(|p| {
                    p.kind() == "lexical_declaration"
                        && p.child_by_field_name("kind")
                            .is_some_and(|k| k.kind() == "const")
                })
                && node.child_by_field_name("type").is_none()
                && let Some(id) = node
                    .child_by_field_name("name")
                    .filter(|n| n.kind() == "identifier")
                && let Some(value) = node.child_by_field_name("value")
            {
                let name = &body[id.byte_range()];
                if counts.get(name) == Some(&1) {
                    if value.kind() == "identifier" {
                        if let Some(&source) = bindings.get(&body[value.byte_range()]) {
                            bindings.insert(name, source);
                        }
                    } else if value.kind() == "member_expression"
                        && value.child_by_field_name("optional_chain").is_none()
                        && let Some(obj) = value
                            .child_by_field_name("object")
                            .filter(|n| n.kind() == "identifier")
                        && let Some(&(slot, None)) = bindings.get(&body[obj.byte_range()])
                        && let Some(prop) = value
                            .child_by_field_name("property")
                            .filter(|n| n.kind() == "property_identifier")
                    {
                        bindings.insert(name, (slot, Some(&body[prop.byte_range()])));
                    }
                }
            }
            if node.kind() == "member_expression"
                && let Some(obj) = node
                    .child_by_field_name("object")
                    .filter(|o| o.kind() == "identifier")
                && let Some(&(slot, field)) = bindings.get(&body[obj.byte_range()])
                && let Some(prop) = node
                    .child_by_field_name("property")
                    .filter(|p| p.kind() == "property_identifier")
            {
                if let Some(field) = field {
                    self.projections
                        .insert(base + prop.start_byte(), field.into());
                }
                self.parameter_accesses.push((
                    base + prop.start_byte(),
                    base + prop.end_byte(),
                    index,
                    slot,
                ));
            }
            if matches!(
                node.kind(),
                "lexical_declaration"
                    | "variable_declaration"
                    | "variable_declarator"
                    | "return_statement"
                    | "expression_statement"
                    | "binary_expression"
                    | "parenthesized_expression"
                    | "call_expression"
                    | "arguments"
                    | "await_expression"
                    | "member_expression"
                    | "ternary_expression"
                    | "unary_expression"
            ) && cursor.goto_first_child()
            {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() || cursor.node() == block {
                    return Ok(());
                }
            }
        }
    }
}
