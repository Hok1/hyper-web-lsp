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
const EARLY: &str = "file:///fixture/b.ts";
const LATE: &str = "file:///fixture/%E4%B8%AD.ts";
const GAP: &str = "file:///fixture/broken.ts";

const ENTRY: &str = "file:///fixture/entry.ts";
const BRIDGE: &str = "file:///fixture/bridge.ts";
const SERVICE: &str = "file:///fixture/service.ts";
const CLIENT: &str = "file:///fixture/client.ts";
const DECOY: &str = "file:///fixture/decoy.ts";
const CONFIG: &str = "file:///fixture/tsconfig.json";
const STAR: &str = "file:///fixture/star.ts";
const CONSUMER: &str = "file:///fixture/consumer.ts";
const DUP: &str = "file:///fixture/dup.ts";
fn declarations() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        (0..113)
            .map(|i| format!("/*🚀*/export function Äpfel{i}(){{}}\r\n"))
            .collect()
    })
}

struct Files {
    paths: Vec<String>,
    visits: AtomicUsize,
    noise_reads: AtomicUsize,
    expired: AtomicBool,
}
impl Files {
    fn source(uri: &str) -> &'static str {
        match uri {
            ENTRY => "import { fetchUser as load } from './bridge';\nload(); load();",
            BRIDGE => "export { getUser as fetchUser } from './service'",
            SERVICE => "export interface Api {}\nexport function getUser() {}",
            CLIENT => {
                "import type { Api as Remote } from './service';\nclass Live implements Remote {}"
            }
            DECOY => {
                "export function getUser() {}\ngetUser(); interface Api {} class Fake implements Api {}"
            }
            CONFIG => {
                "{\"compilerOptions\":{\"paths\":{\"@/*\":[\"*\"],\"both\":[\"service\",\"decoy\"]}}}"
            }
            STAR => "export * from './bridge'",
            CONSUMER => "import { fetchUser as call } from '@/star';\ncall()",
            DUP => "import {getUser} from 'both';\ngetUser()",
            API => API_TEXT,
            EARLY | LATE => declarations(),
            GAP => "function (",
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
            EARLY | LATE => [
                90, 74, 137, 109, 75, 158, 15, 10, 105, 48, 172, 164, 185, 221, 124, 124, 110, 204,
                190, 46, 201, 61, 173, 183, 57, 104, 45, 31, 83, 108, 115, 87,
            ],
            GAP => [
                72, 195, 147, 91, 76, 197, 132, 37, 131, 167, 130, 32, 158, 253, 180, 137, 153, 97,
                49, 64, 86, 68, 199, 78, 28, 3, 118, 50, 18, 233, 28, 244,
            ],
            ENTRY => [
                176, 74, 77, 36, 22, 36, 46, 104, 118, 24, 52, 6, 105, 223, 116, 163, 167, 148,
                126, 207, 71, 167, 55, 117, 246, 77, 251, 180, 57, 145, 250, 169,
            ],
            BRIDGE => [
                127, 135, 30, 250, 38, 37, 6, 170, 65, 73, 49, 168, 66, 243, 232, 115, 95, 120,
                230, 162, 180, 4, 63, 127, 5, 218, 22, 204, 10, 74, 51, 45,
            ],
            SERVICE => [
                60, 84, 55, 58, 21, 55, 216, 186, 170, 109, 98, 74, 40, 55, 82, 35, 16, 24, 194,
                83, 119, 92, 250, 229, 11, 174, 103, 189, 107, 97, 212, 1,
            ],
            CLIENT => [
                62, 66, 39, 45, 64, 63, 227, 223, 50, 221, 19, 179, 90, 168, 254, 206, 23, 235, 15,
                144, 179, 239, 134, 59, 30, 244, 111, 15, 161, 61, 72, 206,
            ],
            DECOY => [
                232, 138, 54, 89, 81, 168, 252, 166, 233, 82, 89, 205, 33, 53, 57, 157, 209, 219,
                112, 246, 129, 113, 241, 4, 108, 72, 142, 52, 168, 155, 35, 59,
            ],
            CONFIG => [
                253, 40, 60, 37, 190, 135, 236, 50, 31, 100, 222, 28, 142, 198, 84, 253, 107, 223,
                16, 88, 196, 119, 191, 208, 159, 22, 211, 109, 57, 189, 34, 57,
            ],
            STAR => [
                131, 86, 76, 57, 96, 88, 254, 106, 167, 206, 229, 167, 203, 234, 182, 123, 218, 54,
                202, 10, 147, 132, 34, 148, 112, 218, 216, 241, 150, 240, 0, 116,
            ],
            CONSUMER => [
                96, 182, 41, 205, 132, 235, 134, 218, 210, 143, 45, 110, 240, 133, 0, 159, 175,
                148, 227, 242, 226, 4, 81, 167, 234, 92, 97, 228, 213, 67, 173, 12,
            ],
            DUP => [
                177, 76, 176, 124, 204, 138, 104, 99, 109, 92, 250, 166, 202, 244, 60, 44, 113,
                105, 40, 35, 203, 83, 206, 200, 189, 251, 138, 61, 10, 210, 61, 29,
            ],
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
        if u.starts_with("file:///fixture/other") {
            self.noise_reads.fetch_add(1, SeqCst);
        }
        Ok(Self::source(u).into())
    }
}

#[test]
fn change_symbol_search_without_revisiting_unrelated_files() {
    check(100);
}
#[test]
#[ignore = "paired persistent coverage diagnostic"]
fn verified_ten_thousand() {
    check(10_000);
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
    let mut paths = vec![
        LATE.to_owned(),
        ENTRY.into(),
        BRIDGE.into(),
        SERVICE.into(),
        CLIENT.into(),
        DECOY.into(),
        CONFIG.into(),
        STAR.into(),
        CONSUMER.into(),
        DUP.into(),
        VIEW.to_owned(),
        EARLY.to_owned(),
        GAP.to_owned(),
    ];
    paths.extend((0..noise).map(|i| format!("{ROOT}other{i:05}.ts")));
    paths.push(API.into());
    paths.sort();
    let files = Arc::new(Files {
        paths,
        visits: 0.into(),
        noise_reads: 0.into(),
        expired: false.into(),
    });
    let c = Cancellation::default();
    for round in 0..2 {
        files.expired.store(false, SeqCst);
        let budget = Arc::new(Budget::new(32_000_000));
        let rt = Runtime::open_managed("W", ROOT, budget.clone(), &dir, 0).unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
        let s = rt.session("A").unwrap();
        if round == 0 {
            let members: Vec<_> = files
                .paths
                .iter()
                .filter(|u| u.as_str() != CONFIG)
                .cloned()
                .collect();
            for batch in members.chunks(32) {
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
        let now = std::time::Instant::now();
        let first = collect(&p, &h, &q, &c);
        assert!(
            first.items.iter().any(|item| item.uri == API
                && item.name == "listUser"
                && item.range.start.line == 4
                && item.range.start.character == 16),
            "{first:?}"
        );
        let cold = now.elapsed();
        files.visits.store(0, SeqCst);
        files.noise_reads.store(0, SeqCst);
        q.query = Some("andleQuer".into());
        let now = std::time::Instant::now();
        let next = collect(&p, &h, &q, &c);
        assert!(
            next.items.iter().any(|item| item.uri == VIEW
                && item.name == "handleQuery"
                && item.range.start.line == 282),
            "{next:?}"
        );
        eprintln!(
            "verified noise={noise} round={round} cold={cold:?} changed_term={:?} database={} peak_leases={} parses={parsed}",
            now.elapsed(),
            rt.cache_stats().unwrap().database_bytes,
            budget.peak()
        );
        assert_eq!(files.visits.load(SeqCst), 0);
        assert_eq!(files.noise_reads.load(SeqCst), 0);
        assert_eq!(web.parses(), parsed);
        for (limit, term) in [(100, "ä"), (150, "PfEL")] {
            q.query = Some(term.into());
            q.limit = Some(limit);
            q.cursor = None;
            let mut found = vec![];
            loop {
                let page = collect(&p, &h, &q, &c);
                assert_eq!(page.status, Status::Partial);
                assert!(!page.complete && page.reason.is_some());
                found.extend(page.items);
                assert!(found.len() <= 226);
                let Some(cursor) = page.next_cursor else {
                    break;
                };
                q.cursor = Some(cursor);
                let mut wrong = q.clone();
                wrong.query = Some("another".into());
                assert_eq!(collect(&p, &h, &wrong, &c).status, Status::Stale);
            }
            assert_eq!(found.len(), 226);
            for (i, item) in found.iter().enumerate() {
                assert_eq!(item.uri, if i < 113 { EARLY } else { LATE });
                assert_eq!(item.name, format!("Äpfel{}", i % 113));
                assert_eq!(item.kind, "function");
                assert_eq!(item.range.start.line, (i % 113) as u32);
                assert_eq!(item.range.start.character, 22);
                assert_eq!(
                    item.range.end.character,
                    22 + item.name.encode_utf16().count() as u32
                );
            }
        }
        assert_eq!(files.visits.load(SeqCst), 0);
        assert_eq!(web.parses(), parsed);
        let mut nav: Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"requestId":"n","sessionId":"A","operation":"definition","document":{"uri":ENTRY,"version":1},"position":{"line":1,"character":1},"limit":1})).unwrap();
        let original = nav.clone();
        let start = std::time::Instant::now();
        let hit = collect(&p, &h, &nav, &c);
        assert_eq!(
            hit.direct(&nav).map(|it| it.uri.as_str()),
            Some(SERVICE),
            "{hit:?}"
        );
        let definition = start.elapsed();
        nav.operation = Operation::References;
        nav.include_declaration = Some(false);
        let mut uses = vec![];
        loop {
            let page = collect(&p, &h, &nav, &c);
            assert_eq!(page.status, Status::Partial, "{page:?}");
            assert!(!page.complete);
            uses.extend(page.items);
            nav.cursor = page.next_cursor;
            if nav.cursor.is_none() {
                break;
            }
            if uses.len() == 1 {
                let mut wrong = nav.clone();
                wrong.include_declaration = Some(true);
                assert_eq!(collect(&p, &h, &wrong, &c).status, Status::Stale);
            }
        }
        assert_eq!(
            uses.iter()
                .filter(|x| x.uri == ENTRY && x.range.start.line == 1)
                .map(|x| x.range.start.character)
                .collect::<Vec<_>>(),
            [0, 8],
            "{uses:?}"
        );
        assert!(uses.iter().all(|x| x.uri != DECOY));
        assert!(
            uses.iter()
                .any(|x| x.uri == CONSUMER && x.range.start.line == 1),
            "{uses:?}"
        );
        assert!(!uses.iter().any(|x| x.uri == DUP));
        nav.operation = Operation::Implementation;
        nav.include_declaration = None;
        nav.document.as_mut().unwrap().uri = SERVICE.into();
        nav.position = Some(Position {
            line: 0,
            character: 18,
        });
        let imp = collect(&p, &h, &nav, &c);
        assert_eq!(imp.status, Status::Partial, "{imp:?}");
        assert_eq!(imp.items.len(), 1, "{imp:?}");
        assert_eq!(imp.items[0].uri, CLIENT);
        println!(
            "navigation noise={noise} round={round} def={definition:?} total={:?} visits={} unrelated={} parses={}",
            start.elapsed(),
            files.visits.load(SeqCst),
            files.noise_reads.load(SeqCst),
            web.parses() - parsed
        );
        assert_eq!(files.visits.load(SeqCst), 0);
        assert_eq!(files.noise_reads.load(SeqCst), 0);
        assert_eq!(web.parses(), parsed);
        let mut conflict = original.clone();
        conflict.document.as_mut().unwrap().uri = DUP.into();
        let ambiguous = collect(&p, &h, &conflict, &c);
        assert_eq!(ambiguous.status, Status::Partial, "{ambiguous:?}");
        assert!(ambiguous.direct(&conflict).is_none());
        assert_eq!(ambiguous.items.len(), 1);
        assert!(ambiguous.next_cursor.is_some());
        conflict.cursor = ambiguous.next_cursor;
        let tail = collect(&p, &h, &conflict, &c);
        assert!(tail.next_cursor.is_none());
        assert_eq!(tail.status, Status::Partial);
        assert_eq!(tail.items.len(), 1);
        assert_ne!(tail.items[0].uri, ambiguous.items[0].uri);
        if noise == 100 {
            let mut full = hyper_web_lsp::Project::default();
            for u in &files.paths {
                let path = full.relative(u).unwrap();
                full.put(&path, Files::source(u));
            }
            let mut reference = original.clone();
            reference.operation = Operation::References;
            reference.include_declaration = Some(false);
            reference.limit = Some(200);
            let all = full.query(&json!(reference), false);
            let expected: Page = serde_json::from_value(all).unwrap();
            assert_eq!(expected.items, uses);
        }
        let stop = Cancellation::default();
        stop.cancel();
        assert_eq!(collect(&p, &h, &q, &stop).status, Status::Cancelled);
        assert_eq!(collect(&p, &h, &original, &stop).status, Status::Cancelled);
        files.expired.store(true, SeqCst);
        let revoked = collect(&p, &h, &original, &c);
        assert!(!revoked.complete && revoked.items.is_empty());
        let stale = collect(&p, &h, &q, &c);
        assert!(!stale.complete && stale.items.is_empty());

        p.release(&h, None, "end");
        drop((h, p, rt));
        assert_eq!(budget.in_use(), 0);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
