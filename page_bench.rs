use hyper_lsp_core::{shared::Runtime, *};
use hyper_web_lsp::{WebAnalysis, probe::TIME};
use serde_json::json;
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};
#[derive(Default)]
struct Files {
    m: BTreeMap<String, PathBuf>,
    reads: AtomicU64,
    ns: AtomicU64,
}
impl shared::WorkspaceFiles for Files {
    fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
        for u in self.m.keys() {
            f(u)?;
        }
        Ok(())
    }
    fn read(&self, u: &str) -> Result<Arc<str>> {
        let t = Instant::now();
        let s: Arc<str> = std::fs::read_to_string(self.m.get(u).ok_or(Error::Denied)?)
            .unwrap()
            .into();
        self.ns.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
        self.reads.fetch_add(1, Relaxed);
        Ok(s)
    }
}
fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let root = "file:///fixture/";
    let dir = std::env::temp_dir().join(format!(
        "pair{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("db");
    std::fs::create_dir(&path).unwrap();
    let mut files = Files::default();
    let mut put = |name: &str, text: &str| {
        let file = dir.join(name.replace('/', "_"));
        std::fs::write(&file, text).unwrap();
        files.m.insert(format!("{root}{name}"), file);
    };
    let synth = mode == "refs";
    if synth {
        put("api.ts", "export const x=1");
        for i in 0..100 {
            put(
                &format!("u{i:02}.ts"),
                &format!(
                    "import {{x}} from './api';\n{}",
                    "x;\n".repeat(99 + usize::from(i == 99))
                ),
            );
        }
    } else {
        for name in [
            "tsconfig.json",
            "src/api/system/user.js",
            "src/api/system/role.js",
            "src/views/system/user/index.vue",
            "src/views/system/role/index.vue",
        ] {
            put(
                name,
                &std::fs::read_to_string(format!("tests/fixtures/ruoyi/{name}")).unwrap(),
            );
        }
    }
    let files = Arc::new(files);
    let mut records = vec![];
    let mut sig = None;
    for stage in ["memory", "cold", "reopen", "edit"] {
        if stage == "edit" {
            let p = dir.join(if synth {
                "u99.ts"
            } else {
                "src_api_system_user.js"
            });
            let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
            writeln!(f, "\n// edit").unwrap();
        }
        let budget = Arc::new(Budget::new(100_000_000));
        let rt = if stage == "memory" {
            Runtime::new("W", root, budget.clone())
        } else {
            Runtime::open_cached("W", root, budget.clone(), &path, 100_000_000)
        }
        .unwrap();
        let web = WebAnalysis::install(&rt, root, 2_000_000).unwrap();
        let p = web
            .provider_with_files(rt.session("A").unwrap(), files.clone())
            .unwrap();
        let h = p.attach("W", json!({}), 1_000_000).unwrap();
        let c = Cancellation::default();
        let mut req = json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":h.revision(),"requestId":"start","operation":"workspaceSymbol","query":"listUser","limit":200});
        if synth {
            req = json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":h.revision(),"requestId":"start","operation":"references","document":{"uri":"file:///fixture/api.ts","version":1},"position":{"line":0,"character":13},"includeDeclaration":false,"limit":200});
        }
        let q: Request = serde_json::from_value(req).unwrap();
        for i in 0..if stage == "reopen" { 11 } else { 1 } {
            let prev = web.parses();
            let now = Instant::now();
            let page = collect(&p, &h, &q, &c);
            let wall = now.elapsed().as_micros();
            assert!(
                matches!(page.status, Status::Partial | Status::Ok),
                "{:?}",
                page.reason
            );
            assert!(!page.items.is_empty());
            if synth {
                assert_eq!(page.items.len(), 200);
                assert!(page.next_cursor.is_some());
            }
            let mut hasher = DefaultHasher::new();
            serde_json::to_string(&page.items)
                .unwrap()
                .hash(&mut hasher);
            let hash = hasher.finish();
            assert_eq!(*sig.get_or_insert(hash), hash);
            let parses = web.parses() - prev;
            if stage == "reopen" {
                assert_eq!(parses, 0);
            }
            if stage == "edit" {
                assert_eq!(parses, 1);
            }
            let times: Vec<_> = TIME.iter().map(|v| v.swap(0, Relaxed) / 1000).collect();
            let mut hits = 0;
            let mut writes = 0;
            if stage != "memory" {
                let s = rt.cache_stats().unwrap();
                hits = s.hits;
                writes = s.writes;
            }
            records.push(json!({"phase":if i==0{stage}else{"hot"},"wall":wall,"syntax":times[0],"encoding":times[1],"core":times[2],"result":times[3],"read_us":files.ns.swap(0,Relaxed)/1000,"reads":files.reads.swap(0,Relaxed),"peak":budget.peak(),"held":budget.in_use(),"parses":parses,"hits":hits,"writes":writes,"sig":format!("{hash:x}")}));
        }
        p.release(&h, None, "done");
    }
    println!("{}", json!({"mode":mode,"rows":records}));
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_line(&mut String::new()).unwrap();
}
