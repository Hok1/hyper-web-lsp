//! File-local facts only. Module resolution always uses the current session.
use super::{WebProvider, create_provider, hosted};
use hyper_lsp_core::{
    shared::{Analysis, Facts, Runtime, Session},
    *,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

pub(super) const FACT_VERSION: u32 = 33;

pub struct WebAnalysis {
    spec: Analysis,
    scope: String,
    root: String,
    working_bytes: usize,
    parses: Arc<AtomicUsize>,
}
pub(super) struct Binding {
    pub session: Arc<Session>,
    working_bytes: usize,
    parses: Arc<AtomicUsize>,
    pub(super) spec: Analysis,
}

impl WebAnalysis {
    /// Install once in a trusted runtime. Reinstalling invalidates previous Web facts.
    pub fn install(rt: &Runtime, root: &str, working_bytes: usize) -> Result<Self> {
        let scope = rt.scope().to_owned();
        let url = url::Url::parse(root).map_err(|_| Error::Invalid)?;
        if url.as_str() != root
            || url.cannot_be_a_base()
            || !root.ends_with('/')
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::Invalid);
        }
        let spec = Analysis {
            provider: "web".into(),
            version: FACT_VERSION,
            #[cfg(all(windows, feature = "persistent"))]
            config: serde_json::json!([scope, root, "ts-tsx-vue", "symbols-nav-v1"]).to_string(),
            #[cfg(not(all(windows, feature = "persistent")))]
            config: serde_json::json!([scope, root, "ts-tsx-vue"]).to_string(),
        };
        let parses = Arc::new(AtomicUsize::default());
        let counter = parses.clone();
        let workspace = scope.clone();
        rt.install_elastic(spec.clone(), move |uri, text, c, out| {
            if crate::Project::at(url.clone()).relative(uri).is_none() {
                return Err(Error::Denied);
            }
            let mut leases = vec![out.scratch(working_bytes)?];
            let mut file = crate::File::default();
            let view = hosted::parse(
                uri,
                text,
                c,
                &workspace,
                Some((&mut file, &counter)),
                &mut |bytes, temporary| {
                    if temporary {
                        return out.scratch(bytes).map(Some);
                    }
                    leases.push(out.scratch(bytes)?);
                    Ok(None)
                },
            )
            .map_err(|e| match e {
                Status::Cancelled => Error::Cancelled,
                Status::BudgetExceeded => Error::BudgetExceeded,
                _ => Error::Invalid,
            })?;
            if c.cancelled() {
                return Err(Error::Cancelled);
            }
            #[cfg(all(windows, feature = "persistent"))]
            super::symbols::write(&file, text, out, c)?;
            serde_json::to_writer(out, &(&file, &view)).map_err(|_| Error::Invalid)
        })?;
        Ok(Self {
            spec,
            scope,
            root: root.into(),
            parses,
            working_bytes,
        })
    }
    pub(crate) fn decode_file(bytes: &[u8]) -> std::result::Result<crate::File, Status> {
        let (file, _): (crate::File, serde::de::IgnoredAny) =
            serde_json::from_slice(bytes).map_err(|_| Status::Error)?;
        Ok(file)
    }
    pub fn spec(&self) -> &Analysis {
        &self.spec
    }
    /// Actual tree-sitter calls. A Vue file may contain multiple script or template fragments.
    pub fn parses(&self) -> usize {
        self.parses.load(Ordering::Relaxed)
    }
    /// Bind after synchronization. Recreate this provider when the authorized snapshot changes.
    pub fn provider_with_files(
        &self,
        session: Arc<Session>,
        files: Arc<dyn shared::WorkspaceFiles>,
    ) -> Result<WebProvider> {
        let mut p = self.provider(session.clone())?;
        p.host = session.handle_with_files(files).host;
        p.require_manifest = true;
        Ok(p)
    }
    pub fn provider(&self, session: Arc<Session>) -> Result<WebProvider> {
        if session.handle().workspace != self.scope {
            return Err(Error::Denied);
        }
        let mut provider =
            create_provider(session.clone(), serde_json::json!({"rootUri":self.root}));
        provider.shared = Some(Binding {
            session,
            spec: self.spec.clone(),
            working_bytes: self.working_bytes,
            parses: self.parses.clone(),
        });
        Ok(provider)
    }
}

impl Binding {
    // Only retry a real fact-budget miss, on the source already read by
    // this query. Never publish temporary results to Core or the Web cache.
    pub fn live<'a>(
        &self,
        h: &Handle,
        uri: &str,
        text: &str,
        c: &'a Cancellation,
        leases: &mut Vec<Lease>,
    ) -> std::result::Result<(crate::File, hosted::View<'a>), Status> {
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let _scratch = h
            .reserve(self.working_bytes)
            .map_err(|_| Status::BudgetExceeded)?;
        let mut file = crate::File::default();
        let mut projected = 0usize;
        let view = hosted::parse(
            uri,
            text,
            c,
            &h.workspace,
            Some((&mut file, &self.parses)),
            &mut |bytes, temporary| {
                if temporary {
                    return h.reserve(bytes).map(Some);
                }
                leases.push(h.reserve(bytes)?);
                projected = projected.saturating_add(bytes);
                Ok(None)
            },
        )?;
        if c.cancelled() {
            return Err(Status::Cancelled);
        }
        let mut size = Count(0);
        serde_json::to_writer(&mut size, &(&file, &view)).map_err(|_| Status::Error)?;
        let bytes = size
            .0
            .saturating_add(
                view.rows
                    .capacity()
                    .saturating_mul(std::mem::size_of::<hyper_lsp_core::hosted::Declaration>()),
            )
            .saturating_add(
                view.format
                    .capacity()
                    .saturating_mul(std::mem::size_of::<super::format::Hint>()),
            );
        // Syntax leases already cover the retained projection. Only charge
        // an excess if its measured buffers need more than that estimate.
        if bytes > projected {
            leases.push(
                h.reserve(bytes - projected)
                    .map_err(|_| Status::BudgetExceeded)?,
            );
        }
        Ok((file, view))
    }
    fn facts(
        &self,
        h: &Handle,
        session: &str,
        uri: &str,
        c: &Cancellation,
    ) -> std::result::Result<Arc<Facts>, Status> {
        if h.has_manifest() {
            h.file_facts(session, &self.spec, uri, c)
        } else {
            self.session
                .view(&self.spec, uri)
                .and_then(|view| self.session.facts(&view, c))
        }
        .map_err(Self::fact_error)
    }
    pub(super) fn fact_error(err: Error) -> Status {
        match err {
            Error::BudgetExceeded => Status::BudgetExceeded,
            Error::Cancelled => Status::Cancelled,
            Error::Stale | Error::Missing | Error::Denied => Status::Stale,
            _ => Status::Error,
        }
    }
    pub(super) fn navigation_input(
        &self,
        h: &Handle,
        session: &str,
        uri: &str,
        c: &Cancellation,
    ) -> std::result::Result<shared::AnalyzedSnapshot, Status> {
        h.read_with_facts(session, &self.spec, uri, c)
            .map_err(Self::fact_error)
    }
    pub fn file(
        &self,
        h: &Handle,
        session: &str,
        uri: &str,
        c: &Cancellation,
        routes_only: bool,
    ) -> std::result::Result<crate::File, Status> {
        let data = self.facts(h, session, uri, c)?;
        if routes_only {
            // Decode only the route projection of the same immutable record.
            // Never retain this incomplete File in the navigation cache.
            #[derive(serde::Deserialize)]
            struct Calls {
                incomplete: bool,
                calls: Vec<(String, String, usize, usize, bool)>,
            }
            let (part, _): (Calls, serde::de::IgnoredAny) =
                serde_json::from_slice(data.as_slice()).map_err(|_| Status::Error)?;
            return Ok(crate::File {
                calls: part.calls,
                incomplete: part.incomplete,
                ..Default::default()
            });
        }
        WebAnalysis::decode_file(data.as_slice())
    }
    pub fn view<'a>(
        &self,
        h: &Handle,
        session: &str,
        (uri, text): (&str, &str),
        c: &'a Cancellation,
        leases: &mut Vec<Lease>,
        with_scopes: bool,
    ) -> std::result::Result<hosted::View<'a>, Status> {
        let data = match self.facts(h, session, uri, c) {
            Err(Status::BudgetExceeded) => {
                let (file, mut view) = self.live(h, uri, text, c, leases)?;
                if with_scopes {
                    view.set_scopes(file.scopes);
                }
                return Ok(view);
            }
            result => result?,
        };
        // The navigation half of v33 already carries lexical ranges.
        // Decode only that field, only on the requesting import document.
        if with_scopes {
            #[derive(serde::Deserialize)]
            struct Ranges {
                scopes: std::collections::BTreeMap<usize, std::ops::Range<usize>>,
            }
            let (ranges, mut view): (Ranges, hosted::View) =
                serde_json::from_slice(data.as_slice()).map_err(|_| Status::Error)?;
            view.set_scopes(ranges.scopes);
            return Ok(view);
        }
        let (_, view): (serde::de::IgnoredAny, hosted::View) =
            serde_json::from_slice(data.as_slice()).map_err(|_| Status::Error)?;
        Ok(view)
    }
}

pub(super) struct Count(pub(super) usize);
impl std::io::Write for Count {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(b.len());
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
