//! CLI adapter. Core owns indexing, cache validity, disk format and lifecycle.
use crate::{Project, WebAnalysis};
use hyper_lsp_core::{
    Budget, Cancellation, Change,
    index::PROJECT_BYTES,
    shared::{Runtime, Session},
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

const WORKING: usize = 24_000_000;
struct Cache {
    runtime: Runtime,
    session: Arc<Session>,
    web: WebAnalysis,
    budget: Arc<Budget>,
}

fn open(root: &Path, owner: &str) -> Option<Cache> {
    let root = root.canonicalize().ok()?;
    if url::Url::from_directory_path(&root).ok()?.as_str() != owner {
        return None;
    }
    let home = std::env::var_os("HYPER_WEB_CACHE_DIR")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)?;
    if !home.is_absolute()
        || home
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return None;
    }
    // This is only a directory hint. Core separately checks authority and identity.
    let mut key = DefaultHasher::new();
    owner.hash(&mut key);
    let dir = home
        .join("hyper-web-lsp/shared-v1")
        .join(format!("{:016x}", key.finish()));
    let ancestor = dir.ancestors().find(|p| p.exists())?.canonicalize().ok()?;
    if ancestor.starts_with(&root) {
        return None;
    }
    let budget = Arc::new(Budget::new(32_000_000));
    let runtime =
        Runtime::open_cached("web-cli", owner, budget.clone(), &dir, PROJECT_BYTES).ok()?;
    if runtime.cache_stats().ok()?.reserved_bytes == 0 {
        return None;
    }
    let web = WebAnalysis::install(&runtime, owner, WORKING).ok()?;
    let session = runtime.session("cli").ok()?;
    Some(Cache {
        runtime,
        session,
        web,
        budget,
    })
}

#[derive(Default)]
pub struct Metrics {
    pub reused: usize,
    pub discarded: usize,
    pub parse_us: u128,
    pub storage_us: u128,
    pub active: bool,
    pub writes: u64,
    pub calls: usize,
    pub peak: usize,
    pub database_bytes: u64,
}
/// Consume only current authorized saved inputs. Never pass session overlays.
/// The temporary runtime closes before returning the CLI query view.
pub fn reconcile(
    root: &Path,
    p: &mut Project,
    inputs: impl Iterator<Item = (String, String)>,
    index_only: bool,
) -> Metrics {
    let start = Instant::now();
    let mut stats = Metrics::default();
    let cache = open(root, p.root.as_str());
    let c = Cancellation::default();
    let mut degraded = false;
    for (path, text) in inputs {
        if let Some(cache) = &cache
            && !path.ends_with(".json")
            && !path.ends_with(".yaml")
        {
            let uri = p.file_url(&path).to_string();
            let source: Arc<str> = text.into();
            let before = cache.web.parses();
            let t = Instant::now();
            let loaded = cache
                .runtime
                .apply(&[Change::Saved {
                    uri: uri.clone(),
                    text: source.clone(),
                }])
                .and_then(|()| cache.session.view(cache.web.spec(), &uri))
                .and_then(|view| cache.session.facts(&view, &c));
            if cache.web.parses() != before {
                stats.parse_us += t.elapsed().as_micros()
            }
            if let Ok(data) = loaded {
                if index_only {
                    drop((data, source));
                    let revision = cache.session.handle().revision();
                    if cache
                        .runtime
                        .release_saved(&cache.session, revision, &[&uri], &c)
                        .is_err()
                    {
                        degraded = true;
                    }
                    stats.discarded += 1;
                    continue;
                }
                if let Ok(file) = WebAnalysis::decode_file(data.as_slice()) {
                    p.record_input(&path, &source);
                    p.files.insert(path.clone(), file.into());
                    p.texts.insert(path, source);
                    continue;
                }
            }
            degraded = true;
            let t = Instant::now();
            p.put(&path, &source);
            stats.parse_us += t.elapsed().as_micros();
        } else {
            let t = Instant::now();
            p.put(&path, &text);
            stats.parse_us += t.elapsed().as_micros();
        }
    }
    if let Some(cache) = cache {
        stats.peak = cache.budget.peak();
        stats.calls = cache.web.parses();
        if let Ok(disk) = cache.runtime.cache_stats() {
            stats.active = !degraded && disk.last_error.is_none() && disk.reserved_bytes > 0;
            stats.reused = disk.hits as usize;
            stats.writes = disk.writes;
            stats.database_bytes = disk.database_bytes;
        }
    }
    stats.storage_us = start.elapsed().as_micros().saturating_sub(stats.parse_us);
    stats
}
