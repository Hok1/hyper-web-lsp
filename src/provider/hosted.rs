use super::WebProvider;
use hyper_lsp_core::{hosted::*, *};
use std::{collections::BTreeMap, hash::BuildHasher, sync::Arc};
use tree_sitter::{Node, Parser};

mod arguments;
mod handlers;
mod imports;
// Persistent identity only, never a trust or integrity check. Frame the four
// UTF-8 fields explicitly so Rust's Hash encoding and DefaultHasher version
// cannot change stored keys. FNV-1a 128 with a little-endian u64 byte count.
fn compact_key(fields: [&str; 4]) -> String {
    let mut hash = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    for field in fields {
        for byte in (field.len() as u64)
            .to_le_bytes()
            .into_iter()
            .chain(field.bytes())
        {
            hash = (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b);
        }
    }
    format!("web-long:{hash:032x}")
}

struct VisitFrame {
    owner: Option<usize>,
    loop_start: usize,
}
type CallSite = (usize, usize, usize, usize, Vec<usize>);
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct View<'a> {
    type_exports: std::collections::BTreeSet<String>,
    aliases: std::collections::BTreeSet<(bool, String)>,
    imports: crate::File,
    namespaces: BTreeMap<String, String>,
    exported: Vec<usize>,
    heritage: Vec<(usize, String, bool)>,
    excluded: Vec<usize>,
    overrides: Vec<usize>,
    plain_parameters: Vec<usize>,
    arguments: arguments::Calls,
    pub(super) calls: Vec<CallSite>,
    pub(super) scripts: Vec<(usize, usize)>,
    pub(super) literals: Vec<(usize, usize)>,
    trailing_access: Option<usize>,
    #[serde(skip)]
    auto_vue: BTreeMap<String, String>,
    refs: Vec<RefBinding>,
    #[serde(skip)]
    setup_factories: std::collections::BTreeSet<String>,
    bindings: BTreeMap<usize, (String, bool)>,
    // Only unconstrained parameters and explicit, simple reference arguments.
    generics: BTreeMap<usize, Vec<String>>,
    pub(super) field_types: BTreeMap<usize, String>,
    accesses: Vec<(usize, usize, String)>,
    projections: BTreeMap<usize, String>,
    optional_fields: Vec<usize>,
    parameter_accesses: Vec<(usize, usize, usize, usize)>,
    pub(super) syntax: Vec<(usize, usize)>,
    pub(super) redundant: Vec<usize>,
    pub(super) mismatches: Vec<(usize, usize, Mismatch, String)>,
    #[serde(skip)]
    loop_bindings: Vec<std::ops::Range<usize>>,
    #[serde(skip)]
    check_literals: bool,
    #[serde(skip)]
    script_origin: Option<Position>,
    pub(super) format: Vec<super::format::Hint>,

    #[serde(with = "rows")]
    pub(super) rows: Vec<Declaration>,
    gap: bool,
    #[serde(skip)]
    counts: BTreeMap<String, usize>,
    #[serde(skip)]
    cancel: Option<&'a Cancellation>,
}
fn annotation(n: Node, s: &str, key: &str) -> Option<String> {
    let value = s[n.child_by_field_name(key)?.byte_range()]
        .trim_start_matches(':')
        .trim();
    (!value.is_empty()).then(|| value.into())
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy)]
pub(super) enum Mismatch {
    Initializer,
    Return,
    Argument,
}

fn literal_mismatch(n: Node, body: &str, base: usize) -> Option<(usize, usize, Mismatch, String)> {
    let (value, expected, kind) = match n.kind() {
        "variable_declarator" => (
            n.child_by_field_name("value")?,
            annotation(n, body, "type")?,
            Mismatch::Initializer,
        ),
        "return_statement" | "arrow_function" => {
            let mut owner = n;
            let value = if n.kind() == "arrow_function" {
                n.child_by_field_name("body")?
            } else {
                // Stop at the first callable, including untyped closures.
                // Unknown boundaries (e.g. a generator) never inherit a type.
                owner = n.parent()?;
                while matches!(
                    owner.kind(),
                    "statement_block"
                        | "if_statement"
                        | "else_clause"
                        | "switch_case"
                        | "switch_default"
                        | "switch_body"
                        | "switch_statement"
                        | "for_statement"
                        | "for_in_statement"
                        | "while_statement"
                        | "do_statement"
                        | "try_statement"
                        | "catch_clause"
                        | "finally_clause"
                        | "labeled_statement"
                ) {
                    owner = owner.parent()?;
                }
                if !matches!(
                    owner.kind(),
                    "function_declaration"
                        | "function_expression"
                        | "arrow_function"
                        | "method_definition"
                ) {
                    return None;
                }
                n.named_children(&mut n.walk())
                    .find(|v| v.kind() != "comment")?
            };
            if owner
                .children(&mut owner.walk())
                .any(|v| matches!(v.kind(), "async" | "*"))
            {
                return None;
            }
            (
                value,
                annotation(owner, body, "return_type")?,
                Mismatch::Return,
            )
        }
        _ => return None,
    };
    if !matches!(
        expected.as_str(),
        "string" | "number" | "boolean" | "bigint"
    ) {
        return None;
    }
    let actual = literal_type(value, body)?;
    if actual == expected || suppressed(body, value.start_byte()) {
        return None;
    }
    Some((
        base + value.start_byte(),
        base + value.end_byte(),
        kind,
        match kind {
            Mismatch::Argument => unreachable!(),
            Mismatch::Initializer => format!("Cannot assign {actual} to {expected}"),
            Mismatch::Return => {
                format!("Cannot return {actual} from a function returning {expected}")
            }
        },
    ))
}

fn literal_type(value: Node, body: &str) -> Option<&'static str> {
    Some(match value.kind() {
        "string" | "template_string" => "string",
        "true" | "false" => "boolean",
        "number" if body[value.byte_range()].ends_with('n') => "bigint",
        "number" => "number",
        _ => return None,
    })
}
fn suppressed(body: &str, at: usize) -> bool {
    body[..at]
        .rsplit('\n')
        .skip(1)
        .map(str::trim)
        .take_while(|line| line.is_empty() || line.starts_with("//") || line.ends_with("*/"))
        .any(|line| line.contains("@ts-ignore") || line.contains("@ts-expect-error"))
}

// Only a single static property access on an imported namespace can
// identify a member. Never flatten computed expressions or chained values.
fn heritage_name(ty: Node, body: &str) -> Option<String> {
    let (object, member) = match ty.kind() {
        "identifier" | "type_identifier" => return Some(body[ty.byte_range()].into()),
        "nested_type_identifier" => ("module", "name"),
        "member_expression" if ty.child_by_field_name("optional_chain").is_none() => {
            ("object", "property")
        }
        _ => return None,
    };
    let base = ty.child_by_field_name(object)?;
    let property = ty.child_by_field_name(member)?;
    if base.kind() != "identifier"
        || !matches!(property.kind(), "type_identifier" | "property_identifier")
    {
        return None;
    }
    Some(format!(
        "{}.{}",
        &body[base.byte_range()],
        &body[property.byte_range()]
    ))
}
impl View<'_> {
    fn span(&self, n: Node, body: &str) -> std::result::Result<Range, Status> {
        // Tree-sitter columns are bytes, not UTF-16. Reuse only the row
        // and the line start, then let Core count UTF-16 within that line.
        let origin = self.script_origin.as_ref().ok_or(Status::Error)?;
        let at = |i: usize, point: tree_sitter::Point| {
            let line_start = if point.row == 0 {
                0
            } else {
                i.checked_sub(point.column).ok_or(Status::Error)?
            };
            let mut pos = position(body.get(line_start..).ok_or(Status::Error)?, i - line_start)
                .map_err(|_| Status::Error)?;
            pos.line += origin.line + point.row as u32;
            if point.row == 0 {
                pos.character += origin.character;
            }
            Ok(pos)
        };
        Ok(Range {
            start: at(n.start_byte(), n.start_position())?,
            end: at(n.end_byte(), n.end_position())?,
        })
    }
    fn visit(
        &mut self,
        root: Node,
        body: &str,
        base: usize,
        module: &str,
        local_scopes: bool,
    ) -> std::result::Result<(), Status> {
        let mut stack: Vec<VisitFrame> = Vec::new();
        for (n, entering) in crate::named_events(root) {
            if entering {
                if local_scopes && n.kind() == "variable_declarator" {
                    crate::record_scope(&mut self.imports, n, base);
                }
                let parent = stack.last().and_then(|frame| frame.owner);
                stack.push(self.enter(n, body, base, parent, module)?);
            } else {
                let VisitFrame { owner, loop_start } = stack.pop().ok_or(Status::Error)?;
                if n.kind() == "function_declaration"
                    && stack.last().and_then(|frame| frame.owner).is_none()
                    && let Some(index) = owner
                    && n.parent().is_some_and(|p| {
                        p.kind() == "program"
                            || (p.kind() == "export_statement"
                                && p.parent().is_some_and(|outer| outer.kind() == "program"))
                    })
                {
                    self.handler_calls(n, body, base, index, loop_start)?;
                    self.loop_bindings.truncate(loop_start);
                }
            }
        }
        Ok(())
    }
    fn enter(
        &mut self,
        n: Node,
        body: &str,
        base: usize,
        parent: Option<usize>,
        module: &str,
    ) -> std::result::Result<VisitFrame, Status> {
        if self.cancel.is_some_and(Cancellation::cancelled) {
            return Err(Status::Cancelled);
        }
        if n.kind() == "member_expression"
            && parent.is_none()
            && n.parent().is_some_and(|p| {
                p.kind() == "expression_statement"
                    && p.parent().is_some_and(|x| x.kind() == "program")
            })
            && let Some(obj) = n
                .child_by_field_name("object")
                .filter(|o| o.kind() == "identifier")
            && let Some(prop) = n.child_by_field_name("property")
        {
            self.accesses.push((
                base + prop.start_byte(),
                base + prop.end_byte(),
                body[obj.byte_range()].into(),
            ));
        }
        if n.is_error() || n.is_missing() {
            self.syntax
                .push((base + n.start_byte(), base + n.end_byte()));
        }
        if matches!(
            n.kind(),
            "comment" | "string" | "template_string" | "regex" | "jsx_text"
        ) {
            self.literals
                .push((base + n.start_byte(), base + n.end_byte()));
        }
        if n.kind() == "call_expression"
            && parent.is_none()
            && let Some(f) = n
                .child_by_field_name("function")
                .filter(|f| f.kind() == "identifier")
            && let Some(args) = n.child_by_field_name("arguments")
        {
            if self.check_literals
                && n.parent().is_some_and(|stmt| {
                    stmt.kind() == "expression_statement"
                        && stmt.parent().is_some_and(|p| p.kind() == "program")
                })
            {
                self.arguments.observe(f, args, body, base);
            }
            self.record_call(f, args, base);
        }
        if self.check_literals
            && let Some(issue) = literal_mismatch(n, body, base)
        {
            self.mismatches.push(issue);
        }
        if n.kind() == "empty_statement"
            && n.parent().is_some_and(|p| p.kind() == "program")
            && body[..n.start_byte()].ends_with(';')
        {
            self.redundant.push(base + n.start_byte());
        }
        super::format::collect(n, body, base, &mut self.format);
        // A sibling star cannot prove uniqueness if scan skipped an
        // unsupported namespace, type-only star, or commented star.
        if n.kind() == "namespace_export"
            || (n.kind() == "export_statement"
                && n.children(&mut n.walk()).any(|x| x.kind() == "*")
                && !n.child(1).is_some_and(|x| x.kind() == "*"))
        {
            self.gap = true;
        }
        if n.kind() == "namespace_import"
            && let Some(alias) = n.named_child(0)
            && let Some(stmt) = n.parent().and_then(|clause| clause.parent())
            && let Some(spec) = stmt.child_by_field_name("source")
        {
            let name = &body[alias.byte_range()];
            let path = &body[spec.byte_range()];
            if !self.aliases.insert((false, name.into()))
                || path.contains('\\')
                || !stmt.parent().is_some_and(|p| p.kind() == "program")
            {
                self.gap = true;
            } else {
                self.namespaces
                    .insert(name.into(), path.trim_matches(['\'', '"']).into());
                if crate::type_only(stmt) {
                    self.imports.type_imports.insert(name.into());
                }
            }
        }
        if matches!(
            n.kind(),
            "import_specifier" | "export_specifier" | "import_clause"
        ) {
            let alias = if n.kind() == "import_clause" {
                n.named_child(0).filter(|x| x.kind() == "identifier")
            } else {
                n.child_by_field_name("alias")
                    .or_else(|| n.child_by_field_name("name"))
            };
            if let Some(id) = alias
                && n.kind() == "export_specifier"
                && (crate::type_only(n)
                    || n.parent()
                        .and_then(|p| p.parent())
                        .is_some_and(crate::type_only))
            {
                self.type_exports.insert(body[id.byte_range()].into());
            }
            if let Some(id) = alias
                && !self
                    .aliases
                    .insert((n.kind() == "export_specifier", body[id.byte_range()].into()))
            {
                self.gap = true
            }
        }
        if n.kind() == "export_statement" && n.child(1).is_some_and(|x| x.kind() == "default") {
            if !self.aliases.insert((true, "default".into())) {
                self.gap = true
            }
            if let Some(name) = n
                .child_by_field_name("declaration")
                .and_then(|d| d.child_by_field_name("name"))
            {
                self.imports.exports.insert(
                    "default".into(),
                    (String::new(), body[name.byte_range()].into()),
                );
            }
        }
        if n.kind() == "import_statement"
            || n.kind() == "export_statement" && n.child_by_field_name("declaration").is_none()
        {
            crate::scan(&mut self.imports, n, body, base, self.cancel);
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
            let scope = parent_id.as_deref().unwrap_or(module);
            let sig = signature.as_deref().unwrap_or("");
            // Avoid copying an arbitrarily long ancestor chain into each child.
            // The full signature remains in the declaration. Count compact keys
            // too, so equal fingerprints cannot merge two rows in this document.
            let key = if scope.len() + kind.len() + name.len() + sig.len() + 3 > 4096 {
                compact_key([scope, kind, name, sig])
            } else {
                format!("{scope}/{kind}:{name}:{sig}")
            };
            let count = self.counts.entry(key.clone()).or_default();
            *count += 1;
            let symbol_id = format!("{key}#{count}");
            let range = self.span(full, body)?;
            let selection = self.span(id, body)?;
            let index = self.rows.len();
            if matches!(kind, "function" | "interface")
                && let Some(params) = callable.child_by_field_name("type_parameters")
            {
                let names: Option<Vec<_>> = params
                    .named_children(&mut params.walk())
                    .map(|p| {
                        let name = p.child_by_field_name("name")?;
                        (name.byte_range() == p.byte_range())
                            .then(|| body[name.byte_range()].to_owned())
                    })
                    .collect();
                // Presence matters: a rejected parameter list must still
                // shadow imports with the same spelling.
                self.generics.insert(
                    index,
                    names
                        .filter(|names| {
                            names
                                .iter()
                                .collect::<std::collections::BTreeSet<_>>()
                                .len()
                                == names.len()
                        })
                        .unwrap_or_default(),
                );
            }
            if kind == "property"
                && let Some(ty) = annotation(n, body, "type")
            {
                if n.children(&mut n.walk()).any(|v| v.kind() == "?") {
                    self.optional_fields.push(index);
                }
                self.field_types.insert(index, ty);
            }
            if kind == "variable"
                && id.kind() == "object_pattern"
                && base > 0
                && let Some(binding) = ref_binding(n, id, body)
                && self.setup_factories.contains(&binding.source)
            {
                self.refs.push(binding);
            }
            if kind == "variable"
                && parent.is_none()
                && n.parent()
                    .and_then(|p| p.parent())
                    .is_some_and(|p| p.kind() == "program")
            {
                if let Some(ty) = annotation(n, body, "type") {
                    self.bindings.insert(index, (ty, false));
                } else if let Some(f) = n
                    .child_by_field_name("value")
                    .filter(|v| v.kind() == "call_expression")
                    .and_then(|v| v.child_by_field_name("function"))
                    .filter(|v| v.kind() == "identifier")
                {
                    if base > 0
                        && n.parent()
                            .and_then(|stmt| stmt.child(0))
                            .is_some_and(|k| k.kind() == "const")
                        && f.parent()
                            .and_then(|call| call.child_by_field_name("arguments"))
                            .is_some_and(|args| args.named_child_count() == 1)
                    {
                        self.setup_factories.insert(name.into());
                    }
                    if let Some(args) = f
                        .parent()
                        .and_then(|call| call.child_by_field_name("type_arguments"))
                    {
                        let names: Option<Vec<_>> = args
                            .named_children(&mut args.walk())
                            .map(|arg| {
                                (arg.kind() == "type_identifier")
                                    .then(|| body[arg.byte_range()].to_owned())
                            })
                            .collect();
                        self.generics.insert(index, names.unwrap_or_default());
                    }
                    self.bindings
                        .insert(index, (body[f.byte_range()].into(), true));
                }
            }
            if full.kind() == "export_statement"
                && !full.child(1).is_some_and(|x| x.kind() == "default")
            {
                self.exported.push(index)
            }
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
                            if let Some(base_name) = heritage_name(ty, body) {
                                self.heritage.push((index, base_name, implements));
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
            // Only required, plain identifiers may be renamed. Keep the full
            // signature for identity and for every other parameter shape.
            if (kind == "method"
                || (self.check_literals
                    && n.kind() == "function_declaration"
                    && full.parent().is_some_and(|p| p.kind() == "program")))
                && n.child_by_field_name("type_parameters").is_none()
                && params.is_some_and(|list| {
                    list.named_children(&mut list.walk()).all(|p| {
                        p.kind() == "required_parameter"
                            && p.child_by_field_name("value").is_none()
                            && p.child_by_field_name("pattern").is_some_and(|id| {
                                id.kind() == "identifier" && &body[id.byte_range()] != "this"
                            })
                    })
                })
            {
                self.plain_parameters.push(index);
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
        // for-in/of var bindings have a left field, not a variable_declarator.
        let loop_start = self.loop_bindings.len();
        if n.kind() == "for_in_statement"
            && parent.is_some()
            && n.child_by_field_name("kind")
                .is_some_and(|k| k.kind() == "var")
            && let Some(left) = n.child_by_field_name("left")
        {
            self.loop_bindings.push(left.byte_range());
        }
        Ok(VisitFrame { owner, loop_start })
    }
}

// Count identifier runs and punctuation without allocating a token stream.
// Windows x64 private deltas through projection: 127.77 MB / 429000 units
// (largeOrders), 108.16 MB / 525085 (ECharts), 331.16 MB / 1726107
// (Mermaid). Round the largest measured ratio up to 304 B. This is an
// admission estimate, not a process memory bound or a file size limit.
fn syntax_estimate(body: &str, c: &Cancellation) -> std::result::Result<usize, Status> {
    let mut units = 0usize;
    let mut word = false;
    for chunk in body.as_bytes().chunks(4096) {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        for &b in chunk {
            let next = b.is_ascii_alphanumeric() || !b.is_ascii() || matches!(b, b'_' | b'$');
            units += usize::from(!(b.is_ascii_whitespace() || word && next));
            word = next;
        }
    }
    Ok(units.saturating_mul(304))
}

type Charge<'b> = dyn FnMut(usize, bool) -> Result<Option<Lease>> + 'b;

fn admitted_tree(
    parser: &mut Parser,
    body: &str,
    c: &Cancellation,
    counter: Option<&std::sync::atomic::AtomicUsize>,
    charge: &mut Charge<'_>,
    mut visit: impl FnMut(&tree_sitter::Tree) -> std::result::Result<(), Status>,
) -> std::result::Result<(), Status> {
    use super::shared_web::Binding;
    let estimate = syntax_estimate(body, c)?.max(1);
    let initial = charge(estimate, true).map_err(Binding::fact_error)?;
    if c.cancelled() {
        return Err(Status::Cancelled);
    }
    if let Some(counter) = counter {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    let tree = parser.parse(body, None).ok_or(Status::Error)?;
    let nodes = tree.root_node().descendant_count();
    // Actual node count corrects sparse token estimates before projection.
    let extra = nodes.saturating_mul(192).saturating_sub(estimate);
    let adjustment = if extra > 0 {
        charge(extra, true).map_err(Binding::fact_error)?
    } else {
        None
    };
    visit(&tree)?;
    drop(tree);
    drop((initial, adjustment));
    let per_node =
        std::mem::size_of::<super::format::Hint>() + std::mem::size_of::<Declaration>() / 2;
    charge(nodes.saturating_mul(per_node), false).map_err(Binding::fact_error)?;
    Ok(())
}

pub(super) fn parse<'a>(
    uri: &str,
    text: &str,
    c: &'a Cancellation,
    workspace: &str,
    mut shared: Option<(&mut crate::File, &std::sync::atomic::AtomicUsize)>,
    reserve: &mut Charge<'_>,
) -> std::result::Result<View<'a>, Status> {
    let mut view = View {
        type_exports: Default::default(),
        aliases: Default::default(),
        imports: crate::File::default(),
        namespaces: BTreeMap::new(),
        exported: vec![],
        heritage: vec![],
        excluded: vec![],
        overrides: vec![],
        plain_parameters: vec![],
        arguments: Default::default(),
        calls: vec![],
        scripts: vec![],
        literals: vec![],
        trailing_access: None,
        auto_vue: Default::default(),
        refs: vec![],
        setup_factories: Default::default(),
        bindings: Default::default(),
        generics: Default::default(),
        field_types: Default::default(),
        accesses: vec![],
        projections: Default::default(),
        optional_fields: vec![],
        parameter_accesses: vec![],
        syntax: vec![],
        redundant: vec![],
        mismatches: Vec::new(),
        loop_bindings: Vec::new(),
        check_literals: false,
        script_origin: None,
        format: vec![],

        rows: vec![],
        gap: false,
        counts: BTreeMap::new(),
        cancel: Some(c),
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
    let module = format!("web:{workspace}:{uri}");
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
            static LANG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                regex::Regex::new(r#"(?:^|\s)lang\s*=\s*(?:"tsx?"|'tsx?'|tsx?)(?:\s|$)"#).unwrap()
            });
            let typed = LANG.is_match(attrs);
            blocks.push((text.len() - tail.len(), body, typed));
            rest = next;
        }
    } else if matches!(uri.rsplit('.').next(), Some("ts" | "js" | "tsx" | "jsx")) {
        blocks.push((0, text, uri.ends_with(".ts") || uri.ends_with(".tsx")))
    } else {
        return Err(Status::Unsupported);
    }
    let mut syntax_gap = false;
    for (base, body, typed) in blocks {
        view.scripts.push((base, base + body.len()));
        view.script_origin = Some(position(text, base).map_err(|_| Status::Error)?);
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let counter = shared.as_ref().map(|(_, counter)| *counter);
        admitted_tree(&mut parser, body, c, counter, reserve, |tree| {
            if uri.ends_with("/vite.config.js") {
                view.imports.vite_alias = crate::vite::alias(tree.root_node(), body);
            }
            if let Some((file, _)) = &mut shared {
                file.vite_alias.clone_from(&view.imports.vite_alias);
                file.incomplete |= tree.root_node().has_error();
                crate::scan(file, tree.root_node(), body, base, Some(c));
            }

            syntax_gap |= tree.root_node().has_error();
            view.check_literals = typed
                && !tree.root_node().has_error()
                && !tree
                    .root_node()
                    .named_children(&mut tree.root_node().walk())
                    .take_while(|node| node.kind() == "comment")
                    .any(|node| body[node.byte_range()].contains("@ts-nocheck"));
            view.visit(tree.root_node(), body, base, &module, shared.is_none())?;
            view.arguments
                .retain_imports(tree.root_node(), body, &view.imports);
            if tree.root_node().has_error()
                && !view.gap
                && let Some(tail) = tree
                    .root_node()
                    .named_children(&mut tree.root_node().walk())
                    .last()
                && tail.is_error()
                && body[tail.end_byte()..].trim().is_empty()
                && let Some(obj) = body[tail.byte_range()].strip_suffix('.')
                && !obj.is_empty()
                && obj
                    .chars()
                    .all(|x| x.is_alphanumeric() || matches!(x, '_' | '$'))
            {
                let end = base + tail.end_byte();
                view.accesses.push((end, end, obj.into()));
                view.trailing_access = Some(end);
            }
            Ok(())
        })?;
    }
    if uri.ends_with(".vue") && text.contains("<script setup") {
        super::template::members(text, c, &mut view.accesses)?;
    }
    if uri.ends_with(".vue")
        && let Some((file, counter)) = shared
    {
        let mut result = Ok(());
        crate::scan_template(text, |base, expr| {
            if result.is_ok() {
                result = admitted_tree(&mut parser, expr, c, Some(counter), reserve, |tree| {
                    file.incomplete |= tree.root_node().has_error();
                    crate::scan(file, tree.root_node(), expr, base, Some(c));
                    Ok(())
                });
            }
        });
        result?;
    }
    if c.cancelled() {
        return Err(Status::Cancelled);
    }
    if view.gap || view.syntax.len() != 1 {
        view.trailing_access = None;
    }
    view.gap |= syntax_gap;
    Ok(view)
}
impl WebProvider {
    pub(super) fn window<T>(
        &self,
        h: &Handle,
        q: &HostedQuery,
        c: &Cancellation,
        scope: Search,
        build: impl FnOnce(
            View,
            &BTreeMap<String, (Document, View)>,
            &crate::Project,
            &std::collections::BTreeSet<String>,
        ) -> (Vec<T>, Option<String>),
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
        let mut budget = cap;
        let _source = super::source_lease(h, snap.text.len(), &mut budget)?;
        let mut extra = Vec::new();
        // Reuse the existing reservation without keeping both parsed views alive.
        let cached = self.cache.lock().unwrap().snapshot.take();
        // A local view needs only source bytes plus the actual syntax leases.
        // Drop a larger cached slice first so we never charge both.
        let _lease = match cached.filter(|_| !matches!(scope, Search::Local)) {
            Some((_, _, lease)) => lease,
            None => h
                .reserve(if !matches!(scope, Search::Local) {
                    cap
                } else {
                    cap - budget
                })
                .map_err(|_| Status::BudgetExceeded)?,
        };
        let text = &*snap.text;
        let mut project = crate::Project::at(root.clone());

        let mut live = Vec::new();
        let load = |key: &str, source: Arc<str>, leases: &mut Vec<Lease>| match &self.shared {
            Some(b) => b
                .view(
                    h,
                    &s.session_id,
                    (key, &source),
                    c,
                    leases,
                    key == uri && matches!(scope, Search::Imports { .. }),
                )
                .map(|mut view| {
                    view.cancel = Some(c);
                    view
                }),
            None => parse(
                key,
                &source,
                c,
                &s.workspace_id,
                None,
                &mut |bytes, temporary| {
                    let lease = h.reserve(bytes)?;
                    if temporary {
                        return Ok(Some(lease));
                    }
                    leases.push(lease);
                    Ok(None)
                },
            ),
        };
        let mut view = load(uri, snap.text.clone(), &mut live)?;
        let mut others = BTreeMap::new();
        let mut snapshots = BTreeMap::new();
        let mut available =
            std::collections::BTreeSet::from([project.relative(uri).ok_or(Status::Error)?]);

        let import_prefix = if let Search::Imports { start, end } = scope {
            Some(&text[start..end])
        } else {
            None
        };
        let diagnostics = matches!(scope, Search::Diagnostics);
        let check_calls =
            diagnostics && !view.gap && view.scripts.len() == 1 && !view.arguments.0.is_empty();
        if !matches!(scope, Search::Local) && (!diagnostics || check_calls) {
            let (mut files, manifest) =
                super::inventory(h, &s.session_id, s.revision, c, self.require_manifest)?;
            files.sort();
            files.dedup();
            let mut pending = BTreeMap::new();

            let is_package = |key: &str| {
                matches!(scope, Search::Members { .. })
                    && (key == "package.json"
                        || key.ends_with("/package.json")
                        || key == "pnpm-workspace.yaml")
            };
            for other in files {
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                if other == *uri {
                    continue;
                }
                let Some(key) = project.relative(&other) else {
                    continue;
                };
                if key.split('/').any(|part| part == "node_modules") || other.contains(['?', '#']) {
                    continue;
                }
                if import_prefix.is_some()
                    && (key == "package.json" || key.ends_with("/package.json"))
                {
                    available.insert(key);
                    continue;
                }
                if !is_package(&key)
                    && key != "tsconfig.json"
                    && !key.ends_with("/tsconfig.json")
                    && !matches!(
                        key.rsplit('.').next(),
                        Some("ts" | "tsx" | "js" | "jsx" | "vue")
                    )
                {
                    continue;
                }
                if !available.insert(key.clone()) {
                    return Err(Status::Error);
                }
                pending.insert(key, other);
            }
            // Resolve forward dependencies first. A later importer may still need
            // a barrel already visited during reverse discovery.
            let mut reverse = pending
                .keys()
                .cloned()
                .collect::<std::collections::VecDeque<_>>();
            let mut queue = std::collections::VecDeque::new();
            if let Some(owner) = project.alias_owner(
                &project.relative(uri).ok_or(Status::Error)?,
                Some(&available),
            ) {
                queue.push_back(owner);
            }
            if matches!(scope, Search::Members { .. }) {
                queue.extend(["package.json".to_owned(), "pnpm-workspace.yaml".to_owned()]);
                queue.extend(
                    pending
                        .keys()
                        .filter(|key| key.ends_with("/package.json"))
                        .cloned(),
                );
            }
            const AUTO: &str = "auto-imports.d.ts";
            let projection = if let Search::Members { at } = scope {
                view.parameter_accesses
                    .iter()
                    .find(|(a, b, ..)| *a <= at && at <= *b)
                    .and_then(|(a, ..)| view.projections.get(a))
            } else {
                None
            };
            let auto = matches!(scope, Search::Members { .. })
                && view.scripts.len() == 1
                && !view.refs.is_empty()
                && pending.contains_key(AUTO);
            if auto {
                queue.push_back(AUTO.into());
            }
            let mut initial = true;
            loop {
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                if initial && queue.is_empty() {
                    initial = false;
                    let current = project.relative(uri).ok_or(Status::Error)?;
                    if import_prefix.is_some() {
                        continue;
                    }
                    if diagnostics {
                        for name in view.arguments.0.keys() {
                            if let Some((spec, _)) = view.imports.imports.get(name) {
                                queue.extend(project.candidates(
                                    &current,
                                    spec,
                                    true,
                                    Some(&available),
                                ));
                            }
                        }
                        continue;
                    }
                    if let Search::Call { at, hover } = scope {
                        if let Some((a, b, ..)) = view.call_at(at, hover)
                            && let Some(name) = text.get(*a..*b)
                            && let Some((spec, _)) = view.imports.imports.get(name)
                        {
                            queue.extend(project.candidates(
                                &current,
                                spec,
                                true,
                                Some(&available),
                            ));
                        }
                        continue;
                    }
                    if !view.auto_vue.is_empty() {
                        queue.extend(project.candidates(&current, "vue", true, Some(&available)));
                    }
                    for spec in view
                        .imports
                        .imports
                        .values()
                        .map(|(spec, _)| spec)
                        .chain(view.namespaces.values())
                    {
                        queue.extend(project.candidates(&current, spec, true, Some(&available)));
                    }
                }
                let required = !queue.is_empty();
                if !required && import_prefix.is_none() && !matches!(scope, Search::Relations) {
                    break;
                }
                let Some(key) = queue.pop_front().or_else(|| reverse.pop_front()) else {
                    break;
                };
                let Some(other) = pending.get(&key).cloned() else {
                    continue;
                };
                if let Some(dir) = key.strip_suffix("/package.json")
                    && !project.workspace_dir(dir)
                {
                    continue;
                }
                if import_prefix.is_some()
                    && key.rsplit('/').next() != Some("tsconfig.json")
                    && (!matches!(key.rsplit('.').next(), Some("ts" | "tsx" | "js" | "jsx"))
                        || key.ends_with(".d.ts")
                        || !imports::same_project(
                            &project,
                            &project.relative(uri).ok_or(Status::Error)?,
                            &key,
                            &available,
                        ))
                {
                    continue;
                }
                let Ok(data) = h.read(&s.session_id, &other) else {
                    if import_prefix.is_some() {
                        return Err(Status::Stale);
                    }
                    if manifest
                        || is_package(&key)
                        || matches!(
                            key.rsplit('/').next(),
                            Some("vite.config.js" | "tsconfig.json")
                        )
                    {
                        return Err(Status::Stale);
                    }
                    continue;
                };
                if data.revision != s.revision {
                    return Err(Status::Stale);
                }
                // Both supported heritage clauses require literal keywords.
                // This filter never applies to a referenced module or config.
                if !required
                    && match import_prefix {
                        Some(prefix) => {
                            !data.text.contains("export") || !data.text.contains(prefix)
                        }
                        None => !data.text.contains("extends") && !data.text.contains("implements"),
                    }
                {
                    continue;
                }
                // A re-export or reverse importer may belong to another project.
                // Resolve its config once, before following its own alias edges.
                if (data.text.contains("import") || data.text.contains("export"))
                    && let Some(owner) = project.alias_owner(&key, Some(&available))
                    && owner != key
                    && pending.contains_key(&owner)
                {
                    if required {
                        queue.push_front(key);
                    } else {
                        reverse.push_front(key);
                    }
                    queue.push_front(owner);
                    continue;
                }
                pending.remove(&key);
                let before = budget;
                let additional = super::source_lease(h, data.text.len(), &mut budget)?;
                if auto && key == AUTO {
                    view.auto_vue = auto_imports(&data.text).unwrap_or_default();
                } else if key.rsplit('/').next() == Some("tsconfig.json") || is_package(&key) {
                    project.put(&key, &data.text)
                } else {
                    let retained = live.len();
                    let parsed = load(&other, data.text.clone(), &mut live)?;
                    if key.rsplit('/').next() == Some("vite.config.js")
                        && parsed.imports.vite_alias.is_some()
                    {
                        project.files.insert(
                            key.clone(),
                            Arc::new(crate::File {
                                vite_alias: parsed.imports.vite_alias.clone(),
                                ..Default::default()
                            }),
                        );
                    }
                    if !required && import_prefix.is_none() && parsed.heritage.is_empty() {
                        pending.insert(key, other);
                        live.truncate(retained);
                        budget = before;
                        continue;
                    }
                    if matches!(scope, Search::Members { .. }) {
                        // Follow only selected fields.
                        if !view.refs.is_empty() || projection.is_some() {
                            for (idx, name) in &parsed.field_types {
                                let field = &parsed.rows[*idx].name;
                                if (projection == Some(field)
                                    || view
                                        .refs
                                        .iter()
                                        .any(|r| r.names.iter().any(|(key, _)| key == field)))
                                    && let Some((spec, _)) = parsed.imports.imports.get(name)
                                {
                                    queue.extend(project.candidates(
                                        &key,
                                        spec,
                                        true,
                                        Some(&available),
                                    ));
                                }
                            }
                        }
                        for row in &parsed.rows {
                            if row.parent_id.is_none()
                                && row.kind == "function"
                                && let Some(name) = &row.return_type
                                && let Some((spec, _)) = parsed.imports.imports.get(name)
                            {
                                queue.extend(project.candidates(
                                    &key,
                                    spec,
                                    true,
                                    Some(&available),
                                ));
                            }
                        }
                    }
                    for (_, reference, _) in &parsed.heritage {
                        let spec = if let Some((ns, _)) = reference.split_once('.') {
                            parsed.namespaces.get(ns)
                        } else {
                            parsed.imports.imports.get(reference).map(|(spec, _)| spec)
                        };
                        if let Some(spec) = spec {
                            queue.extend(project.candidates(&key, spec, true, Some(&available)));
                        }
                    }
                    for spec in parsed
                        .imports
                        .exports
                        .values()
                        .map(|(spec, _)| spec)
                        .chain(&parsed.imports.stars)
                        .chain(
                            parsed
                                .imports
                                .exports
                                .values()
                                .filter(|(src, _)| src.is_empty())
                                .filter_map(|(_, id)| {
                                    parsed.imports.imports.get(id).map(|(spec, _)| spec)
                                }),
                        )
                        .filter(|s| !s.is_empty())
                    {
                        queue.extend(project.candidates(&key, spec, true, Some(&available)));
                    }
                    others.insert(
                        key.clone(),
                        (
                            Document {
                                uri: other.clone(),
                                version: data.version,
                            },
                            parsed,
                        ),
                    );
                }
                extra.extend(additional);
                snapshots.insert(
                    key,
                    (
                        Document {
                            uri: other,
                            version: data.version,
                        },
                        data.text,
                    ),
                );
            }
        }
        let stamp = self.cursor_key.hash_one(
            snapshots
                .iter()
                .map(|(k, (d, t))| (k, d.version, t))
                .collect::<Vec<_>>(),
        );
        let token =
            self.cursor_key
                .hash_one((generation, format!("{s:?}"), text, stamp, &available));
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
        if check_calls {
            view.check_arguments(&s.document, &others, &project, &available, c)?;
        }
        let (items, partial_reason) = build(view, &others, &project, &available);
        for (d, t) in snapshots.values() {
            if c.cancelled() {
                return Err(Status::Cancelled);
            }
            let now = h.read(&s.session_id, &d.uri).map_err(|_| Status::Stale)?;
            if now.version != d.version || now.text != *t || now.revision != s.revision {
                return Err(Status::Stale);
            }
        }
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
        if name.contains('.') || v.imports.imports.contains_key(name) {
            continue;
        }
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
        self.window(h, q, c, Search::Relations, |v, others, p, available| {
            cross(v, others, p, q, available)
        })
    }
    fn structure(
        &self,
        h: &Handle,
        q: &HostedQuery,
        c: &Cancellation,
    ) -> HostedResult<Declaration> {
        self.window(h, q, c, Search::Local, |v, _, _, _| {
            (
                v.rows.into_iter().filter(|d| visible(d.range, q)).collect(),
                v.gap.then(|| "syntax or traversal limit".into()),
            )
        })
    }
}
fn cross<'a>(
    view: View<'a>,
    others: &BTreeMap<String, (Document, View<'a>)>,
    project: &crate::Project,
    q: &HostedQuery,
    available: &std::collections::BTreeSet<String>,
) -> (Vec<Relation>, Option<String>) {
    let doc = &q.scope().document;
    let path = project.relative(&doc.uri).unwrap();
    let mut modules: BTreeMap<_, _> = others
        .iter()
        .map(|(k, (d, v))| (k.as_str(), (d, v)))
        .collect();
    modules.insert(&path, (doc, &view));

    let mut result = vec![];
    for (key, (d, v)) in &modules {
        if v.gap {
            continue;
        }
        for (i, reference, implements) in &v.heritage {
            let (name, spec, id) = if let Some((namespace, member)) = reference.split_once('.') {
                let Some(spec) = v.namespaces.get(namespace) else {
                    continue;
                };
                (namespace, spec, member)
            } else {
                let Some((spec, id)) = v.imports.imports.get(reference) else {
                    continue;
                };
                (reference.as_str(), spec, id.as_str())
            };
            if v.excluded.contains(i)
                || v.rows
                    .iter()
                    .any(|r| r.parent_id.is_none() && r.name == name)
            {
                continue;
            }
            let Some((td, t, b)) =
                resolve_export(project, &modules, available, key, spec, id, *implements)
            else {
                continue;
            };
            if *d == td || (*d != doc && td != doc) {
                continue;
            }
            let a = &v.rows[*i];
            let endpoint = |document: &Document, r: &Declaration| Endpoint {
                document: document.clone(),
                symbol_id: r.symbol_id.clone(),
                selection: r.selection,
            };
            let mut pair = |src: &Declaration, dst: &Declaration, forward, reverse| {
                let (source, target, kind) = if *d == doc {
                    (endpoint(d, src), endpoint(td, dst), forward)
                } else {
                    (endpoint(td, dst), endpoint(d, src), reverse)
                };
                if visible(source.selection, q) {
                    result.push(Relation {
                        source,
                        target,
                        kind,
                        confidence: Confidence::Exact,
                    })
                }
            };
            if *implements && b.kind == "interface" {
                pair(a, b, RelationKind::Implements, RelationKind::ImplementedBy)
            }
            if !implements && b.kind == "class" && !v.imports.type_imports.contains(name) {
                for index in &v.overrides {
                    let method = &v.rows[*index];
                    if method.parent_id.as_ref() != Some(&a.symbol_id) || v.excluded.contains(index)
                    {
                        continue;
                    }
                    let Some((base_idx, base)) = unique_method(t, b, &method.name) else {
                        continue;
                    };
                    if unique_method(v, a, &method.name).is_some()
                        && (method.signature == base.signature
                            || (v.plain_parameters.binary_search(index).is_ok()
                                && t.plain_parameters.binary_search(&base_idx).is_ok()
                                && method.parameter_types == base.parameter_types
                                && method.return_type == base.return_type))
                        && method.signature.is_some()
                        && method.return_type.as_deref().is_some_and(primitive)
                        && method.parameter_types.as_ref().is_some_and(|ps| {
                            ps.iter().all(|p| p.as_deref().is_some_and(primitive))
                        })
                    {
                        pair(
                            method,
                            base,
                            RelationKind::Override,
                            RelationKind::OverriddenBy,
                        )
                    }
                }
            }
        }
    }
    let (mut local, _) = edges(view, q);
    local.extend(result);
    (
        local,
        Some("Only explicit bindings in the bounded module set are covered".into()),
    )
}

type Modules<'a, 'b> = BTreeMap<&'a str, (&'a Document, &'a View<'b>)>;
type Origin<'a, 'b> = (&'a Document, &'a View<'b>, &'a Declaration);

enum ExportStep<'a> {
    Local(&'a Declaration),
    Forward(&'a str, &'a str),
    Stars(&'a [String]),
}

fn export_step<'a>(
    v: &'a View<'_>,
    id: &str,
    type_ok: bool,
) -> std::result::Result<ExportStep<'a>, ()> {
    if v.gap || (!type_ok && v.type_exports.contains(id)) {
        return Err(());
    }
    let export = v.imports.exports.get(id);
    if export.is_some() && v.exported.iter().any(|i| v.rows[*i].name == id) {
        return Err(());
    }
    let mut name = id;
    if let Some((src, target)) = export {
        if !src.is_empty() {
            return Ok(ExportStep::Forward(src, target));
        }
        name = target;
    }
    let mut matches = v
        .rows
        .iter()
        .enumerate()
        .filter(|(_, d)| d.parent_id.is_none() && d.name == name);
    if let Some((i, d)) = matches.next() {
        if matches.next().is_some()
            || v.excluded.contains(&i)
            || v.imports.imports.contains_key(name)
            || v.namespaces.contains_key(name)
            || (export.is_none() && !v.exported.contains(&i))
        {
            return Err(());
        }
        return Ok(ExportStep::Local(d));
    }
    if export.is_some() {
        if !type_ok && v.imports.type_imports.contains(name) {
            return Err(());
        }
        let (src, target) = v.imports.imports.get(name).ok_or(())?;
        return Ok(ExportStep::Forward(src, target));
    }
    if name == "default" {
        return Ok(ExportStep::Stars(&[]));
    }
    Ok(ExportStep::Stars(&v.imports.stars))
}

fn resolve_export<'a, 'b>(
    project: &crate::Project,
    modules: &Modules<'a, 'b>,
    available: &std::collections::BTreeSet<String>,
    source: &str,
    spec: &str,
    id: &str,
    type_ok: bool,
) -> Option<Origin<'a, 'b>> {
    // A completed proof may be shared by multiple star paths. Re-entering
    // an active (module, exported name) instead means a cycle, not absence.
    enum Work<'s> {
        Visit(&'s str, &'s str, &'s str),
        Finish((&'s str, &'s str), usize, bool),
    }
    enum Proof<T> {
        Active,
        Done(Option<T>),
    }
    let mut work = vec![Work::Visit(source, spec, id)];
    let mut proofs = BTreeMap::new();
    let mut results: Vec<Option<Origin<'a, 'b>>> = Vec::new();
    while let Some(task) = work.pop() {
        match task {
            Work::Visit(from, request, name) => {
                let targets = project.candidates(from, request, true, Some(available));
                let [target] = targets.as_slice() else {
                    return None;
                };
                let (&path, &(doc, v)) = modules.get_key_value(target.as_str())?;
                if v.cancel.is_some_and(Cancellation::cancelled) {
                    return None;
                }
                let key = (path, name);
                match proofs.get(&key) {
                    Some(Proof::Active) => return None,
                    Some(Proof::Done(value)) => {
                        results.push(*value);
                        continue;
                    }
                    None => {}
                }
                match export_step(v, name, type_ok).ok()? {
                    ExportStep::Local(d) => {
                        let hit = Some((doc, v, d));
                        proofs.insert(key, Proof::Done(hit));
                        results.push(hit);
                    }
                    ExportStep::Forward(src, target) => {
                        proofs.insert(key, Proof::Active);
                        work.push(Work::Finish(key, results.len(), true));
                        work.push(Work::Visit(path, src, target));
                    }
                    ExportStep::Stars(stars) => {
                        proofs.insert(key, Proof::Active);
                        work.push(Work::Finish(key, results.len(), false));
                        work.extend(stars.iter().rev().map(|src| Work::Visit(path, src, name)));
                    }
                }
            }
            Work::Finish(key, start, required) => {
                let mut origin: Option<Origin<'a, 'b>> = None;
                for hit in results.drain(start..).flatten() {
                    if let Some(prior) = origin
                        && (prior.0 != hit.0 || prior.2.symbol_id != hit.2.symbol_id)
                    {
                        return None;
                    }
                    origin = Some(hit);
                }
                if required && origin.is_none() {
                    return None;
                }
                proofs.insert(key, Proof::Done(origin));
                results.push(origin);
            }
        }
    }
    results.pop().flatten()
}

fn primitive(s: &str) -> bool {
    matches!(
        s,
        "number" | "string" | "boolean" | "void" | "bigint" | "symbol" | "never"
    )
}
fn unique_method<'a>(
    v: &'a View,
    class: &Declaration,
    name: &str,
) -> Option<(usize, &'a Declaration)> {
    let mut iter = v
        .rows
        .iter()
        .enumerate()
        .filter(|(_, d)| d.parent_id.as_ref() == Some(&class.symbol_id) && d.name == name);
    let (i, d) = iter.next()?;
    (iter.next().is_none() && d.kind == "method" && !v.excluded.contains(&i)).then_some((i, d))
}
// Core declarations have no wire representation. Keep this codec private to Web.
mod rows {
    use hyper_lsp_core::{Range, hosted::Declaration};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(remote = "Declaration")]
    struct Row {
        symbol_id: String,
        parent_id: Option<String>,
        name: String,
        kind: String,
        range: Range,
        selection: Range,
        signature: Option<String>,
        parameter_types: Option<Vec<Option<String>>>,
        return_type: Option<String>,
    }
    #[derive(Serialize)]
    struct Ref<'a>(#[serde(with = "Row")] &'a Declaration);
    #[derive(Deserialize)]
    struct Owned(#[serde(with = "Row")] Declaration);
    pub fn serialize<S: Serializer>(rows: &[Declaration], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(rows.iter().map(Ref))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Declaration>, D::Error> {
        Ok(Vec::<Owned>::deserialize(d)?
            .into_iter()
            .map(|r| r.0)
            .collect())
    }
}

pub(super) enum Search {
    Imports { start: usize, end: usize },
    Local,
    Diagnostics,
    Members { at: usize },
    Relations,
    Call { at: usize, hover: bool },
}
impl View<'_> {
    pub(super) fn imported_call_at(&self, name: &str, start: usize, end: usize) -> bool {
        !self.gap
            && self.imports.imports.contains_key(name)
            && !self.imports.type_imports.contains(name)
            && self
                .call_at(start, true)
                .is_some_and(|(a, b, ..)| (*a, *b) == (start, end))
    }
    pub(super) fn call_at(&self, at: usize, hover: bool) -> Option<&CallSite> {
        self.calls.iter().rev().find(|(a, b, l, r, _)| {
            if hover {
                *a <= at && at < *b
            } else {
                *l < at && at < *r
            }
        })
    }
}

pub(super) fn callable<'a, 'b>(
    name: &str,
    doc: &'a Document,
    view: &'a View<'b>,
    others: &'a BTreeMap<String, (Document, View<'b>)>,
    project: &crate::Project,
    available: &std::collections::BTreeSet<String>,
) -> Option<(&'a Document, &'a Declaration)> {
    if view.gap || view.imports.type_imports.contains(name) || view.namespaces.contains_key(name) {
        return None;
    }
    let mut local = view
        .rows
        .iter()
        .filter(|d| d.parent_id.is_none() && d.name == name);
    if let Some(row) = local.next() {
        return (local.next().is_none() && !view.imports.imports.contains_key(name))
            .then_some((doc, row));
    }
    let (spec, id) = view.imports.imports.get(name)?;
    let modules = others
        .iter()
        .map(|(key, (d, v))| (key.as_str(), (d, v)))
        .collect();
    let path = project.relative(&doc.uri)?;
    let (target, _, decl) = resolve_export(project, &modules, available, &path, spec, id, false)?;
    Some((target, decl))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RefBinding {
    callee: String,
    source: String,
    names: Vec<(String, String)>,
}

fn ref_binding(n: Node, id: Node, body: &str) -> Option<RefBinding> {
    let stmt = n.parent()?;
    if stmt.parent()?.kind() != "program" || stmt.child(0)?.kind() != "const" {
        return None;
    }
    let call = n.child_by_field_name("value")?;
    let callee = call.child_by_field_name("function")?;
    let args = call.child_by_field_name("arguments")?;
    let source = args.named_child(0)?;
    if call.kind() != "call_expression"
        || callee.kind() != "identifier"
        || args.named_child_count() != 1
        || source.kind() != "identifier"
        || call.child_by_field_name("type_arguments").is_some()
    {
        return None;
    }
    let mut names = vec![];
    for item in id.named_children(&mut id.walk()) {
        let (key, local) = match item.kind() {
            "shorthand_property_identifier_pattern" => (item, item),
            "pair_pattern" => {
                let k = item.child_by_field_name("key")?;
                let v = item.child_by_field_name("value")?;
                if k.kind() != "property_identifier" || v.kind() != "identifier" {
                    return None;
                }
                (k, v)
            }
            _ => return None,
        };
        names.push((
            body[key.byte_range()].into(),
            body[local.byte_range()].into(),
        ));
    }
    Some(RefBinding {
        callee: body[callee.byte_range()].into(),
        source: body[source.byte_range()].into(),
        names,
    })
}

// Accept only a complete generated module with a single global block.
// Never mine substrings from comments, arbitrary ambient modules or config JS.
fn auto_imports(text: &str) -> Option<BTreeMap<String, String>> {
    static ENTRY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r#"^const\s+([A-Za-z_$][\w$]*)\s*:\s*typeof\s+import\(\s*(?:'vue'|"vue")\s*\)\s*\[\s*(?:'(\w+)'|"(\w+)")\s*\]\s*;?$"#
    ).unwrap()
    });
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"));
    if !matches!(lines.next()?, "export {}" | "export {};") || lines.next()? != "declare global {" {
        return None;
    }
    let mut names = BTreeMap::new();
    while let Some(line) = lines.next() {
        if line == "}" {
            return lines.next().is_none().then_some(names);
        }
        let caps = ENTRY.captures(line)?;
        let name = caps.get(2).or_else(|| caps.get(3))?.as_str();
        if names.insert(caps[1].to_owned(), name.to_owned()).is_some() {
            return None;
        }
    }
    None
}

fn plain_interface<'a, 'b>(
    source: &'a Document,
    owner: &'a View<'b>,
    name: &str,
    project: &crate::Project,
    modules: &Modules<'a, 'b>,
    available: &std::collections::BTreeSet<String>,
) -> Option<Origin<'a, 'b>> {
    if owner.namespaces.contains_key(name) {
        return None;
    }
    let origin = if let Some((spec, id)) = owner.imports.imports.get(name) {
        if owner
            .rows
            .iter()
            .any(|r| r.parent_id.is_none() && r.name == name)
        {
            return None;
        }
        resolve_export(
            project,
            modules,
            available,
            &project.relative(&source.uri)?,
            spec,
            id,
            true,
        )?
    } else {
        (source, owner, unique_root(owner, name)?)
    };
    let (_, target, decl) = origin;
    let index = target.rows.iter().position(|r| std::ptr::eq(r, decl))?;
    (decl.kind == "interface" && !target.generics.contains_key(&index)).then_some(origin)
}

fn field_type<'a>(
    owner: &'a View,
    ty: &Declaration,
    field: &str,
    required: bool,
) -> Option<&'a str> {
    let mut fields = owner
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.parent_id.as_ref() == Some(&ty.symbol_id) && r.name == field);
    let (idx, _) = fields.next()?;
    if fields.next().is_some() || (required && owner.optional_fields.binary_search(&idx).is_ok()) {
        return None;
    }
    owner.field_types.get(&idx).map(String::as_str)
}

fn vue_ref_type<'a, 'b>(
    obj: &str,
    doc: &'a Document,
    view: &'a View<'b>,
    others: &'a BTreeMap<String, (Document, View<'b>)>,
    project: &crate::Project,
    available: &std::collections::BTreeSet<String>,
) -> Option<(&'a View<'b>, &'a Declaration)> {
    let mut matches = view
        .refs
        .iter()
        .flat_map(|r| r.names.iter().map(move |pair| (r, pair)))
        .filter(|(_, (_, local))| local == obj);
    let (binding, (field, _)) = matches.next()?;
    if matches.next().is_some()
        || view.imports.imports.contains_key(obj)
        || view
            .rows
            .iter()
            .any(|r| r.parent_id.is_none() && r.name == obj)
    {
        return None;
    }
    let data = unique_root(view, &binding.source)?;
    let idx = view
        .rows
        .iter()
        .position(|r| r.symbol_id == data.symbol_id)?;
    let (make, true) = view.bindings.get(&idx)? else {
        return None;
    };
    let [state] = view.generics.get(&idx)?.as_slice() else {
        return None;
    };
    // A paths override may point at unrelated helpers even inside a package.
    if project
        .alias_owner(&project.relative(&doc.uri)?, Some(available))
        .and_then(|key| project.configs.get(&key))
        .is_some_and(|config| !matches!(crate::config::mapping(config, "vue"), Ok(None)))
    {
        return None;
    }
    let mut packages = project
        .packages
        .iter()
        .filter(|(dir, p)| project.workspace_dir(dir) && p["name"] == "vue");
    let (dir, _) = packages.next()?;
    if packages.next().is_some() {
        return None;
    }
    let modules = others
        .iter()
        .map(|(key, (d, v))| (key.as_str(), (d, v)))
        .collect();
    for (alias, expected) in [(make, "reactive"), (&binding.callee, "toRefs")] {
        let (target, decl) = if let Some((spec, name)) = view.imports.imports.get(alias) {
            if spec != "vue" || name != expected {
                return None;
            }
            callable(alias, doc, view, others, project, available)?
        } else {
            if view.auto_vue.get(alias)? != expected
                || view.namespaces.contains_key(alias)
                || view
                    .rows
                    .iter()
                    .any(|r| r.parent_id.is_none() && r.name == *alias)
            {
                return None;
            }
            let (target, _, decl) = resolve_export(
                project,
                &modules,
                available,
                &project.relative(&doc.uri)?,
                "vue",
                expected,
                false,
            )?;
            (target, decl)
        };
        let path = project.relative(&target.uri)?;
        if !path.starts_with(&format!("{dir}/"))
            || !path.ends_with(".d.ts")
            || decl.kind != "function"
            || decl.name != expected
            || decl
                .parameter_types
                .as_ref()
                .is_none_or(|args| args.len() != 1)
            || decl.return_type.is_none()
        {
            return None;
        }
    }
    let (source, owner, ty) = plain_interface(doc, view, state, project, &modules, available)?;
    let name = field_type(owner, ty, field, false)?;
    let (_, target, result) = plain_interface(source, owner, name, project, &modules, available)?;
    Some((target, result))
}

pub(super) fn members<'a, 'b>(
    at: usize,
    doc: &'a Document,
    view: &'a View<'b>,
    others: &'a BTreeMap<String, (Document, View<'b>)>,
    project: &crate::Project,
    available: &std::collections::BTreeSet<String>,
) -> Option<(&'a View<'b>, &'a Declaration)> {
    if view.gap && view.trailing_access != Some(at) {
        return None;
    }
    if let Some(&(start, _, function, parameter)) = view
        .parameter_accesses
        .iter()
        .find(|(a, b, ..)| *a <= at && at <= *b)
    {
        if view.scripts.len() != 1 || view.gap {
            return None;
        }
        let name = view
            .rows
            .get(function)?
            .parameter_types
            .as_ref()?
            .get(parameter)?
            .as_ref()?;
        let modules = others
            .iter()
            .map(|(key, (d, v))| (key.as_str(), (d, v)))
            .collect();
        let (source, owner, ty) = plain_interface(doc, view, name, project, &modules, available)?;
        if let Some(field) = view.projections.get(&start) {
            let projected = field_type(owner, ty, field, true)?;
            let (_, target, decl) =
                plain_interface(source, owner, projected, project, &modules, available)?;
            return Some((target, decl));
        }
        return Some((owner, ty));
    }
    let (_, _, obj) = view
        .accesses
        .iter()
        .find(|(a, b, _)| *a <= at && at <= *b)?;
    if view.scripts.len() == 1
        && !view.refs.is_empty()
        && !view.scripts.iter().any(|&(a, b)| a <= at && at <= b)
        && let Some(resolved) = vue_ref_type(obj, doc, view, others, project, available)
    {
        return Some(resolved);
    }
    let mut vars = view.rows.iter().enumerate().filter(|(_, d)| d.name == *obj);
    let (idx, _) = vars.next()?;
    if vars.next().is_some() || view.imports.imports.contains_key(obj) {
        return None;
    }
    let (binding, factory) = view.bindings.get(&idx)?;
    let modules: Modules = others
        .iter()
        .map(|(key, (d, v))| (key.as_str(), (d, v)))
        .collect();
    let (source, owner, decl) = if let Some((spec, id)) = view.imports.imports.get(binding) {
        if (*factory && view.imports.type_imports.contains(binding))
            || view.rows.iter().any(|r| r.name == *binding)
        {
            return None;
        }
        resolve_export(
            project,
            &modules,
            available,
            &project.relative(&doc.uri)?,
            spec,
            id,
            !factory,
        )?
    } else {
        (doc, view, unique_root(view, binding)?)
    };
    let (owner, ty) = if *factory {
        if decl.kind != "function" {
            return None;
        }
        let returned = decl.return_type.as_ref()?;
        let index = owner
            .rows
            .iter()
            .position(|d| d.symbol_id == decl.symbol_id)?;
        let (source, owner, name) = if let Some(params) = owner.generics.get(&index) {
            // Resolve the argument in the calling module, not the factory.
            let args = view.generics.get(&idx)?;
            if params.len() != args.len() {
                return None;
            }
            let position = params.iter().position(|p| p == returned)?;
            (doc, view, &args[position])
        } else {
            if view.generics.contains_key(&idx) {
                return None;
            }
            (source, owner, returned)
        };
        if let Some((spec, id)) = owner.imports.imports.get(name) {
            if owner
                .rows
                .iter()
                .any(|r| r.parent_id.is_none() && r.name == *name)
            {
                return None;
            }
            let (_, v, d) = resolve_export(
                project,
                &modules,
                available,
                &project.relative(&source.uri)?,
                spec,
                id,
                true,
            )?;
            (v, d)
        } else {
            (owner, unique_root(owner, name)?)
        }
    } else {
        (owner, decl)
    };
    (ty.kind == "interface").then_some((owner, ty))
}
fn unique_root<'a>(view: &'a View, name: &str) -> Option<&'a Declaration> {
    let mut roots = view
        .rows
        .iter()
        .filter(|r| r.name == name && r.parent_id.is_none());
    let row = roots.next()?;
    (roots.next().is_none() && !view.imports.imports.contains_key(name)).then_some(row)
}
