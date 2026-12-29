use super::*;
pub(super) const GAP_REASON: &str =
    "incomplete syntax, traversal limit or unavailable module on query path";
impl Project {
    pub fn bind(&mut self, id: &str, revision: u64) {
        self.binding = Some((id.into(), revision))
    }
    pub fn relative(&self, uri: &str) -> Option<String> {
        let raw = uri.strip_prefix(self.root.as_str())?;
        let decoded = percent_encoding::percent_decode_str(raw)
            .decode_utf8()
            .ok()?;
        if decoded
            .split('/')
            .any(|x| matches!(x, "" | "." | "..") || x.contains(['\\', ':']))
        {
            return None;
        }
        Some(decoded.into_owned())
    }
    pub fn close(&mut self, session: &str, path: &str) {
        if let Some(docs) = self.overlays.get_mut(session) {
            docs.remove(path);
            if docs.is_empty() {
                self.overlays.remove(session);
            }
        }
    }
    pub fn open(&mut self, session: &str, path: &str, version: u64, text: &str) -> bool {
        let docs = self.overlays.entry(session.into()).or_default();
        if docs.get(path).is_some_and(|(v, _)| *v >= version) {
            return false;
        }
        docs.insert(path.into(), (version, text.into()));
        true
    }
    pub fn query(&self, q: &Value, cancelled: bool) -> Value {
        self.query_checked(q, &|| cancelled)
    }
    pub(crate) fn query_checked(&self, q: &Value, cancelled: &dyn Fn() -> bool) -> Value {
        self.query_demand(q, cancelled, None)
    }
    pub(crate) fn query_demand(
        &self,
        q: &Value,
        cancelled: &dyn Fn() -> bool,
        demand: Option<&Demand<'_>>,
    ) -> Value {
        let mut result = json!({"contract":"H1","requestId":q["requestId"],"workspaceId":q["workspaceId"],"sessionId":q["sessionId"],"revision":q["revision"],"complete":true,"status":"ok","nextCursor":null,"items":[]});
        if q["document"].is_object() {
            result["document"] = q["document"].clone()
        }
        let empty = result.clone();
        let fail = |status: &str| {
            let mut r = empty.clone();
            r["status"] = json!(status);
            r["complete"] = json!(false);
            r
        };
        if cancelled() {
            return fail("cancelled");
        }
        if q["contract"] != "H1"
            || ["requestId", "workspaceId", "sessionId"]
                .iter()
                .any(|k| q[k].as_str().is_none())
            || q["revision"].as_u64().is_none()
        {
            return fail("error");
        }
        if self
            .binding
            .as_ref()
            .is_some_and(|(w, r)| q["workspaceId"] != *w || q["revision"] != *r)
        {
            return fail("stale");
        }
        let rel = q["document"]["uri"].as_str().and_then(|u| self.relative(u));
        if matches!(
            q["operation"].as_str(),
            Some(
                "documentSymbol"
                    | "definition"
                    | "references"
                    | "implementation"
                    | "typeDefinition"
                    | "hover"
            )
        ) && (rel.is_none() || q["document"]["version"].as_u64().is_none())
        {
            return fail("error");
        }
        let path = rel.as_deref().unwrap_or("");
        if let Some(docs) = self.overlays.get(q["sessionId"].as_str().unwrap()) {
            if docs
                .get(path)
                .is_some_and(|(v, _)| q["document"]["version"] != *v)
            {
                return fail("stale");
            }
            let mut view = self.clone();
            view.overlays.clear();
            for (k, (version, text)) in docs {
                view.snapshot = view.snapshot.wrapping_add(*version);
                view.put(k, text)
            }
            return view.query_checked(q, cancelled);
        }
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut key = q.clone();
        let obj = key.as_object_mut().unwrap();
        obj.remove("cursor");
        obj.remove("requestId");
        let mut h = DefaultHasher::new();
        key.to_string().hash(&mut h);
        self.root.hash(&mut h);
        self.snapshot.hash(&mut h);
        // Bind continuations to a deterministic snapshot
        // check, including the position rather than trusting an appended offset.
        let cursor = |offset: usize| {
            let mut state = h.clone();
            offset.hash(&mut state);
            format!("{:016x}-{offset}", state.finish())
        };
        let offset = match &q["cursor"] {
            Value::Null => 0,
            Value::String(raw) => {
                let Some(i) = raw
                    .split_once('-')
                    .and_then(|(_, n)| n.parse().ok())
                    .filter(|&i| cursor(i) == *raw)
                else {
                    return fail("stale");
                };
                i
            }
            _ => return fail("stale"),
        };
        let limit = q["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize;
        let end = offset.saturating_add(limit);
        let mut items = vec![];
        let mut count = 0usize;
        let resolution = || Resolution {
            demand,
            cancelled: Some(cancelled),
            ..Default::default()
        };
        let mut trace = resolution();
        match q["operation"].as_str() {
            Some("workspaceSymbol" | "documentSymbol") => {
                let needle = q["query"].as_str().unwrap_or("").to_lowercase();
                for (p, f) in &self.files {
                    if cancelled() {
                        return fail("cancelled");
                    }
                    if q["operation"] == "documentSymbol" && p != path {
                        continue;
                    }
                    for (id, kind, start, _) in &f.symbols {
                        if id.to_lowercase().contains(&needle) {
                            if (offset..end).contains(&count) {
                                items.push(self.item(p, id, kind, *start))
                            }
                            count += 1
                        }
                    }
                }
            }
            Some("definition" | "references" | "hover" | "typeDefinition" | "implementation") => {
                let (Some(line), Some(col)) = (
                    q["position"]["line"].as_u64(),
                    q["position"]["character"].as_u64(),
                ) else {
                    return fail("error");
                };
                items = self.definition_with_trace(path, line as usize, col as usize, &mut trace);
                if trace.ambiguous_module && q["operation"] != "definition" {
                    items.clear();
                }
                if matches!(
                    q["operation"].as_str(),
                    Some("implementation" | "typeDefinition" | "hover")
                ) {
                    let target = items.pop().filter(|_| items.is_empty());
                    items.clear();
                    if let Some(t) = target {
                        let source = self.relative(t["uri"].as_str().unwrap()).unwrap();
                        let id = t["name"].as_str().unwrap();
                        let ty = self.files[&source].types.get(id);
                        match q["operation"].as_str() {
                            Some("hover") => {
                                let text = format!(
                                    "{} {id}{}",
                                    t["kind"].as_str().unwrap(),
                                    ty.map_or(String::new(), |s| format!(": {s}"))
                                );
                                let input = &self.texts[path];
                                if let Some(byte) = byte_at(input, line as usize, col as usize)
                                    && let Some((start, word)) =
                                        self.files[path].words.iter().find(|(start, id)| {
                                            (*start..*start + id.len()).contains(&byte)
                                        })
                                {
                                    items.push(
                                        json!({"text":text,"range":range(input,*start,word.len())}),
                                    )
                                }
                            }
                            Some("typeDefinition") => {
                                if let Some(ty) = ty {
                                    items = self.resolve(&source, ty, true, &mut trace)
                                }
                            }
                            _ => {
                                for (p, f) in &self.files {
                                    if cancelled() {
                                        return fail("cancelled");
                                    }
                                    for (name, class, start) in &f.implements {
                                        let mut probe = resolution();
                                        if self.resolve(p, name, true, &mut probe) == [t.clone()]
                                            && !probe.incomplete
                                        {
                                            items.push(self.item(p, class, "class", *start))
                                        }
                                    }
                                }
                                result["status"] = json!("partial");
                                result["complete"] = json!(false);
                                result["reason"] = json!("explicit implements only");
                            }
                        }
                    }
                }
                if q["operation"] == "references" && items.len() == 1 {
                    let target = items.pop().unwrap();
                    let Some(include) = q["includeDeclaration"].as_bool() else {
                        return fail("error");
                    };
                    let declaration = self.relative(target["uri"].as_str().unwrap());
                    'files: for (p, file) in &self.files {
                        if cancelled() {
                            return fail("cancelled");
                        }
                        let excluded = if !include && declaration.as_ref() == Some(p) {
                            let pos = &target["range"]["start"];
                            byte_at(
                                &self.texts[p],
                                pos["line"].as_u64().unwrap() as usize,
                                pos["character"].as_u64().unwrap() as usize,
                            )
                        } else {
                            None
                        };
                        // Without lexical scopes binding is independent of the occurrence.
                        // Retain just the last proven answer, only within this file and page.
                        let mut last = None;
                        for (start, id) in &file.words {
                            if cancelled() {
                                return fail("cancelled");
                            }
                            if excluded == Some(*start)
                                || (target["name"] != *id && !file.imports.contains_key(id))
                            {
                                continue;
                            }
                            let matches = if let Some((name, hit)) = last
                                && name == id
                            {
                                hit
                            } else {
                                let mut probe = resolution();
                                let defs = self.binding(p, id, *start, &mut probe);
                                let hit = !probe.incomplete && defs.len() == 1 && defs[0] == target;
                                if file.scopes.is_empty() {
                                    last = Some((id, hit));
                                }
                                hit
                            };
                            if !matches {
                                continue;
                            }
                            count += 1;
                            // Static references are always partial. One extra hit proves continuation.
                            if count > end {
                                break 'files;
                            }
                            if count > offset {
                                let mut item = self.item(p, id, "reference", *start);
                                item["confidence"] = json!("inferred");
                                items.push(item)
                            }
                        }
                    }
                    result["status"] = json!("partial");
                    result["reason"] = json!("static references only");
                    result["complete"] = json!(false)
                } else if q["operation"] == "references" {
                    items.clear()
                }
                if items.is_empty() {
                    result["complete"] = json!(false);
                    result["status"] = json!("partial");
                    result["reason"] = json!("unresolved binding")
                }
            }
            Some("routes") => {
                for (path, f) in &self.files {
                    if cancelled() {
                        return fail("cancelled");
                    }
                    let uri = std::cell::OnceCell::new();
                    for (method, url, start, len, exact) in &f.calls {
                        let query = q["query"].as_str().unwrap_or("");
                        if !http::matches_query(url, query) {
                            continue;
                        }
                        count += 1;
                        if !*exact {
                            result["status"] = json!("partial");
                            result["complete"] = json!(false);
                            result["reason"] = json!("dynamic route or method");
                        }
                        if count <= offset || count > end {
                            continue;
                        }
                        let uri = uri.get_or_init(|| self.file_url(path));
                        items.push(json!({"workspaceId":q["workspaceId"],"revision":q["revision"],"method":method,"direction":"call","path":url,"confidence":if *exact{"exact"}else{"inferred"},"uri":uri.as_str(),"range":range(&self.texts[path],*start,*len)}))
                    }
                }
            }
            _ => {
                result["status"] = json!("unsupported");
                result["complete"] = json!(false)
            }
        }
        if matches!(
            q["operation"].as_str(),
            Some("definition" | "implementation" | "typeDefinition" | "hover")
        ) {
            count = items.len();
            items = items.into_iter().skip(offset).take(limit).collect()
        }
        if cancelled() {
            return fail("cancelled");
        }
        if count > end {
            result["nextCursor"] = json!(cursor(end))
        }
        if trace.ambiguous_module {
            for item in &mut items {
                item["confidence"] = json!("inferred");
            }
            result["status"] = json!("partial");
            result["complete"] = json!(false);
            result["reason"] = json!("ambiguous module on query path");
        }
        let gap = match q["operation"].as_str() {
            Some("workspaceSymbol" | "references" | "routes" | "implementation") => {
                self.files.values().any(|f| f.incomplete)
            }
            Some("documentSymbol") => self.files.get(path).is_none_or(|f| f.incomplete),
            _ => trace.incomplete,
        };
        if result["status"] == "ok" && gap {
            result["status"] = json!("partial");
            result["complete"] = json!(false);
            result["reason"] = json!(GAP_REASON)
        }
        result["items"] = Value::Array(items);
        result
    }
}
