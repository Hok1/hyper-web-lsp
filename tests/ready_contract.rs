//! Actual WebProvider and H1 delivery, synthetic authorized inventory. No disk or UI.
use hyper_lsp_core::{shared::Runtime, *};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

const ROOT: &str = "file:///fixture/";
const ORIGIN: &str = "file:///fixture/a.ts";
const TARGET: &str = "file:///fixture/z.ts";

struct Manifest {
    noise: usize,
    expired: AtomicBool,
    visits: AtomicUsize,
    enumerations: AtomicUsize,
    reads: Mutex<Vec<String>>,
}

impl shared::WorkspaceFiles for Manifest {
    fn current(&self) -> bool {
        !self.expired.load(SeqCst)
    }

    fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
        self.enumerations.fetch_add(1, SeqCst);
        let mut emit = |uri: &str| {
            self.visits.fetch_add(1, SeqCst);
            f(uri)
        };
        emit(ORIGIN)?;
        for i in 0..self.noise {
            emit(&format!("{ROOT}other{i:05}.ts"))?;
        }
        emit(TARGET)
    }

    fn read(&self, uri: &str) -> Result<Arc<str>> {
        self.reads.lock().unwrap().push(uri.to_owned());
        Ok(match uri {
            ORIGIN => "import { listUser } from './z';\nlistUser()",
            TARGET => "export function listUser() {}",
            _ => "export const unrelated = 1",
        }
        .into())
    }
}

fn probe(noise: usize) -> Vec<Vec<String>> {
    let files = Arc::new(Manifest {
        noise,
        expired: false.into(),
        visits: 0.into(),
        enumerations: 0.into(),
        reads: Mutex::default(),
    });
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let p = web
        .provider_with_files(rt.session("A").unwrap(), files.clone())
        .unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let q: Request = serde_json::from_value(json!({
        "contract":"H1","workspaceId":"W","revision":h.revision(),"requestId":"probe",
        "sessionId":"A","operation":"definition","document":{"uri":ORIGIN,"version":1},
        "position":{"line":1,"character":2}
    }))
    .unwrap();
    let mut work = Vec::new();
    for phase in ["initial", "repeat"] {
        let before = web.parses();
        let page = collect(&p, &h, &q, &Cancellation::default());
        assert_eq!(page.status, Status::Ok);
        assert!(page.complete && page.next_cursor.is_none());
        assert_eq!(page.revision, q.revision);
        let hit = page.direct(&q).unwrap();
        assert_eq!(hit.uri, TARGET);
        assert_eq!(hit.confidence, Confidence::Exact);
        assert_eq!(
            serde_json::to_value(hit.range).unwrap(),
            json!({
                "start":{"line":0,"character":16},"end":{"line":0,"character":24}
            })
        );
        let reads = std::mem::take(&mut *files.reads.lock().unwrap());
        let visited = files.visits.swap(0, SeqCst);
        let enumerations = files.enumerations.swap(0, SeqCst);
        let parsed = web.parses() - before;
        println!(
            "WebProvider synthetic {noise} {phase}: {visited} visited, {enumerations} enumerations, {parsed} parses, {reads:?}"
        );
        assert!(reads.iter().all(|uri| uri == ORIGIN || uri == TARGET));
        if enumerations > 0 || visited > 2 || (phase == "repeat" && parsed > 0) {
            println!(
                "::warning::Web {noise} {phase} NOT READY: legacy manifest work, not a sparse-ready pass"
            );
        }
        work.push(reads);
    }
    files.expired.store(true, SeqCst);
    let stale = collect(&p, &h, &q, &Cancellation::default());
    assert_eq!(stale.status, Status::Stale);
    assert!(!stale.complete && stale.items.is_empty() && stale.next_cursor.is_none());
    assert!(files.reads.lock().unwrap().is_empty());
    work
}

#[test]
#[ignore = "executed explicitly in the Windows architecture step"]
fn paired_web_definition_and_expired_authority() {
    assert_eq!(probe(100), probe(10_000));
}
