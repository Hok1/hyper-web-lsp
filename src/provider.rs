use super::Project;
use hyper_lsp_core::*;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use url::Url;

/// One host and one authorized root per provider instance.
pub struct WebProvider {
    host: Arc<dyn HostServices>,
    root: Option<Url>,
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
        host,
        root,
        attached: Mutex::default(),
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
            index_version: 1,
        }
    }
    fn attach(&self, workspace: &str, _config: Value, lease_bytes: usize) -> Result<Handle> {
        if workspace.is_empty() || self.root.is_none() {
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
        if r.operation != Operation::Routes || r.contract != "H1" || r.document.is_some() {
            return Err(Status::Error);
        }
        let mut result = self.analyze(h, r, c)?;
        if !result["nextCursor"].is_null() {
            return Err(Status::Partial);
        }
        if !matches!(result["status"].as_str(), Some("ok" | "partial")) {
            return Err(serde_json::from_value(result["status"].take()).unwrap_or(Status::Error));
        }
        let routes = serde_json::from_value(result["items"].take()).map_err(|_| Status::Error)?;
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        if h.revision() != r.revision {
            return Err(Status::Stale);
        }
        Ok(routes)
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
        let _lease = h.reserve(cap).map_err(|_| Status::BudgetExceeded)?;
        let mut project = Project::at(self.root.clone().ok_or(Status::Error)?);
        let mut left = cap;
        let mut uris = h.list();
        if let Some(doc) = &r.document {
            uris.push(doc.uri.clone())
        }
        uris.sort_unstable();
        uris.dedup();
        let mut declarations = std::collections::BTreeMap::new();
        let mut read =
            |project: &mut Project, path: &str, uri: &str| -> std::result::Result<(), Status> {
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                let s = h.read(&r.session_id, uri).map_err(|_| Status::Error)?;
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                if s.revision != r.revision {
                    return Err(Status::Stale);
                }
                left = left
                    .checked_sub(s.text.len().saturating_mul(8).saturating_add(1024))
                    .ok_or(Status::BudgetExceeded)?;
                project.put(path, &s.text);
                Ok(())
            };
        for uri in uris {
            if c.cancelled() {
                return Err(Status::Cancelled);
            }
            let path = project.relative(&uri).ok_or(Status::Error)?;
            if !matches!(
                path.as_str(),
                "tsconfig.json" | "package.json" | "pnpm-workspace.yaml"
            ) && !path.ends_with("/package.json")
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
        Ok(project.query_checked(
            &serde_json::to_value(r).map_err(|_| Status::Error)?,
            &|| c.cancelled(),
        ))
    }
}
