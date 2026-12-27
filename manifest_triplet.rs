#![cfg(all(windows, feature = "persistent"))]
use hyper_lsp_core::{
    editor::{Action, Editor, Entry},
    shared::{Runtime, WorkspaceFiles},
    *,
};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::SeqCst},
};
const ROOT: &str = "file:///fixture/";
const API: &str = "file:///fixture/api.ts";
const APP: &str = "file:///fixture/app.ts";
const CODE: &str =
    "import { getUser } from './api';\r\n/*😀*/ const user = getUser();\r\nuser.tag;";
fn source(name: &str, lines: usize) -> Arc<str> {
    format!("{}export interface Model {{ tag{name}:string }}\r\nexport function getUser():Model {{fetch('/{name}'); throw 1}}","\r\n".repeat(lines)).into()
}
struct Files {
    disk: Arc<str>,
    valid: AtomicBool,
}
impl WorkspaceFiles for Files {
    fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
        f(API)?;
        f(APP)
    }
    fn read(&self, u: &str) -> Result<Arc<str>> {
        match u {
            API => Ok(self.disk.clone()),
            APP => Ok(CODE.into()),
            _ => Err(Error::Denied),
        }
    }
    fn current(&self) -> bool {
        self.valid.load(SeqCst)
    }
}
#[test]
fn bound_editor_navigation_and_routes_isolate_equal_version_drafts_and_reopen_clean() {
    let dir = std::env::temp_dir().join(format!("web-triplet-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    for round in 0..3 {
        let budget = Arc::new(Budget::new(12_000_000));
        let rt = Runtime::open_cached("W", ROOT, budget.clone(), &dir, 4_000_000).unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 1_000_000).unwrap();
        let saved = if round == 2 { "Changed" } else { "Clean" };
        let a = rt.session("A").unwrap();
        let b = rt.session("B").unwrap();
        let clean = rt.session("C").unwrap();
        if round == 0 {
            rt.apply(&[("A", 1), ("B", 2)].map(|(id, n)| Change::Edit {
                session: id.into(),
                document: Document {
                    uri: API.into(),
                    version: 1,
                },
                text: source(id, n),
            }))
            .unwrap();
        }
        for (s, session, n) in [("A", a, 1), ("B", b, 2), ("C", clean, 3)] {
            let draft = round == 0 && s != "C";
            let expected = if draft { s } else { saved };
            let files = Arc::new(Files {
                disk: source(saved, 3),
                valid: AtomicBool::new(true),
            });
            let provider = web.provider_with_files(session, files.clone()).unwrap();
            let h = provider.attach("W", json!({}), 1_000_000).unwrap();
            let rev = h.revision();
            assert_eq!(h.read(s, API).unwrap().version, 1);
            let doc = Document {
                uri: APP.into(),
                version: 1,
            };
            let route:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":rev,"sessionId":s,"requestId":"r","operation":"routes","query":"/","limit":200})).unwrap();
            let pos = position(CODE, CODE.find("getUser()").unwrap()).unwrap();
            let def:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":rev,"sessionId":s,"requestId":"d","operation":"definition","document":doc,"position":pos})).unwrap();
            let epoch = || rev;
            let e = Editor::new(&h, s, &epoch, Some(&provider));
            let complete = || {
                e.query(
                    "c",
                    Some(doc.clone()),
                    Action::Completion {
                        position: position(CODE, CODE.len() - 1).unwrap(),
                        trigger: None,
                    },
                    10,
                )
            };
            let c = Cancellation::default();
            let stop = Cancellation::default();
            stop.cancel();
            let before = web.parses();
            assert!(matches!(
                provider.routes_page(&h, &route, &stop),
                Err(Status::Cancelled)
            ));
            assert_eq!(
                collect(&provider, &h, &def, &stop).status,
                Status::Cancelled
            );
            assert_eq!(e.run(complete(), &stop).status, Status::Cancelled);
            assert_eq!(web.parses(), before);
            let paths = provider.routes_page(&h, &route, &c).unwrap();
            assert_eq!(paths.items.len(), 1);
            assert_eq!(paths.items[0].path, format!("/{expected}"));
            let after_routes = web.parses();
            let nav = collect(&provider, &h, &def, &c);
            let hit = nav.direct(&def).unwrap();
            assert_eq!(hit.uri, API);
            assert_eq!(hit.range.start.line, if draft { n + 1 } else { 4 });
            let page = e.run(complete(), &c);
            assert_eq!(page.status, Status::Partial);
            assert!(
                matches!(&page.items[..],[Entry::Completion{label,replace,..}] if label==&format!("tag{expected}")&&replace.expected=="tag"),
                "{:?}",
                page.items
            );
            assert_eq!(web.parses(), after_routes);
            let ticket = complete();
            files.valid.store(false, SeqCst);
            assert!(matches!(
                provider.routes_page(&h, &route, &c),
                Err(Status::Stale)
            ));
            let rejected = collect(&provider, &h, &def, &c);
            assert!(!rejected.complete && rejected.items.is_empty());
            assert_eq!(e.revalidate(&page, &c), Err(Status::Stale));
            let invalid = e.run(ticket, &c);
            assert!(invalid.items.is_empty() && invalid.status == Status::Stale);
            assert_eq!(web.parses(), after_routes);
            provider.release(&h, None, "done");
        }
        let stats = rt.cache_stats().unwrap();
        assert_eq!(web.parses(), [4, 0, 1][round]);
        assert_eq!(stats.writes, [2, 0, 1][round]);
        assert!(stats.hits > 0);
        drop(rt);
        assert_eq!(budget.in_use(), 0);
    }
}
