#[cfg(all(windows, feature = "persistent"))]
mod symbols;
use super::Project;
use hyper_lsp_core::*;
use serde_json::Value;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex};
use url::Url;

#[derive(Default)]
struct Cache {
    #[cfg(all(windows, feature = "persistent"))]
    symbols: Option<Arc<symbols::Coverage>>,
    generation: u64,
    snapshot: Option<(String, Project, Lease)>,
}
/// Web-local envelope. Route facts and status retain Core types.
#[derive(Debug)]
pub struct RoutePage {
    pub contract: String,
    pub request_id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub revision: u64,
    pub items: Vec<Route>,
    pub next_cursor: Option<String>,
    pub status: Status,
    pub complete: bool,
    pub reason: Option<String>,
}
/// One host and one authorized root per provider instance.
pub struct WebProvider {
    shared: Option<shared_web::Binding>,
    require_manifest: bool,
    cursor_key: RandomState,
    host: Arc<dyn HostServices>,
    root: Option<Url>,
    cache: Mutex<Cache>,
    attached: Mutex<Option<(String, usize, usize)>>,
}
pub fn create_provider(host: Arc<dyn HostServices>, config: Value) -> WebProvider {
    let root = config["rootUri"]
        .as_str()
        .and_then(|s| Url::parse(s).ok())
        .filter(|u| {
            !u.cannot_be_a_base()
                && u.path().ends_with('/')
                && u.query().is_none()
                && u.fragment().is_none()
        });
    WebProvider {
        shared: None,
        require_manifest: config["requireManifest"].as_bool().unwrap_or(false),
        host,
        root,
        attached: Mutex::default(),
        cursor_key: RandomState::new(),
        cache: Mutex::default(),
    }
}
impl LanguageProvider for WebProvider {
    fn describe(&self) -> Description {
        use Operation::*;
        Description {
            provider_id: "web".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            languages: [
                "typescript",
                "javascript",
                "typescriptreact",
                "javascriptreact",
                "vue",
            ]
            .map(String::from)
            .to_vec(),
            operations: vec![
                Definition,
                Implementation,
                TypeDefinition,
                References,
                DocumentSymbol,
                WorkspaceSymbol,
            ],
            config_version: 1,
            index_version: 2,
        }
    }
    fn attach(&self, workspace: &str, _config: Value, lease_bytes: usize) -> Result<Handle> {
        if self
            .shared
            .as_ref()
            .is_some_and(|b| b.session.handle().workspace != workspace)
            || workspace.is_empty()
            || self.root.is_none()
        {
            return Err(Error::Invalid);
        }
        let mut state = self.attached.lock().unwrap();
        let (id, cap, users) = state.get_or_insert_with(|| (workspace.into(), lease_bytes, 0));
        if id != workspace || *cap != lease_bytes {
            return Err(Error::Conflict);
        }
        *users += 1;
        Ok(Handle {
            workspace: workspace.into(),
            host: self.host.clone(),
        })
    }
    fn release(&self, h: &Handle, session: Option<&str>, _: &str) {
        if !Arc::ptr_eq(&self.host, &h.host) {
            return;
        }
        if session.is_none() {
            let mut state = self.attached.lock().unwrap();
            let Some((id, _, users)) = state.as_mut() else {
                return;
            };
            if *id != h.workspace {
                return;
            }
            *users -= 1;
            if *users != 0 {
                return;
            }
            *state = None;
        }
        {
            let mut cache = self.cache.lock().unwrap();
            cache.generation = cache.generation.wrapping_add(1);
            #[cfg(all(windows, feature = "persistent"))]
            {
                cache.symbols = None;
            }
            if cache
                .snapshot
                .as_ref()
                .is_some_and(|(s, _, _)| session.is_none_or(|id| id == s))
            {
                cache.snapshot = None
            }
        }
        h.release(session)
    }
    fn query(&self, h: &Handle, r: &Request, c: &Cancellation, receive: &mut dyn FnMut(Page)) {
        let guard = Delivery::begin(h, r, c);
        let page = if !self.describe().operations.contains(&r.operation) {
            r.page(Status::Unsupported, vec![])
        } else {
            self.analyze(h, r, c)
                .and_then(|value| serde_json::from_value(value).map_err(|_| Status::Error))
                .unwrap_or_else(|s| r.page(s, vec![]))
        };
        receive(guard.finish(page))
    }
}
impl WebProvider {
    /// Core Page only accepts navigation Items. Return Core Route facts separately.
    pub fn routes(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
    ) -> std::result::Result<Vec<Route>, Status> {
        let page = self.routes_page(h, r, c)?;
        if page.next_cursor.is_some() {
            return Err(Status::Partial);
        }
        Ok(page.items)
    }
    pub fn routes_page(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
    ) -> std::result::Result<RoutePage, Status> {
        if r.operation != Operation::Routes || r.contract != "H1" || r.document.is_some() {
            return Err(Status::Error);
        }
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if r.limit == Some(0) || r.session_id.is_empty() || r.request_id.is_empty() {
            return Err(Status::Error);
        }
        let generation = self.cache.lock().unwrap().generation;
        // Bind the adapter cursor (including offset) to this provider and attachment lifetime.
        let wrap =
            |raw: &str| format!("{:016x}:{raw}", self.cursor_key.hash_one((generation, raw)));
        let mut request = r.clone();
        if let Some(cursor) = &r.cursor {
            let (_, raw) = cursor.split_once(':').ok_or(Status::Stale)?;
            if wrap(raw) != *cursor {
                return Err(Status::Stale);
            }
            request.cursor = Some(raw.to_owned());
        }
        let mut result = self.analyze(h, &request, c)?;
        let status = serde_json::from_value(result["status"].take()).map_err(|_| Status::Error)?;
        if !matches!(status, Status::Ok | Status::Partial) {
            return Err(status);
        }
        let routes = serde_json::from_value(result["items"].take()).map_err(|_| Status::Error)?;
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if h.revision() != r.revision {
            return Err(Status::Stale);
        }
        if generation != self.cache.lock().unwrap().generation {
            return Err(Status::Stale);
        }
        Ok(RoutePage {
            contract: r.contract.clone(),
            request_id: r.request_id.clone(),
            workspace_id: r.workspace_id.clone(),
            session_id: r.session_id.clone(),
            revision: r.revision,
            items: routes,
            next_cursor: result["nextCursor"].as_str().map(wrap),
            status,
            complete: result["complete"].as_bool().ok_or(Status::Error)?,
            reason: result["reason"].as_str().map(String::from),
        })
    }
    fn analyze(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
    ) -> std::result::Result<Value, Status> {
        let cap = self
            .attached
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(id, _, _)| id == &h.workspace && Arc::ptr_eq(&self.host, &h.host))
            .map(|x| x.1)
            .ok_or(Status::Error)?;
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if r.workspace_id != h.workspace || r.revision != h.revision() {
            return Err(Status::Stale);
        }
        #[cfg(all(windows, feature = "persistent"))]
        if r.operation == Operation::WorkspaceSymbol {
            match self.projected_symbols(h, r, c) {
                Ok(Some(page)) => return Ok(page),
                Err(Error::Cancelled) => return Err(Status::Cancelled),
                Err(Error::Conflict) => return Err(Status::Stale),
                Err(Error::Stale | Error::Denied) => {
                    self.cache.lock().unwrap().symbols = None;
                    return Err(Status::Stale);
                }
                _ => {}
            }
        }
        let (generation, old) = {
            let mut cache = self.cache.lock().unwrap();
            (cache.generation, cache.snapshot.take())
        };
        let (mut prior, lease) = match old {
            Some((session, project, lease)) => (
                if session == r.session_id {
                    Some(project)
                } else {
                    None
                },
                lease,
            ),
            None => (None, h.reserve(cap).map_err(|_| Status::BudgetExceeded)?),
        };
        let mut project = Project::at(self.root.clone().ok_or(Status::Error)?);
        let left = std::cell::Cell::new(cap);
        let mut extra = Vec::new();
        let mut retain_source = |len| -> std::result::Result<(), Status> {
            let mut remaining = left.get();
            extra.extend(source_lease(h, len, &mut remaining)?);
            left.set(remaining);
            Ok(())
        };
        if r.operation == Operation::Routes
            && let Some(page) = self.manifest_routes(h, r, c, cap)?
        {
            return Ok(page);
        }
        #[cfg(all(windows, feature = "persistent"))]
        let ready = self.navigation_scope(h, r, c, generation)?;
        #[cfg(all(windows, feature = "persistent"))]
        let scoped = ready.is_some();
        #[cfg(not(all(windows, feature = "persistent")))]
        let scoped = false;
        let (mut uris, manifest) = if scoped {
            (vec![], true)
        } else {
            inventory(h, &r.session_id, r.revision, c, self.require_manifest)?
        };
        if let Some(doc) = &r.document {
            uris.push(doc.uri.clone())
        }
        uris.sort_unstable();
        uris.dedup();
        let mut declarations = std::collections::BTreeMap::new();
        // A declaration file can be reached through imports in an otherwise
        // unrelated file. Keep the existing binding walk for such inventories.
        let defer = r.operation == Operation::Routes
            && !uris.iter().any(|uri| {
                uri.ends_with(".d.ts")
                    || (uri.contains('%')
                        && project
                            .relative(uri)
                            .is_some_and(|path| path.ends_with(".d.ts")))
            });
        let mut pending = Vec::new();
        let mut live = Vec::new();
        let mut load = |project: &mut Project,
                        path: &str,
                        uri: &str,
                        s: Snapshot,
                        prepared: Option<std::result::Result<crate::File, Status>>|
         -> std::result::Result<(), Status> {
            if c.cancelled() {
                return Err(Status::Cancelled);
            }
            // Recheck every host snapshot. Never reuse bindings from another session.
            if let Some(binding) = &self.shared
                && !path.ends_with(".json")
                && !path.ends_with(".yaml")
            {
                let file = match prepared
                    .unwrap_or_else(|| binding.file(h, &r.session_id, uri, c, defer))
                {
                    Err(Status::BudgetExceeded) => binding.live(h, uri, &s.text, c, &mut live)?.0,
                    result => result?,
                };
                project.record_input(path, &s.text);
                project.files.insert(path.into(), file.into());
                project.texts.insert(path.into(), s.text);
            } else if let Some(prev) = prior.as_mut()
                && prev.texts.get(path) == Some(&s.text)
                && let Some(file) = prev.files.remove(path)
            {
                project.record_input(path, &s.text);
                project.files.insert(path.into(), file);
                project.texts.insert(path.into(), s.text);
            } else {
                project.put(path, &s.text)
            }
            Ok(())
        };
        let mut read =
            |project: &mut Project, path: &str, uri: &str| -> std::result::Result<(), Status> {
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                // The bound host supplies text and facts from one authorized read.
                // Keep route prefiltering and configuration reads source-only.
                let mut prepared = None;
                if manifest
                    && r.operation != Operation::Routes
                    && !path.ends_with(".json")
                    && !path.ends_with(".yaml")
                    && let Some(binding) = &self.shared
                {
                    match binding.navigation_input(h, &r.session_id, uri, c) {
                        Ok(pair) => {
                            if pair.snapshot.revision != r.revision {
                                return Err(Status::Stale);
                            }
                            // Transfer source accounting before the transient lease drops.
                            retain_source(pair.snapshot.text.len())?;
                            let file = WebAnalysis::decode_file(pair.facts.as_slice())?;
                            return load(project, path, uri, pair.snapshot, Some(Ok(file)));
                        }
                        // Obtain the source for live analysis without a second facts attempt.
                        Err(Status::BudgetExceeded) => prepared = Some(Err(Status::BudgetExceeded)),
                        Err(status) => return Err(status),
                    }
                }
                let s = h.read(&r.session_id, uri).map_err(|_| Status::Error)?;
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                if s.revision != r.revision {
                    return Err(Status::Stale);
                }
                if r.operation == Operation::Routes {
                    project.snapshot = project
                        .snapshot
                        .wrapping_add(self.cursor_key.hash_one((uri, s.version)));
                }
                retain_source(s.text.len())?;
                if defer
                    && !path.ends_with(".json")
                    && !path.ends_with(".yaml")
                    && !crate::http::may_call(&s.text)
                {
                    pending.push((path.to_owned(), uri.to_owned(), s));
                    return Ok(());
                }
                load(project, path, uri, s, prepared)
            };
        #[cfg(all(windows, feature = "persistent"))]
        if let Some(scope) = ready {
            match scope.navigate(
                h,
                r,
                c,
                &self.shared.as_ref().unwrap().spec,
                &mut project,
                &mut read,
            ) {
                Ok(Some(page)) => {
                    if c.cancelled() {
                        return Err(Status::Cancelled);
                    }
                    if h.revision() != r.revision
                        || generation != self.cache.lock().unwrap().generation
                    {
                        return Err(Status::Stale);
                    }
                    return Ok(page);
                }
                Err(Status::Stale) => {
                    self.cache.lock().unwrap().symbols = None;
                    return Err(Status::Stale);
                }
                Err(status) => return Err(status),
                Ok(None) => {
                    // Unsupported projection. Reuse already authorized inputs.
                    uris = inventory(h, &r.session_id, r.revision, c, true)?.0;
                    uris.retain(|uri| {
                        project
                            .relative(uri)
                            .is_none_or(|path| !project.texts.contains_key(&path))
                    });
                }
            }
        }
        // Both Core session inventories describe the same query domain:
        // resident saved inputs plus this session's drafts, or a bound manifest.
        // inventory() already rejects an expired or missing required manifest.
        if !scoped
            && self.shared.is_some()
            && matches!(r.operation, Operation::Definition | Operation::References)
            && r.cursor.is_none()
            && let (Some(doc), Some(pos)) = (&r.document, r.position)
            && let Some(name) = direct_definition(&mut project, &mut uris, doc, pos, c, &mut read)?
        {
            if r.operation == Operation::Definition {
                uris.clear();
            } else if name != "default" {
                reference_sources(
                    &mut project,
                    &mut uris,
                    &name,
                    c,
                    |uri| {
                        let snap = h
                            .read(&r.session_id, uri)
                            .map_err(shared_web::Binding::fact_error)?;
                        if snap.revision != r.revision {
                            return Err(Status::Stale);
                        }
                        // Only one transient scan is live. Persistent reads
                        // consume the shared slice separately.
                        let lease = source_lease(h, snap.text.len(), &mut left.get())?;
                        Ok((snap.text, lease))
                    },
                    &mut read,
                )?;
            }
        }
        for uri in uris {
            if c.cancelled() {
                return Err(Status::Cancelled);
            }
            let path = project.relative(&uri).ok_or(Status::Error)?;
            if !matches!(
                path.as_str(),
                "tsconfig.json" | "package.json" | "pnpm-workspace.yaml"
            ) && !path.ends_with("/package.json")
                && !path.ends_with("/tsconfig.json")
                && !matches!(
                    path.rsplit('.').next(),
                    Some("ts" | "js" | "vue" | "tsx" | "jsx")
                )
            {
                continue;
            }
            if path.ends_with(".d.ts") && !r.document.as_ref().is_some_and(|doc| doc.uri == uri) {
                declarations.insert(path, uri);
                continue;
            }
            read(&mut project, &path, &uri)?;
        }
        if !declarations.is_empty() {
            let available = declarations.keys().cloned().collect();
            for path in project.needed_declarations(&available) {
                read(&mut project, &path, &declarations[&path])?
            }
        }
        // A matching dynamic call takes precedence over syntax gaps on every
        // page. Otherwise check non-callers until the first syntax gap. Only
        // then is the Partial reason fixed independently of remaining syntax.
        if !pending.is_empty() {
            let needle = r.query.as_deref().unwrap_or("");
            let mut partial = project.files.values().any(|file| {
                file.incomplete
                    || file.calls.iter().any(|(_, url, _, _, exact)| {
                        !*exact && crate::http::matches_query(url, needle)
                    })
            });
            for (path, uri, snap) in pending {
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                if partial {
                    project.record_input(&path, &snap.text);
                } else {
                    load(&mut project, &path, &uri, snap, None)?;
                    partial = project.files.get(&path).is_some_and(|file| file.incomplete);
                }
            }
        }
        drop(prior);
        let result = project.query_checked(
            &serde_json::to_value(r).map_err(|_| Status::Error)?,
            &|| c.cancelled(),
        );
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if h.revision() != r.revision {
            return Err(Status::Stale);
        }
        let mut cache = self.cache.lock().unwrap();
        if generation != cache.generation {
            return Err(Status::Stale);
        }
        if self.shared.is_none() && !manifest && extra.is_empty() {
            cache.snapshot = Some((r.session_id.clone(), project, lease));
        }
        Ok(result)
    }
}
mod hosted;

mod shared_web;
pub use shared_web::WebAnalysis;
mod editor;
mod format;
mod template;

// A bound C2 handle lists only resident inputs via list(). Never silently
// substitute that subset after a traversal has already yielded a member.
fn inventory(
    h: &Handle,
    session: &str,
    revision: u64,
    c: &Cancellation,
    required: bool,
) -> std::result::Result<(Vec<String>, bool), Status> {
    let mut uris = Vec::new();
    let result = h.visit_files(session, revision, c, &mut |uri| {
        if c.cancelled() {
            return Err(Error::Cancelled);
        }
        uris.push(uri.to_owned());
        Ok(())
    });
    match result {
        Ok(()) => Ok((uris, true)),
        Err(Error::Unavailable) if !h.has_manifest() && !required && uris.is_empty() => {
            Ok((h.list(), false))
        }
        Err(Error::Cancelled) => Err(Status::Cancelled),
        Err(Error::Stale | Error::Denied) => Err(Status::Stale),
        Err(Error::BudgetExceeded) => Err(Status::BudgetExceeded),
        Err(_) => Err(Status::Error),
    }
}

impl WebProvider {
    // C2 manifests are sorted and unique. Retain only one source and the
    // requested page. Continue through the tail for coverage and cursor checks.
    fn manifest_routes(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
        cap: usize,
    ) -> std::result::Result<Option<Value>, Status> {
        use serde_json::json;
        let root = self.root.as_ref().ok_or(Status::Error)?;
        let mut key = r.clone();
        key.cursor = None;
        key.request_id.clear();
        let mut stamp = self
            .cursor_key
            .hash_one(serde_json::to_string(&key).map_err(|_| Status::Error)?);
        let offset = match &r.cursor {
            None => 0,
            Some(raw) => raw
                .split_once('-')
                .and_then(|(_, v)| v.parse::<usize>().ok())
                .ok_or(Status::Stale)?,
        };
        let end = offset.saturating_add(r.limit.unwrap_or(50).clamp(1, 200));
        let mut items = Vec::new();
        let mut total = 0;
        let mut gap = false;
        let mut dynamic = false;
        let mut visited = false;
        let result = h.visit_files(&r.session_id, r.revision, c, &mut |uri| {
            visited = true;
            if c.cancelled() {
                return Err(Error::Cancelled);
            }
            let mut one = Project::at(root.clone());
            let path = one.relative(uri).ok_or(Error::Denied)?;
            if !matches!(
                path.rsplit('.').next(),
                Some("ts" | "js" | "tsx" | "jsx" | "vue")
            ) {
                return Ok(());
            }
            let snap = h.read(&r.session_id, uri)?;
            if snap.revision != r.revision {
                return Err(Error::Stale);
            }
            let mut remaining = cap;
            let _source = source_lease(h, snap.text.len(), &mut remaining)
                .map_err(|_| Error::BudgetExceeded)?;
            stamp = self
                .cursor_key
                .hash_one((stamp, uri, snap.version, &snap.text));
            // Match the legacy route projection: a syntax gap matters until
            // coverage is already partial. Always inspect possible call sites.
            if (gap || dynamic) && !crate::http::may_call(&snap.text) {
                return Ok(());
            }
            let mut live = Vec::new();
            if let Some(b) = &self.shared {
                match b.file(h, &r.session_id, uri, c, true) {
                    Ok(file) => {
                        one.files.insert(path.clone(), file.into());
                    }
                    Err(Status::BudgetExceeded) => {
                        let (file, _) =
                            b.live(h, uri, &snap.text, c, &mut live)
                                .map_err(|e| match e {
                                    Status::Cancelled => Error::Cancelled,
                                    Status::BudgetExceeded => Error::BudgetExceeded,
                                    _ => Error::Invalid,
                                })?;
                        one.files.insert(path.clone(), file.into());
                    }
                    Err(Status::Stale) => return Err(Error::Stale),
                    Err(Status::Cancelled) => return Err(Error::Cancelled),
                    Err(_) => return Err(Error::Invalid),
                }
            } else {
                one.put(&path, &snap.text);
            }

            let file = one.files.get(&path).ok_or(Error::Invalid)?;
            gap |= file.incomplete;
            for (method, url, start, len, exact) in &file.calls {
                if c.cancelled() {
                    return Err(Error::Cancelled);
                }
                if !crate::http::matches_query(url, r.query.as_deref().unwrap_or("")) {
                    continue;
                }
                dynamic |= !exact;
                if (offset..end).contains(&total) {
                    items.push(Route {
                        workspace_id: r.workspace_id.clone(),
                        revision: r.revision,
                        method: method.clone(),
                        direction: Direction::Call,
                        path: url.clone(),
                        confidence: if *exact {
                            Confidence::Exact
                        } else {
                            Confidence::Inferred
                        },
                        uri: uri.into(),
                        range: Range {
                            start: position(&snap.text, *start)?,
                            end: position(&snap.text, start + len)?,
                        },
                    });
                }
                total += 1;
            }
            Ok(())
        });
        match result {
            Ok(()) => {}
            Err(Error::Unavailable) if !h.has_manifest() && !self.require_manifest && !visited => {
                return Ok(None);
            }
            Err(Error::Cancelled) => return Err(Status::Cancelled),
            Err(Error::BudgetExceeded) => return Err(Status::BudgetExceeded),
            Err(Error::Stale | Error::Denied | Error::Missing) => return Err(Status::Stale),
            Err(_) => return Err(Status::Error),
        }
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if h.revision() != r.revision
            || r.cursor
                .as_ref()
                .is_some_and(|raw| *raw != format!("{stamp}-{offset}"))
        {
            return Err(Status::Stale);
        }
        let reason = if dynamic {
            Some("dynamic route or method")
        } else if gap {
            Some("incomplete syntax or traversal limit")
        } else {
            None
        };
        Ok(Some(
            json!({"status":if reason.is_some(){"partial"}else{"ok"},"complete":reason.is_none(),"reason":reason,"items":items,"nextCursor":(total>end).then(||format!("{stamp}-{end}"))}),
        ))
    }
}

// The attachment reserves a reusable slice. Additional source bytes must
// obtain a real host lease and are released with the query (or route row).
fn source_lease(
    h: &Handle,
    len: usize,
    left: &mut usize,
) -> std::result::Result<Option<Lease>, Status> {
    let spill = len.saturating_sub(*left);
    *left = left.saturating_sub(len);
    if spill == 0 {
        return Ok(None);
    }
    h.reserve(spill)
        .map(Some)
        .map_err(|_| Status::BudgetExceeded)
}

// A manifest proves which modules exist, not which one wins. Ask the
// ordinary resolver, then verify every edge against the complete inventory.
// A barrel, type lookup, ambiguous result or incomplete trace can always
// continue through the normal full path without reading a source twice.
fn direct_definition(
    project: &mut Project,
    uris: &mut Vec<String>,
    doc: &Document,
    pos: Position,
    c: &Cancellation,
    mut read: impl FnMut(&mut Project, &str, &str) -> std::result::Result<(), Status>,
) -> std::result::Result<Option<String>, Status> {
    let path = project.relative(&doc.uri).ok_or(Status::Error)?;
    let mut available = std::collections::BTreeSet::new();
    for uri in &*uris {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let key = project.relative(uri).ok_or(Status::Error)?;
        if key.ends_with(".d.ts") {
            return Ok(None);
        }
        if matches!(
            key.rsplit('.').next(),
            Some("ts" | "tsx" | "js" | "jsx" | "vue")
        ) && !available.insert(key)
        {
            return Ok(None);
        }
    }
    if !available.contains(&path) {
        return Ok(None);
    }
    let mut rest = Vec::new();
    for uri in uris.drain(..) {
        let key = project.relative(&uri).ok_or(Status::Error)?;
        if uri == doc.uri
            || matches!(
                key.rsplit('/').next(),
                Some("tsconfig.json" | "package.json" | "vite.config.js" | "vite.config.ts")
            )
            || key == "pnpm-workspace.yaml"
        {
            read(project, &key, &uri)?;
        } else {
            rest.push(uri)
        }
    }
    *uris = rest;
    let cancelled = || c.cancelled();
    let probe = |project: &Project| {
        let mut trace = crate::Resolution {
            inventory: Some(&available),
            cancelled: Some(&cancelled),
            ..Default::default()
        };
        let hits = project.definition_with_trace(
            &path,
            pos.line as usize,
            pos.character as usize,
            &mut trace,
        );
        let name = match hits.as_slice() {
            [one] if !trace.incomplete => one["name"].as_str().map(str::to_owned),
            _ => None,
        };
        (trace.required, name)
    };
    let (missing, done) = probe(project);
    if done.is_some() {
        return Ok(done);
    } else if let Some(key) = missing
        && let Some(i) = uris
            .iter()
            .position(|u| project.relative(u).as_ref() == Some(&key))
    {
        read(project, &key, &uris.remove(i))?;
        return Ok(probe(project).1);
    }

    Ok(None)
}

// A named import (including "as") spells its source name. Changing that
// spelling across a module boundary requires an export mapping. Star exports
// can carry it without spelling it, so inspect every possible export star.
// Fall back to full resolution if either form can bypass the spelling check.
fn reference_sources(
    project: &mut Project,
    uris: &mut Vec<String>,
    name: &str,
    c: &Cancellation,
    source: impl Fn(&str) -> std::result::Result<(Arc<str>, Option<Lease>), Status>,
    mut read: impl FnMut(&mut Project, &str, &str) -> std::result::Result<(), Status>,
) -> std::result::Result<(), Status> {
    let mut deferred = crate::Project::at(project.root.clone());
    let absent = Arc::new(crate::File::default());
    let mut rest = Vec::new();
    for uri in uris.drain(..) {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let key = project.relative(&uri).ok_or(Status::Error)?;
        if !matches!(
            key.rsplit('.').next(),
            Some("ts" | "tsx" | "js" | "jsx" | "vue")
        ) {
            continue;
        }
        let (text, lease) = source(&uri)?;
        // The export_statement must start before its star. Leave arbitrary
        // trivia, line breaks and malformed candidates to the existing parser.
        let possible_star = text
            .rsplit_once('*')
            .is_some_and(|(prefix, _)| prefix.contains("export"));
        if text.contains(name) || possible_star {
            drop((text, lease));
            read(project, &key, &uri)?;
        } else {
            deferred.record_input(&key, &text);
            deferred.files.insert(key, absent.clone());
            rest.push(uri);
        }
    }
    if project.files.iter().any(|(key, f)| {
        !f.stars.is_empty() || (!f.exports.is_empty() && project.texts[key].contains(name))
    }) {
        *uris = rest;
    } else {
        // Keep module precedence, conflicts and the exact full cursor digest.
        // The empty entries are local to this Partial references page.
        project.snapshot = project.snapshot.wrapping_add(deferred.snapshot);
        project.files.append(&mut deferred.files);
    }
    Ok(())
}
