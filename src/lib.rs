mod adapter;
mod config;
mod http;
mod vite;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::{Node, Parser};
use url::Url;

#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct File {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vite_alias: Option<String>,
    scopes: BTreeMap<usize, std::ops::Range<usize>>,
    router: Vec<(std::ops::Range<usize>, String)>,
    incomplete: bool,
    types: BTreeMap<String, String>,
    implements: Vec<(String, String, usize)>,
    calls: Vec<(String, String, usize, usize, bool)>,
    symbols: Vec<(String, String, usize, bool)>,
    type_imports: BTreeSet<String>,
    imports: BTreeMap<String, (String, String)>,
    exports: BTreeMap<String, (String, String)>,
    stars: Vec<String>,
    words: Vec<(usize, String)>,
}
// Named pre/post-order events, without recursion or collecting all siblings.
// The cursor is rooted at the supplied subtree (also used for imports).
fn named_events(root: Node<'_>) -> impl Iterator<Item = (Node<'_>, bool)> {
    let mut cursor = root.walk();
    let mut entering = true;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let node = cursor.node();
        let event = (node, entering);
        if entering {
            entering = cursor.goto_first_child();
            while entering && !cursor.node().is_named() {
                if !cursor.goto_next_sibling() {
                    cursor.goto_parent();
                    entering = false;
                }
            }
        } else {
            while cursor.goto_next_sibling() {
                if cursor.node().is_named() {
                    entering = true;
                    break;
                }
            }
            if !entering {
                done = !cursor.goto_parent();
            }
        }
        Some(event)
    })
}

fn scan(
    f: &mut File,
    root: Node,
    s: &str,
    base: usize,
    cancel: Option<&hyper_lsp_core::Cancellation>,
) {
    let mut clients = http::Clients::new(root, s, cancel);
    for (n, entering) in named_events(root) {
        if entering {
            if cancel.is_some_and(hyper_lsp_core::Cancellation::cancelled) {
                return;
            }
            if let Some(clients) = &mut clients {
                clients.observe(n, s);
            }
            scan_node(f, n, s, base);
        }
    }
    if let Some(clients) = clients {
        clients.finish(f, s, base, cancel);
    }
}
// Only a direct modifier token makes the declaration type-only. A named
// identifier spelled `type` may instead be a runtime import or export.
fn type_only(node: Node) -> bool {
    node.children(&mut node.walk())
        .any(|child| child.kind() == "type" && !child.is_named())
}

fn record_scope(f: &mut File, n: Node, base: usize) {
    let Some(x) = n.child_by_field_name("name") else {
        return;
    };
    if !n
        .parent()
        .is_some_and(|p| p.kind() == "lexical_declaration")
    {
        return;
    }
    let mut ancestor = n.parent();
    while let Some(scope) = ancestor {
        if matches!(
            scope.kind(),
            "statement_block" | "for_statement" | "for_in_statement"
        ) {
            f.scopes.insert(
                base + x.start_byte(),
                base + scope.start_byte()..base + scope.end_byte(),
            );
            break;
        }
        ancestor = scope.parent();
    }
}

fn scan_node(f: &mut File, n: Node, s: &str, base: usize) {
    let text = |x: Node| &s[x.byte_range()];
    let field = |key| n.child_by_field_name(key);
    match n.kind() {
        "object" => {
            let mut route = None;
            let mut component = None;
            for pair in n.named_children(&mut n.walk()) {
                if let (Some(key), Some(value)) = (
                    pair.child_by_field_name("key"),
                    pair.child_by_field_name("value"),
                ) {
                    match (text(key), value.kind()) {
                        ("path", "string") => route = Some(value.byte_range()),
                        ("component", "identifier") => component = Some(text(value).to_owned()),
                        _ => {}
                    }
                }
            }
            if let (Some(span), Some(id)) = (route, component) {
                f.router.push((base + span.start..base + span.end, id));
            }
        }
        "export_statement"
            if field("source").is_some() && n.child(1).is_some_and(|c| c.kind() == "*") =>
        {
            f.stars.push(
                text(field("source").unwrap())
                    .trim_matches(['\'', '"'])
                    .into(),
            )
        }
        "export_specifier" => {
            if let (Some(name), Some(a)) = (field("name"), n.parent().and_then(|p| p.parent())) {
                let src = a
                    .child_by_field_name("source")
                    .map_or("", text)
                    .trim_matches(['\'', '"']);
                f.exports.insert(
                    text(field("alias").unwrap_or(name)).into(),
                    (src.into(), text(name).into()),
                );
            }
        }
        "export_statement" if n.child(1).is_some_and(|x| x.kind() == "default") => {
            if let Some(id) = field("declaration")
                .and_then(|x| x.child_by_field_name("name"))
                .or(field("value"))
            {
                f.exports
                    .insert("default".into(), (String::new(), text(id).into()));
            }
        }
        "import_clause" => {
            if let Some(id) = n.named_child(0).filter(|x| x.kind() == "identifier")
                && let Some(src) = n.parent().and_then(|a| a.child_by_field_name("source"))
            {
                if n.parent().is_some_and(type_only) {
                    f.type_imports.insert(text(id).into());
                }
                f.imports.insert(
                    text(id).into(),
                    (text(src).trim_matches(['\'', '"']).into(), "default".into()),
                );
            }
        }
        "import_specifier" => {
            let mut a = n;
            while a.kind() != "import_statement" {
                let Some(parent) = a.parent() else { return };
                a = parent;
            }
            if let (Some(src), Some(name)) = (a.child_by_field_name("source"), field("name")) {
                if type_only(a) || type_only(n) {
                    f.type_imports
                        .insert(text(field("alias").unwrap_or(name)).into());
                }
                f.imports.insert(
                    text(field("alias").unwrap_or(name)).into(),
                    (
                        text(src).trim_matches(['\'', '"']).into(),
                        text(name).into(),
                    ),
                );
            }
        }
        "class_declaration"
        | "interface_declaration"
        | "type_alias_declaration"
        | "method_signature"
        | "method_definition"
        | "function_signature"
        | "function_declaration"
        | "variable_declarator" => {
            if let Some(x) = field("name") {
                let (kind, parent) = if n.kind() == "variable_declarator" {
                    ("variable", n.parent().and_then(|a| a.parent()))
                } else {
                    (
                        match n.kind() {
                            "class_declaration" => "class",
                            "interface_declaration" => "interface",
                            "type_alias_declaration" => "type",
                            "method_signature" | "method_definition" => "method",
                            _ => "function",
                        },
                        n.parent(),
                    )
                };
                if let Some(ty) = field("type")
                    .and_then(|t| t.named_child(0))
                    .filter(|t| t.kind() == "type_identifier")
                {
                    f.types.insert(text(x).into(), text(ty).into());
                }
                if kind == "class" {
                    for heritage in n
                        .named_children(&mut n.walk())
                        .filter(|c| c.kind() == "class_heritage")
                    {
                        for clause in heritage
                            .named_children(&mut heritage.walk())
                            .filter(|c| c.kind() == "implements_clause")
                        {
                            for ty in clause
                                .named_children(&mut clause.walk())
                                .filter(|t| t.kind() == "type_identifier")
                            {
                                f.implements.push((
                                    text(ty).into(),
                                    text(x).into(),
                                    base + x.start_byte(),
                                ))
                            }
                        }
                    }
                }
                if n.kind() == "variable_declarator" {
                    record_scope(f, n, base);
                }
                f.symbols.push((
                    text(x).into(),
                    kind.into(),
                    base + x.start_byte(),
                    parent
                        .and_then(|p| {
                            if p.kind() == "ambient_declaration" {
                                p.parent()
                            } else {
                                Some(p)
                            }
                        })
                        .is_some_and(|p| {
                            p.kind() == "export_statement"
                                && !p.child(1).is_some_and(|x| x.kind() == "default")
                        }),
                ));
            }
        }
        "identifier" | "type_identifier" | "property_identifier"
            if !n.parent().is_some_and(|p| {
                p.kind() == "member_expression" && p.child_by_field_name("property") == Some(n)
            }) =>
        {
            f.words.push((base + n.start_byte(), text(n).into()))
        }
        _ => {}
    }
}
#[derive(Clone)]
pub struct Project {
    snapshot: u64,
    packages: BTreeMap<String, Value>,
    patterns: Vec<String>,
    binding: Option<(String, u64)>,
    overlays: BTreeMap<String, BTreeMap<String, (u64, String)>>,
    root: Url,
    files: BTreeMap<String, std::sync::Arc<File>>,
    texts: BTreeMap<String, std::sync::Arc<str>>,
    configs: BTreeMap<String, Value>,
}
impl Default for Project {
    fn default() -> Self {
        Self {
            snapshot: 0,
            packages: BTreeMap::new(),
            patterns: vec![],
            binding: None,
            overlays: BTreeMap::new(),
            root: Url::parse("file:///fixture/").unwrap(),
            files: BTreeMap::new(),
            texts: BTreeMap::new(),
            configs: BTreeMap::new(),
        }
    }
}
impl Project {
    pub fn file_count(&self) -> usize {
        self.files.len()
    }
    pub fn at(root: Url) -> Self {
        Self {
            root,
            ..Self::default()
        }
    }
    fn record_input(&mut self, path: &str, s: &str) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        (path, s).hash(&mut h);
        self.snapshot = self.snapshot.wrapping_add(h.finish());
    }
    pub fn put(&mut self, path: &str, s: &str) {
        self.record_input(path, s);
        if path == "package.json" {
            let meta: Value = serde_json::from_str(s).unwrap_or_default();
            let w = &meta["workspaces"];
            self.patterns = w
                .as_array()
                .or_else(|| w["packages"].as_array())
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect();
            return;
        }
        if path == "pnpm-workspace.yaml" {
            self.patterns = s
                .lines()
                .filter_map(|l| l.trim().strip_prefix("- "))
                .map(|p| p.trim_matches(['\'', '"']).into())
                .collect();
            return;
        }
        if let Some(dir) = path.strip_suffix("/package.json") {
            self.packages
                .insert(dir.into(), serde_json::from_str(s).unwrap_or_default());
            return;
        }
        if path.rsplit('/').next() == Some("tsconfig.json") {
            // Presence, even when malformed, prevents fallback to an ancestor.
            self.configs.insert(path.into(), config::tsconfig(s));
            return;
        }
        let mut f = File::default();
        let mut parser = Parser::new();
        let lang = if path.ends_with("sx") || path.ends_with(".js") {
            tree_sitter_typescript::LANGUAGE_TSX
        } else {
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT
        };
        parser.set_language(&lang.into()).unwrap();
        let mut parse = |base: usize, body: &str| {
            if let Some(tree) = parser.parse(body, None) {
                if path.rsplit('/').next() == Some("vite.config.js") {
                    f.vite_alias = vite::alias(tree.root_node(), body);
                }
                f.incomplete |= tree.root_node().has_error();
                scan(&mut f, tree.root_node(), body, base, None)
            }
        };
        if path.ends_with(".vue") {
            for (i, _) in s.match_indices("<script") {
                if let Some((_, rest)) = s[i..].split_once('>')
                    && let Some((body, _)) = rest.split_once("</script>")
                {
                    parse(s.len() - rest.len(), body)
                }
            }
            scan_template(s, parse);
        } else {
            parse(0, s)
        }
        self.files.insert(path.into(), f.into());
        self.texts.insert(path.into(), s.into());
    }
    pub fn needed_declarations(&self, available: &BTreeSet<String>) -> BTreeSet<String> {
        let mut needed = BTreeSet::new();
        for (path, file) in &self.files {
            for (id, (spec, _)) in &file.imports {
                for candidate in
                    self.candidates(path, spec, file.type_imports.contains(id), Some(available))
                {
                    if available.contains(&candidate) {
                        needed.insert(candidate);
                    }
                }
            }
        }
        needed
    }
    fn modules(&self, path: &str, spec: &str, types: bool, trace: &mut Resolution) -> Vec<String> {
        // A verified query sees all module paths, including competing modules.
        // Missing semantic inputs are fetched before any answer is delivered.
        if let Some(demand) = trace.demand {
            let all = self.module_candidates(path, spec, types, Some(demand.paths), false);
            trace.ambiguous_module |= all.len() > 1;
            trace.incomplete |= all.len() != 1;
            for key in &all {
                if !self.files.contains_key(key) {
                    demand.missing.borrow_mut().insert(key.clone());
                }
            }
            return all;
        }
        let modules = self.candidates(path, spec, types, None);
        if let Some(inventory) = trace.inventory {
            // Type lookup has a separate package exports policy when passed
            // an inventory. Leave it to the ordinary declaration walk.
            if types {
                trace.incomplete = true;
            } else {
                let all = self.candidates(path, spec, false, Some(inventory));
                if all != modules {
                    trace.incomplete = true;
                    if all.len() == 1 {
                        trace.required = all.into_iter().next();
                    }
                }
            }
        }
        // A surviving symbol cannot establish which module the import bound.
        trace.ambiguous_module |= modules.len() > 1;
        trace.incomplete |= modules.len() != 1;
        modules
    }
    fn workspace_dir(&self, dir: &str) -> bool {
        self.patterns.iter().any(|p| {
            dir == p
                || p.strip_suffix('*').is_some_and(|prefix| {
                    dir.strip_prefix(prefix)
                        .is_some_and(|tail| !tail.contains('/'))
                })
        })
    }
    // Walk only the importing module's ancestors. A nearer unsupported
    // configuration blocks fallback even if a parent also has a matching file.
    fn alias_owner(&self, path: &str, available: Option<&BTreeSet<String>>) -> Option<String> {
        let exists =
            |key: &str| self.files.contains_key(key) || available.is_some_and(|a| a.contains(key));
        let mut prefix = path;
        loop {
            prefix = prefix
                .rsplit_once('/')
                .map_or("", |(dir, _)| &prefix[..dir.len() + 1]);
            let ts = format!("{prefix}tsconfig.json");
            if self.configs.contains_key(&ts) || exists(&ts) {
                return Some(ts);
            }
            if exists(&format!("{prefix}vite.config.ts")) {
                return None;
            }
            let key = format!("{prefix}vite.config.js");
            if exists(&key) {
                return Some(key);
            }
            prefix = prefix.strip_suffix('/')?;
        }
    }

    fn candidates(
        &self,
        path: &str,
        spec: &str,
        types: bool,
        available: Option<&BTreeSet<String>>,
    ) -> Vec<String> {
        self.module_candidates(path, spec, types, available, available.is_some() && types)
    }
    fn module_candidates(
        &self,
        path: &str,
        spec: &str,
        types: bool,
        available: Option<&BTreeSet<String>>,
        hosted_types: bool,
    ) -> Vec<String> {
        let mut paths = vec![];
        if spec.starts_with('.') {
            paths.push(format!(
                "{}{spec}",
                path.rsplit_once('/')
                    .map_or(String::new(), |(d, _)| format!("{d}/"))
            ))
        } else if let Some(owner) = self.alias_owner(path, available) {
            if let Some(dir) = owner.strip_suffix("tsconfig.json") {
                let Some(config) = self.configs.get(&owner) else {
                    return vec![];
                };
                let Ok(mapping) = config::mapping(config, spec) else {
                    return vec![];
                };
                if let Some((targets, capture)) = mapping {
                    let Some(entries) = targets.as_array().filter(|v| !v.is_empty()) else {
                        return vec![];
                    };
                    let base = config["compilerOptions"]["baseUrl"].as_str().unwrap_or(".");
                    for entry in entries {
                        let Some(pattern) = entry.as_str() else {
                            return vec![];
                        };
                        let target = pattern.replace('*', capture);
                        if [base, target.as_str()]
                            .iter()
                            .any(|p| p.starts_with('/') || p.contains(['\\', ':', '?', '#', '%']))
                        {
                            return vec![];
                        }
                        paths.push(format!("{dir}{base}/{target}"))
                    }
                }
            } else if let Some(tail) = spec.strip_prefix("@/") {
                let Some(alias) = self.files.get(&owner).and_then(|f| f.vite_alias.as_ref()) else {
                    return vec![];
                };
                let dir = format!("{}{alias}", owner.strip_suffix("vite.config.js").unwrap());
                if tail.contains(['\\', ':', '?', '#', '%'])
                    || tail.split('/').any(|part| matches!(part, "" | "." | ".."))
                {
                    return vec![];
                }
                let candidates: Vec<_> = [
                    "",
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
                .into_iter()
                .map(|suffix| format!("{dir}/{tail}{suffix}"))
                .filter(|p| self.files.contains_key(p) || available.is_some_and(|a| a.contains(p)))
                .collect();
                return if candidates.len() == 1 {
                    candidates
                } else {
                    vec![]
                };
            }
        }
        if paths.is_empty() && !spec.starts_with('.') {
            let mut package_found = false;
            for (dir, pkg) in &self.packages {
                if pkg["name"] != spec || !self.workspace_dir(dir) {
                    continue;
                }
                // Hosted completion requires one package owner even when a
                // duplicate workspace has no readable entry file.
                if hosted_types && package_found {
                    return Vec::new();
                }
                package_found = true;
                let root = &pkg["exports"]["."];
                let entry = if hosted_types && pkg.get("exports").is_some() {
                    let exports = &pkg["exports"];
                    let target = exports.get(".").unwrap_or(exports);
                    let Some(entry) = target["types"].as_str().or_else(|| target.as_str()) else {
                        continue;
                    };
                    if !entry.starts_with("./") {
                        continue;
                    }
                    entry
                } else if types {
                    root["types"]
                        .as_str()
                        .or(pkg["types"].as_str())
                        .unwrap_or("index.d.ts")
                } else {
                    root["import"]
                        .as_str()
                        .or(root.as_str())
                        .or(pkg["exports"].as_str())
                        .or(pkg["module"].as_str())
                        .or(pkg["main"].as_str())
                        .unwrap_or("index")
                };
                if hosted_types && (entry.starts_with('/') || entry.contains(['\\', ':', '*'])) {
                    continue;
                }
                if !entry.split('/').any(|x| x == "..") {
                    paths.push(format!("{dir}/{entry}"))
                }
            }
        }
        paths
            .into_iter()
            .filter_map(|p| {
                let mut parts = vec![];
                for part in p.split('/') {
                    match part {
                        "." | "" => {}
                        ".." => {
                            parts.pop()?;
                        }
                        _ => parts.push(part),
                    }
                }
                let p = parts.join("/");
                [
                    "",
                    ".ts",
                    ".tsx",
                    ".js",
                    ".jsx",
                    ".vue",
                    ".d.ts",
                    "/index.ts",
                    "/index.js",
                ]
                .iter()
                .map(|e| format!("{p}{e}"))
                .find(|x| self.files.contains_key(x) || available.is_some_and(|a| a.contains(x)))
            })
            .collect()
    }
    fn binding(&self, path: &str, id: &str, byte: usize, trace: &mut Resolution) -> Vec<Value> {
        let file = &self.files[path];
        trace.incomplete |= file.incomplete;
        let mut best = usize::MAX;
        let mut hits = vec![];
        for (name, kind, start, _) in &file.symbols {
            if name != id {
                continue;
            }
            if let Some(scope) = file.scopes.get(start)
                && scope.contains(&byte)
                && scope.len() <= best
            {
                if scope.len() < best {
                    hits.clear();
                    best = scope.len()
                }
                hits.push(self.item(path, name, kind, *start))
            }
        }
        if hits.is_empty() {
            self.resolve(path, id, true, trace)
        } else {
            hits
        }
    }
    fn resolve<'a>(
        &'a self,
        path: &'a str,
        name: &'a str,
        local: bool,
        trace: &mut Resolution,
    ) -> Vec<Value> {
        // Borrow names and paths from the current snapshot. Completed branches
        // can converge on one declaration; re-entering a live branch is a cycle.
        let mut pending = vec![((path, name, local), false)];
        let mut active = BTreeMap::new();
        let mut out = Vec::new();
        while let Some((key @ (path, name, local), leaving)) = pending.pop() {
            if trace.cancelled.is_some_and(|check| check()) {
                trace.incomplete = true;
                return vec![];
            }
            if leaving {
                active.insert(key, false);
                continue;
            }
            if let Some(&visiting) = active.get(&key) {
                trace.incomplete |= visiting;
                continue;
            }
            active.insert(key, true);
            pending.push((key, true));
            let f = &self.files[path];
            trace.incomplete |= f.incomplete;
            let before = out.len();
            for (id, kind, start, export) in &f.symbols {
                if id == name && !f.scopes.contains_key(start) && (local || *export) {
                    out.push(self.item(path, id, kind, *start))
                }
            }
            let mut follow = |spec: &str, target: &'a str, types: bool| {
                for m in self.modules(path, spec, types, trace).into_iter().rev() {
                    if let Some((module, _)) = self.files.get_key_value(&m) {
                        pending.push(((module.as_str(), target, false), false));
                    }
                }
            };
            if local {
                if let Some((spec, target)) = f.imports.get(name) {
                    follow(spec, target, f.type_imports.contains(name));
                }
            } else if let Some((src, target)) = f.exports.get(name) {
                if src.is_empty() {
                    pending.push(((path, target.as_str(), true), false));
                } else {
                    follow(src, target, false);
                }
            } else if out.len() == before && name != "default" {
                for spec in f.stars.iter().rev() {
                    follow(spec, name, false);
                }
            }
        }
        out
    }
    fn file_url(&self, path: &str) -> Url {
        let mut uri = self.root.clone();
        uri.path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .extend(path.split('/'));
        uri
    }
    fn item(&self, path: &str, name: &str, kind: &str, start: usize) -> Value {
        let uri = self.file_url(path);
        json!({"uri":uri.as_str(),"name":name,"kind":kind,"providerId":"web","confidence":"exact","range":range(&self.texts[path],start,name.len())})
    }
    pub fn definition(&self, path: &str, line: usize, col: usize) -> Vec<Value> {
        self.definition_with_trace(path, line, col, &mut Resolution::default())
    }
    fn definition_with_trace(
        &self,
        path: &str,
        line: usize,
        col: usize,
        trace: &mut Resolution,
    ) -> Vec<Value> {
        let Some(f) = self.files.get(path) else {
            return vec![];
        };
        let Some(byte) = byte_at(&self.texts[path], line, col) else {
            return vec![];
        };
        for (span, id) in &f.router {
            if span.contains(&byte) {
                let mut hits = self.binding(path, id, byte, trace);
                for item in &mut hits {
                    item["confidence"] = json!("inferred")
                }
                return hits;
            }
        }
        for (offset, id) in &f.words {
            if (*offset..*offset + id.len()).contains(&byte) {
                let mut hits = self.binding(path, id, byte, trace);
                if hits.len() > 1 || trace.incomplete {
                    for x in &mut hits {
                        x["confidence"] = json!("inferred")
                    }
                }
                return hits;
            }
        }
        vec![]
    }
}
fn range(s: &str, start: usize, len: usize) -> Value {
    let pos = |i| {
        let prefix: &str = &s[..i];
        json!({"line":prefix.matches('\n').count(),"character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()})
    };
    json!({"start":pos(start),"end":pos(start+len)})
}
fn byte_at(s: &str, line: usize, col: usize) -> Option<usize> {
    let start = if line == 0 {
        0
    } else {
        s.match_indices('\n').nth(line - 1)?.0 + 1
    };
    let mut units = 0;
    for (i, ch) in s[start..].char_indices() {
        if ch == '\n' || units > col {
            break;
        }
        if units == col {
            return Some(start + i);
        }
        units += ch.len_utf16()
    }
    None
}

mod provider;
pub use provider::{RoutePage, WebAnalysis, WebProvider, create_provider};

struct Demand<'a> {
    paths: &'a BTreeSet<String>,
    missing: std::cell::RefCell<BTreeSet<String>>,
}
#[derive(Default)]
struct Resolution<'a> {
    demand: Option<&'a Demand<'a>>,
    inventory: Option<&'a BTreeSet<String>>,
    required: Option<String>,
    ambiguous_module: bool,
    cancelled: Option<&'a dyn Fn() -> bool>,
    incomplete: bool,
}

fn scan_template(s: &str, mut parse: impl FnMut(usize, &str)) {
    if let Some((_, rest)) = s.split_once("<template")
        && let Some((body, _)) = rest.rsplit_once("</template>")
    {
        static EXPRESSIONS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r#"(?s)\{\{(.*?)\}\}|(?:@|:|v-)[\w.:_-]+\s*=\s*(?:"([^"]*)"|'([^']*)')|</?([A-Z][\w$]*)\b"#).unwrap()
        });
        for caps in EXPRESSIONS.captures_iter(body) {
            if let Some(expr) = caps.iter().skip(1).flatten().next() {
                parse(s.len() - rest.len() + expr.start(), expr.as_str())
            }
        }
    }
}
