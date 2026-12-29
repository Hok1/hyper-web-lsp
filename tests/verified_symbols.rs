#![cfg(all(windows, feature = "persistent"))]
use hyper_lsp_core::{
    shared::{Runtime, WorkspaceFiles},
    *,
};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

const ROOT: &str = "file:///fixture/";
const API: &str = "file:///fixture/z.js";
const VIEW: &str = "file:///fixture/a.vue";
const API_TEXT: &str = include_str!("fixtures/ruoyi/src/api/system/user.js");
const VIEW_TEXT: &str = include_str!("fixtures/ruoyi/src/views/system/user/index.vue");
const OTHER: &str = "export const other=1";
struct Files {
    paths: Vec<String>,
    visits: AtomicUsize,
    noise_reads: AtomicUsize,
    expired: AtomicBool,
}
impl Files {
    fn source(uri: &str) -> &'static str {
        match uri {
            API => API_TEXT,
            VIEW => VIEW_TEXT,
            _ => OTHER,
        }
    }
}
impl WorkspaceFiles for Files {
    fn current(&self) -> bool {
        !self.expired.load(SeqCst)
    }
    fn trusted_epoch(&self) -> Option<u64> {
        self.current().then_some(1)
    }
    fn authorized_digest(&self, u: &str, epoch: u64) -> Result<Option<[u8; 32]>> {
        if Some(epoch) != self.trusted_epoch() {
            return Err(Error::Stale);
        }
        // SHA-256 of the exact checked-in fixture bytes and synthetic OTHER.
        Ok(Some(match u {
            API => [
                37, 129, 195, 34, 162, 209, 46, 19, 94, 100, 27, 54, 148, 97, 117, 62, 79, 147, 81,
                167, 183, 113, 78, 42, 130, 56, 86, 153, 111, 27, 185, 12,
            ],
            VIEW => [
                144, 168, 135, 202, 1, 41, 242, 113, 35, 92, 193, 135, 155, 16, 64, 82, 255, 8,
                171, 253, 127, 247, 24, 1, 31, 78, 196, 99, 112, 240, 65, 126,
            ],
            _ => [
                42, 31, 107, 57, 252, 84, 95, 101, 64, 17, 24, 65, 137, 175, 78, 164, 78, 150, 7,
                120, 5, 176, 230, 247, 163, 44, 47, 19, 210, 19, 211, 81,
            ],
        }))
    }
    fn visit(&self, c: &Cancellation, emit: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
        for u in &self.paths {
            if c.cancelled() {
                return Err(Error::Cancelled);
            }
            self.visits.fetch_add(1, SeqCst);
            emit(u)?;
        }
        Ok(())
    }
    fn read(&self, u: &str) -> Result<Arc<str>> {
        if u != API && u != VIEW {
            self.noise_reads.fetch_add(1, SeqCst);
        }
        Ok(Self::source(u).into())
    }
}

#[test]
fn change_symbol_search_without_revisiting_unrelated_files() {
    check(100);
}
fn check(noise: usize) {
    let dir = std::env::temp_dir().join(format!(
        "web-verified-{noise}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let mut paths = vec![VIEW.to_owned()];
    paths.extend((0..noise).map(|i| format!("{ROOT}other{i:05}.ts")));
    paths.push(API.into());
    let files = Arc::new(Files {
        paths,
        visits: 0.into(),
        noise_reads: 0.into(),
        expired: false.into(),
    });
    let c = Cancellation::default();
    for round in 0..2 {
        let budget = Arc::new(Budget::new(32_000_000));
        let rt = Runtime::open_managed("W", ROOT, budget.clone(), &dir, 0).unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
        let s = rt.session("A").unwrap();
        if round == 0 {
            for batch in files.paths.chunks(32) {
                rt.apply(
                    &batch
                        .iter()
                        .map(|u| Change::Saved {
                            uri: u.clone(),
                            text: Files::source(u).into(),
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                let views = batch
                    .iter()
                    .map(|u| s.view(web.spec(), u).unwrap())
                    .collect::<Vec<_>>();
                s.facts_batch(&views, &c).unwrap();
                rt.release_saved(
                    &s,
                    s.handle().revision(),
                    &batch.iter().map(String::as_str).collect::<Vec<_>>(),
                    &c,
                )
                .unwrap();
            }
        }
        let p = web.provider_with_files(s, files.clone()).unwrap();
        let h = p.attach("W", json!({}), 1_000_000).unwrap();
        let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"requestId":"q","sessionId":"A","operation":"workspaceSymbol","query":"LiStUsEr","limit":100})).unwrap();
        let parsed = web.parses();
        let first = collect(&p, &h, &q, &c);
        assert!(
            first.items.iter().any(|item| item.uri == API
                && item.name == "listUser"
                && item.range.start.line == 4
                && item.range.start.character == 16),
            "{first:?}"
        );
        files.visits.store(0, SeqCst);
        files.noise_reads.store(0, SeqCst);
        q.query = Some("andleQuer".into());
        let next = collect(&p, &h, &q, &c);
        assert!(
            next.items.iter().any(|item| item.uri == VIEW
                && item.name == "handleQuery"
                && item.range.start.line == 282),
            "{next:?}"
        );
        assert_eq!(files.visits.load(SeqCst), 0);
        assert_eq!(files.noise_reads.load(SeqCst), 0);
        assert_eq!(web.parses(), parsed);
        let stop = Cancellation::default();
        stop.cancel();
        assert_eq!(collect(&p, &h, &q, &stop).status, Status::Cancelled);
        files.expired.store(true, SeqCst);
        let stale = collect(&p, &h, &q, &c);
        assert!(!stale.complete && stale.items.is_empty());
        files.expired.store(false, SeqCst);
        p.release(&h, None, "end");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
