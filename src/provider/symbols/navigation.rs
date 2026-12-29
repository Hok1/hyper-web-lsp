use super::*;
use shared_web::Binding;
type Answer<T> = std::result::Result<T, Status>;

impl WebProvider {
    pub(in crate::provider) fn navigation_scope(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
        generation: u64,
    ) -> Answer<Option<Arc<Coverage>>> {
        let (Some(binding), Some(doc), Some(_)) = (&self.shared, &r.document, r.position) else {
            return Ok(None);
        };
        if !self.require_manifest
            || !matches!(
                r.operation,
                Operation::Definition | Operation::References | Operation::Implementation
            )
        {
            return Ok(None);
        }
        let p = Project::at(self.root.clone().ok_or(Status::Error)?);
        let Some(path) = p.relative(&doc.uri) else {
            return Ok(None);
        };
        if p.file_url(&path).as_str() != doc.uri {
            return Ok(None);
        }
        match self.scope(h, r, c, &binding.spec, generation) {
            Ok(Some(s)) if !s.declarations && s.paths.contains(&path) => Ok(Some(s)),
            Err(Error::Stale | Error::Denied) => {
                self.cache.lock().unwrap().symbols = None;
                Err(Status::Stale)
            }
            Err(Error::Cancelled) => Err(Status::Cancelled),
            _ => Ok(None),
        }
    }
}

impl Coverage {
    pub(in crate::provider) fn navigate(
        &self,
        h: &Handle,
        r: &Request,
        c: &Cancellation,
        id: &shared::Analysis,
        project: &mut Project,
        mut read: impl FnMut(&mut Project, &str, &str) -> Answer<()>,
    ) -> Answer<Option<Value>> {
        let doc = r.document.as_ref().ok_or(Status::Error)?;
        let at = r.position.ok_or(Status::Error)?;
        let origin = project.relative(&doc.uri).ok_or(Status::Error)?;
        let check = || {
            h.plan_projection(
                &self.proof,
                MARKER,
                CandidateQuery {
                    session: &r.session_id,
                    revision: r.revision,
                    analysis: id,
                    proven_keys: None,
                },
                c,
            )
            .map_err(Binding::fact_error)?;
            Ok(())
        };
        check()?;
        let mut load = |p: &mut Project, key: &str| {
            if p.files.contains_key(key) {
                return Ok(());
            }
            let uri = p.file_url(key);
            read(p, key, uri.as_str())
        };
        for path in &self.configs {
            load(project, path)?;
        }
        load(project, &origin)?;
        let demand = crate::Demand {
            paths: &self.paths,
            missing: Default::default(),
        };
        let cancelled = || c.cancelled();
        let mut terms = Vec::new();
        if r.operation == Operation::References {
            // Select on the declaration spelling, never the local import alias.
            loop {
                let mut trace = crate::Resolution {
                    demand: Some(&demand),
                    cancelled: Some(&cancelled),
                    ..Default::default()
                };
                let hits = project.definition_with_trace(
                    &origin,
                    at.line as usize,
                    at.character as usize,
                    &mut trace,
                );
                if c.cancelled() {
                    return Err(Status::Cancelled);
                }
                let missing = demand.missing.take();
                if missing.is_empty() {
                    if let [hit] = hits.as_slice()
                        && let Some(name) = hit["name"].as_str()
                    {
                        terms.push(name.to_owned())
                    }
                    break;
                }
                for path in missing {
                    load(project, &path)?;
                }
            }
        }
        // The original verifier also reports a project-wide syntax gap
        // on a miss. Include these even when no declaration matches.
        let mut keys = Vec::new();
        if r.operation != Operation::Definition {
            keys.push(format!("{MARKER}:{GAP}"))
        }
        if r.operation == Operation::Implementation {
            keys.push("implements".to_owned())
        }
        let mut seen = BTreeSet::new();

        while !keys.is_empty() || !terms.is_empty() {
            for name in terms.drain(..) {
                if seen.insert(name.clone()) {
                    keys.push(format!("w:{name}"))
                }
            }
            if keys.is_empty() {
                break;
            }
            let q = CandidateQuery {
                session: &r.session_id,
                revision: r.revision,
                analysis: id,
                proven_keys: Some(&keys),
            };
            let Some(mut plan) = h
                .plan_projection(&self.proof, MARKER, q, c)
                .map_err(Binding::fact_error)?
            else {
                return Ok(None);
            };
            keys.clear();
            let mut candidates = BTreeSet::new();
            loop {
                let mut hit = None;
                let more = h
                    .next_section(&self.proof, &mut plan, c, &mut |uri, _| {
                        hit = Some(project.relative(uri).ok_or(Error::Denied)?);
                        Ok(())
                    })
                    .map_err(Binding::fact_error)?;
                if let Some(path) = hit {
                    load(project, &path)?;
                    candidates.insert(path);
                }
                if !more {
                    break;
                }
            }
            if r.operation == Operation::References {
                // Propagate renamed imports, local exports and barrel aliases.
                // Stars preserve spelling. Cycles stop at a previously seen name.
                for path in &candidates {
                    if c.cancelled() {
                        return Err(Status::Cancelled);
                    }
                    let f = &project.files[path];
                    for (local, (_, external)) in f.imports.iter().chain(&f.exports) {
                        if seen.contains(external) && !seen.contains(local) {
                            terms.push(local.clone());
                        }
                    }
                }
            }
        }
        let q = serde_json::to_value(r).map_err(|_| Status::Error)?;
        loop {
            // Cursor identity covers every authorized digest, even files
            // not needed to verify a particular page.
            project.snapshot = self.snapshot;
            let page = project.query_demand(&q, &cancelled, Some(&demand));
            if c.cancelled() {
                return Err(Status::Cancelled);
            }
            let missing = demand.missing.take();
            if missing.is_empty() {
                check()?;
                return Ok(Some(page));
            }
            for path in missing {
                load(project, &path)?;
            }
        }
    }
}
