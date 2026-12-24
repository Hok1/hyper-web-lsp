//! Standalone disk adapter. Only derived facts enter the host-owned Core index.
use crate::{File, Project};
use hyper_lsp_core::{
    Cancellation, Fact, Replacement,
    index::{Index, PROJECT_BYTES},
};
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::Instant,
};

fn digest(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}
fn open(root: &Path, owner: &str) -> Option<Index> {
    let home = std::env::var_os("HYPER_WEB_CACHE_DIR")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|v| PathBuf::from(v).join(".cache")))?;
    if !home.is_absolute()
        || home
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return None;
    }
    let dir = home
        .join("hyper-web-lsp/v3")
        .join(format!("{:016x}", digest(owner)));
    let ancestor = dir.ancestors().find(|p| p.exists())?.canonicalize().ok()?;
    if ancestor.starts_with(root) {
        return None;
    }
    std::fs::create_dir_all(&dir).ok()?;
    let real = dir.canonicalize().ok()?;
    if real.starts_with(root) {
        return None;
    }
    let mut db = Index::open(&real, owner).ok()?;
    db.limit_bytes(PROJECT_BYTES).ok()?;
    Some(db)
}
fn extension(key: &str, value: Vec<u8>) -> Fact {
    Fact::Extension {
        provider: "web".into(),
        key: key.into(),
        value,
    }
}
#[derive(Default)]
pub struct Metrics {
    pub reused: usize,
    pub discarded: usize,
    pub parse_us: u128,
    pub storage_us: u128,
    pub active: bool,
}
/// Rebuild module bindings from current disk input. Never pass session overlays.
pub fn reconcile(
    root: &Path,
    p: &mut Project,
    inputs: impl Iterator<Item = (String, String)>,
    index_only: bool,
) -> Metrics {
    let start = Instant::now();
    let mut stats = Metrics::default();
    let owner = p.root.as_str().to_owned();
    let mut index = open(root, &owner);
    let snap = index.as_ref().and_then(|db| db.snapshot().ok());
    let rev = snap.as_ref().map_or(0, |s| s.revision);
    let manifest = format!("{owner}#web-files-v3");
    let previous: BTreeMap<String, u64> = snap
        .as_ref()
        .and_then(|s| s.get(&manifest).ok())
        .and_then(|facts| match facts.first()? {
            Fact::Extension { value, .. } => serde_json::from_slice(value).ok(),
            _ => None,
        })
        .unwrap_or_default();
    let mut next = BTreeMap::new();
    let mut changes = vec![];
    for (name, source_text) in inputs {
        let (path, text) = (name.as_str(), source_text.as_str());
        if path.ends_with(".json") || path.ends_with(".yaml") || snap.is_none() {
            let t = Instant::now();
            p.put(path, text);
            stats.parse_us += t.elapsed().as_micros();
            continue;
        }
        let source = digest((path, text));
        next.insert(path.to_owned(), source);
        let hit = previous.get(path) == Some(&source);
        if hit && index_only {
            stats.reused += 1;
            stats.discarded += 1;
            continue;
        }
        let uri = file_uri(p, path);
        let old = snap.as_ref().filter(|_| hit).and_then(|s| s.get(&uri).ok());
        if let Some(
            [
                Fact::Extension {
                    provider,
                    key,
                    value,
                },
            ],
        ) = old.as_deref()
            && provider == "web"
            && key == &format!("v1:{source}:{}", digest(value))
            && let Ok(file) = serde_json::from_slice::<File>(value)
        {
            p.snapshot = p.snapshot.wrapping_add(source);
            p.files.insert(path.into(), file.into());
            p.texts.insert(path.into(), text.into());
            stats.reused += 1;
        } else {
            let t = Instant::now();
            p.put(path, text);
            stats.parse_us += t.elapsed().as_micros();
            if let Some(file) = p.files.get(path)
                && let Ok(value) = serde_json::to_vec(&**file)
            {
                if index_only {
                    p.files.remove(path);
                    p.texts.remove(path);
                    stats.discarded += 1;
                }
                let key = format!("v1:{source}:{}", digest(&value));
                changes.push(Replacement {
                    uri,
                    facts: vec![extension(&key, value)],
                })
            }
        }
    }
    stats.active = snap.is_some();
    drop(snap);
    if let Some(db) = index.as_mut() {
        if next != previous {
            for path in previous.keys().filter(|path| !next.contains_key(*path)) {
                let uri = file_uri(p, path);
                changes.push(Replacement { uri, facts: vec![] })
            }
            changes.push(Replacement {
                uri: manifest,
                facts: vec![extension("files", serde_json::to_vec(&next).unwrap())],
            })
        }
        if !changes.is_empty() {
            stats.active = db.replace(rev, &changes, &Cancellation::default()).is_ok()
        }
    }
    stats.storage_us = start.elapsed().as_micros().saturating_sub(stats.parse_us);
    stats
}
fn file_uri(p: &Project, path: &str) -> String {
    let mut url = p.root.clone();
    url.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .extend(path.split('/'));
    url.into()
}
