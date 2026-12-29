//! Saved file-local workspace symbols. No project decisions are persisted here.
use super::*;
use shared::{CandidateQuery, CandidateScope, FactWriter, Projected, ProjectionRole};
use std::collections::{BTreeMap, BTreeSet};

mod navigation;

pub(super) struct Coverage {
    proof: CandidateScope,
    paths: BTreeSet<String>,
    configs: Vec<String>,
    declarations: bool,
    snapshot: u64,
    _charges: Vec<Lease>,
}

const MARKER: &str = "names/v1/web";
const GAP: &str = "!";
type Row = (String, String, Range);

pub(super) fn write(
    file: &crate::File,
    text: &str,
    out: &mut FactWriter<'_>,
    c: &Cancellation,
) -> Result<()> {
    if !out.wants_candidate_keys() {
        return Ok(());
    }
    let bytes = file
        .symbols
        .iter()
        .map(|(name, kind, ..)| name.len() + kind.len())
        .sum::<usize>();
    let _rows = out.scratch(
        std::mem::size_of::<Row>() * file.symbols.len() + bytes + MARKER.len() + GAP.len(),
    )?;
    let mut rows = Vec::with_capacity(file.symbols.len());
    let mut keys = vec![MARKER.to_owned()];
    if file.incomplete {
        keys.push(format!("{MARKER}:{GAP}"))
    }
    let _keys = out.scratch(
        (file.symbols.len() + keys.len()) * (std::mem::size_of::<String>() + MARKER.len() + 1)
            + bytes * 4,
    )?;
    // Declaration order usually follows source order. Vue fragments may
    // restart earlier, in which case recompute only the displaced position.
    let mut offset = 0;
    let mut pos = Position {
        line: 0,
        character: 0,
    };
    let mut locate = |at: usize| -> Result<Position> {
        if at < offset {
            pos = position(text, at)?;
        } else {
            let delta = position(&text[offset..], at - offset)?;
            pos.line += delta.line;
            if delta.line == 0 {
                pos.character += delta.character;
            } else {
                pos.character = delta.character;
            }
        }
        offset = at;
        Ok(pos)
    };
    for (name, kind, start, _) in &file.symbols {
        if c.cancelled() {
            return Err(Error::Cancelled);
        }
        keys.push(format!("{MARKER}:{}", name.to_lowercase()));
        rows.push((
            name,
            kind,
            Range {
                start: locate(*start)?,
                end: locate(*start + name.len())?,
            },
        ));
    }
    // Reference binding can cross a rename in either an import or
    // an export. Index the input spelling, including synthetic default.
    let words = file.words.iter().map(|(_, w)| w).chain(
        file.imports
            .values()
            .chain(file.exports.values())
            .map(|(_, w)| w),
    );
    let charge = words
        .clone()
        .map(|w| w.len() + std::mem::size_of::<String>() + "w:".len())
        .sum::<usize>();
    let _words = out.scratch(charge.max(1))?;
    for word in words {
        if c.cancelled() {
            return Err(Error::Cancelled);
        }
        keys.push(format!("w:{word}"));
    }
    if !file.implements.is_empty() {
        keys.push("implements".into())
    }
    keys.sort_unstable();
    keys.dedup();
    out.candidate_keys(&keys)?;
    let value = (file.incomplete, rows);
    let mut size = super::shared_web::Count(0);
    serde_json::to_writer(&mut size, &value).map_err(|_| Error::Invalid)?;
    let _lease = out.scratch(size.0)?;
    let mut encoded = Vec::with_capacity(size.0);
    serde_json::to_writer(&mut encoded, &value).map_err(|_| Error::Invalid)?;
    out.candidate_section(MARKER, &encoded)
}

impl WebProvider {
    fn scope(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
        id: &shared::Analysis,
        generation: u64,
    ) -> Result<Option<Arc<Coverage>>> {
        if let Some(scope) = self.cache.lock().unwrap().symbols.clone() {
            return Ok(Some(scope));
        }
        let project = Project::at(self.root.clone().ok_or(Error::Invalid)?);
        let mut paths = BTreeSet::new();
        let mut configs = Vec::new();
        let mut declarations = false;
        let mut charges = Vec::new();
        let mut snapshot = 0u64;
        let Some(proof) = h.prepare_section(&r.session_id, id, MARKER, c, &mut |uri, hash| {
            let path = project.relative(uri).ok_or(Error::Denied)?;
            if project.file_url(&path).as_str() != uri {
                return Ok(ProjectionRole::Unknown);
            }
            snapshot = snapshot.wrapping_add(self.cursor_key.hash_one((uri, hash, generation)));
            charges.push(h.reserve(path.len() + std::mem::size_of::<(String, Lease)>() * 2)?);
            if matches!(
                path.rsplit('/').next(),
                Some("tsconfig.json" | "package.json" | "vite.config.js" | "vite.config.ts")
            ) || path == "pnpm-workspace.yaml"
            {
                configs.push(path.clone());
            }
            // A declaration input can enter via an arbitrary import. Only a
            // verified comment-only reference file has no rows or parse gap.
            if path.ends_with(".d.ts") {
                declarations = true;
                let snap = h.read(&r.session_id, uri)?;
                return Ok(
                    if snap.revision == r.revision
                        && snap
                            .text
                            .split(['\r', '\n', '\u{2028}', '\u{2029}'])
                            .all(|s| s.trim().is_empty() || s.starts_with("///"))
                    {
                        ProjectionRole::VerifiedContext
                    } else {
                        ProjectionRole::Unknown
                    },
                );
            }
            // Project::put stores these as configuration only. Without
            // declaration inputs workspace symbols never resolve modules.
            if matches!(
                path.rsplit('/').next(),
                Some("package.json" | "tsconfig.json")
            ) || path == "pnpm-workspace.yaml"
            {
                return Ok(ProjectionRole::VerifiedContext);
            }
            Ok(
                if matches!(
                    path.rsplit('.').next(),
                    Some("ts" | "tsx" | "js" | "jsx" | "vue")
                ) {
                    paths.insert(path);
                    ProjectionRole::Member
                } else {
                    ProjectionRole::Unknown
                },
            )
        })?
        else {
            return Ok(None);
        };
        let mut cache = self.cache.lock().unwrap();
        if cache.generation != generation {
            return Err(Error::Stale);
        }
        let scope = Arc::new(Coverage {
            proof,
            paths,
            configs,
            declarations,
            snapshot,
            _charges: charges,
        });
        cache.symbols = Some(scope.clone());
        Ok(Some(scope))
    }

    pub(super) fn projected_symbols(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
    ) -> Result<Option<Value>> {
        let Some(binding) = &self.shared else {
            return Ok(None);
        };
        if !self.require_manifest || r.document.is_some() || r.contract != "H1" {
            return Ok(None);
        }
        let generation = self.cache.lock().unwrap().generation;
        let id = &binding.spec;
        let Some(scope) = self.scope(h, r, c, id, generation)? else {
            return Ok(None);
        };
        let needle = r.query.as_deref().unwrap_or("").to_lowercase();
        let keys = [needle.clone(), GAP.to_owned()];
        let query = CandidateQuery {
            session: &r.session_id,
            revision: r.revision,
            analysis: id,
            proven_keys: Some(&keys),
        };
        let Some(mut plan) = h.plan_names(&scope.proof, MARKER, query, c)? else {
            return Ok(None);
        };
        let mut identity = r.clone();
        identity.cursor = None;
        identity.request_id.clear();
        let stamp = serde_json::to_vec(&identity).map_err(|_| Error::Invalid)?;
        let cursor = |key: &(String, usize)| {
            format!(
                "ws:{:016x}:{}:{}",
                self.cursor_key.hash_one((&stamp, generation, key)),
                key.1,
                key.0
            )
        };
        // A mismatched cursor is stale for this request only. It cannot retire the shared proof.
        let after = if let Some(raw) = &r.cursor {
            let mut parts = raw.splitn(4, ':').skip(2);
            let i = parts
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or(Error::Conflict)?;
            let key = (parts.next().ok_or(Error::Conflict)?.to_string(), i);
            if cursor(&key) != *raw {
                return Err(Error::Conflict);
            }
            Some(key)
        } else {
            None
        };
        let limit = r.limit.unwrap_or(50).clamp(1, 200);
        let project = Project::at(self.root.clone().ok_or(Error::Invalid)?);
        // H1 sorts decoded paths, Core sorts encoded URIs. Keep only the
        // smallest page after the authenticated (path, declaration ordinal).
        let mut page = BTreeMap::new();
        let mut gap = false;
        let mut more = false;
        while h.next_section(&scope.proof, &mut plan, c, &mut |uri, part| {
            let Projected::Saved(bytes) = part else {
                return Err(Error::Unavailable);
            };
            let _decode = h.reserve(bytes.len().saturating_mul(4))?;
            let (partial, rows): (bool, Vec<Row>) =
                serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
            gap |= partial;
            let path = project.relative(uri).ok_or(Error::Denied)?;
            for (i, (name, kind, range)) in rows.into_iter().enumerate() {
                if c.cancelled() {
                    return Err(Error::Cancelled);
                }
                if !name.to_lowercase().contains(&needle) {
                    continue;
                }
                let key = (path.clone(), i);
                if after.as_ref().is_some_and(|a| key <= *a) {
                    continue;
                }
                if page.len() == limit {
                    more = true;
                    if page.last_key_value().is_some_and(|(last, _)| *last < key) {
                        continue;
                    }
                    page.pop_last();
                }
                let lease = h.reserve(
                    uri.len() + name.len() + kind.len() + path.len() + std::mem::size_of::<Item>(),
                )?;
                let item = Item {
                    uri: uri.into(),
                    name,
                    kind,
                    range,
                    provider_id: "web".into(),
                    confidence: Confidence::Exact,
                    detail: None,
                    symbol_id: None,
                    parent_symbol_id: None,
                    reason: None,
                };
                page.insert(key, (item, lease));
            }
            Ok(())
        })? {}
        if c.cancelled() {
            return Err(Error::Cancelled);
        }
        if h.revision() != r.revision || generation != self.cache.lock().unwrap().generation {
            return Err(Error::Stale);
        }
        let next = if more {
            page.last_key_value().map(|(key, _)| cursor(key))
        } else {
            None
        };
        let mut result = r.page(
            if gap { Status::Partial } else { Status::Ok },
            page.into_values().map(|(item, _)| item).collect(),
        );
        if gap {
            result.reason = Some(crate::adapter::GAP_REASON.into())
        }
        result.next_cursor = next;
        serde_json::to_value(result)
            .map(Some)
            .map_err(|_| Error::Invalid)
    }
}
