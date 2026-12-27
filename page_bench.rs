use hyper_lsp_core::{
    editor::{Action, Editor, Entry},
    shared::Runtime,
    *,
};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Instant,
};
#[derive(Default)]
struct Files {
    m: BTreeMap<String, Arc<str>>,
    reads: AtomicUsize,
    visits: AtomicUsize,
}
impl shared::WorkspaceFiles for Files {
    fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
        self.visits.fetch_add(1, Relaxed);
        for u in self.m.keys() {
            f(u)?;
        }
        Ok(())
    }
    fn read(&self, u: &str) -> Result<Arc<str>> {
        self.reads.fetch_add(1, Relaxed);
        self.m.get(u).cloned().ok_or(Error::Denied)
    }
}
fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let root = "file:///fixture/";
    let uri = "file:///fixture/api.ts";
    let mut files = Files::default();
    if mode == "refs" {
        files.m.insert(uri.into(), "export const x=1".into());
        for i in 0..100 {
            files.m.insert(
                format!("{root}u{i:02}.ts"),
                format!(
                    "import {{x}} from './api';\n{}",
                    "x;\n".repeat(99 + usize::from(i == 99))
                )
                .into(),
            );
        }
    } else {
        let mut text: String = (0..10001)
            .map(|i| format!("const row{i:05}=0;\n"))
            .collect();
        text.push_str("row");
        files.m.insert(uri.into(), text.into());
    }
    let files = Arc::new(files);
    let budget = Arc::new(Budget::new(100_000_000));
    let path = std::env::temp_dir().join(format!(
        "webAB{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let rt = Runtime::open_cached("W", root, budget.clone(), &path, 100_000_000).unwrap();
    let web = WebAnalysis::install(&rt, root, 2_000_000).unwrap();
    let p = web
        .provider_with_files(rt.session("A").unwrap(), files.clone())
        .unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let version = h.read("A", uri).unwrap().version;
    let c = Cancellation::default();
    let mut times = vec![];
    let mut seen = 0usize;
    files.reads.store(0, Relaxed);
    files.visits.store(0, Relaxed);
    let mut first_reads = 0;
    let all = Instant::now();
    if mode == "refs" {
        let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":h.revision(),"requestId":"start","operation":"references","document":{"uri":uri,"version":version},"position":{"line":0,"character":13},"includeDeclaration":false,"limit":200})).unwrap();
        for page in 0..51 {
            let now = Instant::now();
            let r = collect(&p, &h, &q, &c);
            times.push(now.elapsed().as_micros());
            if page == 0 {
                first_reads = files.reads.load(Relaxed);
            }
            assert_eq!(r.status, Status::Partial, "{:?}", r.reason);
            assert_eq!(r.items.len(), if page == 50 { 1 } else { 200 });
            for item in r.items {
                let file = (seen / 100).min(99);
                assert_eq!(item.uri, format!("{root}u{file:02}.ts"));
                assert_eq!(item.range.start.line as usize, seen - file * 100);
                seen += 1;
            }
            q.cursor = r.next_cursor;
            assert_eq!(q.cursor.is_none(), page == 50);
        }
    } else {
        let e = Editor::new(&h, "A", &|| 1, Some(&p));
        let mut next = Some(e.query(
            "all",
            Some(Document {
                uri: uri.into(),
                version,
            }),
            Action::Completion {
                position: Position {
                    line: 10001,
                    character: 3,
                },
                trigger: None,
            },
            200,
        ));
        for page in 0..51 {
            let now = Instant::now();
            let r = e.run(next.take().unwrap(), &c);
            times.push(now.elapsed().as_micros());
            if page == 0 {
                first_reads = files.reads.load(Relaxed);
            }
            assert_eq!(r.status, Status::Partial, "{:?}", r.reason);
            assert_eq!(r.items.len(), if page == 50 { 1 } else { 200 });
            for item in r.items {
                let Entry::Completion { label, .. } = item else {
                    panic!()
                };
                assert_eq!(label, format!("row{seen:05}"));
                seen += 1;
            }
            next = r.next;
        }
        assert!(next.is_none());
    }
    let wall = all.elapsed().as_micros();
    assert_eq!(seen, 10001);
    let first = times[0];
    times.sort();
    println!(
        "{}",
        json!({"mode":mode,"first":first,"p95":times[48],"wall":wall,"first_reads":first_reads,"reads":files.reads.load(Relaxed),"visits":files.visits.load(Relaxed),"peak":budget.peak(),"held":budget.in_use(),"parses":web.parses(),"hits":rt.cache_stats().unwrap().hits})
    );
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_line(&mut String::new()).unwrap();
}
