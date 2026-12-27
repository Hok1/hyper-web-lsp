//! Read-only Windows fixture probe. One process per mode and round.
use hyper_lsp_core::{shared::Runtime, *};
use hyper_web_lsp::{WebAnalysis, WebProvider, create_provider};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    path::Path,
    sync::Arc,
    time::Instant,
};
use url::Url;

const SLICE: usize = 20_000_000;
const API: &str = "RuoYi-Vue3/src/api/system/user.js";
type Files = BTreeMap<String, Arc<str>>;

fn read(root: &Path, path: &Path, group: &str, files: &mut Files) {
    let meta = fs::symlink_metadata(path).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return;
        }
    }
    if meta.is_symlink() {
        return;
    }
    if meta.is_dir() {
        for child in fs::read_dir(path).unwrap() {
            read(root, &child.unwrap().path(), group, files);
        }
        return;
    }
    let Some(ext @ ("js" | "jsx" | "ts" | "tsx" | "vue")) =
        path.extension().and_then(|s| s.to_str())
    else {
        return;
    };
    if !meta.is_file() || !matches!(group, "full" | "file" | "sample") && group != ext {
        return;
    }
    assert!(path.canonicalize().unwrap().starts_with(root));
    let uri = Url::from_file_path(path).unwrap().to_string();
    files.insert(uri, fs::read_to_string(path).unwrap().into());
}

fn query(p: &WebProvider, h: &Handle) -> (Vec<Route>, Option<String>, usize) {
    let mut r: Request = serde_json::from_value(json!({
        "contract":"H1","workspaceId":"W1","revision":h.revision(),
        "sessionId":"S1","operation":"routes","query":"/","limit":200,"requestId":"r"
    }))
    .unwrap();
    let cancel = Cancellation::default();
    let mut facts = vec![];
    let mut reason = None;
    let mut pages = 0;
    loop {
        let page = p.routes_page(h, &r, &cancel).unwrap();
        pages += 1;
        assert_eq!(page.revision, r.revision);
        assert_eq!(page.session_id, r.session_id);
        assert_eq!(page.request_id, r.request_id);
        if !page.complete || page.status == Status::Partial {
            reason.get_or_insert(page.reason.unwrap());
        }
        for route in page.items {
            assert_eq!(route.workspace_id, r.workspace_id);
            assert_eq!(route.revision, r.revision);
            h.read("S1", &route.uri).unwrap();
            if route.path.contains('/') {
                facts.push(route);
            }
        }
        let Some(next) = page.next_cursor else { break };
        r.cursor = Some(next);
        r.request_id = format!("r{pages}");
    }
    assert_eq!(h.revision(), r.revision);
    (facts, reason, pages)
}

// Ignore the runtime-specific revision when comparing runs.
fn signature(routes: &[Route]) -> u64 {
    let mut hash = DefaultHasher::new();
    for f in routes {
        (&f.uri, &f.path, &f.method).hash(&mut hash);
        serde_json::to_vec(&(f.confidence, &f.range, &f.direction))
            .unwrap()
            .hash(&mut hash);
    }
    hash.finish()
}

struct Manifest(Files);
impl shared::WorkspaceFiles for Manifest {
    fn visit(&self, c: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
        for uri in self.0.keys() {
            if c.cancelled() {
                return Err(Error::Cancelled);
            }
            f(uri)?;
        }
        Ok(())
    }
    fn read(&self, uri: &str) -> Result<Arc<str>> {
        self.0.get(uri).cloned().ok_or(Error::Denied)
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let root = Path::new(&args[1]).canonicalize().unwrap();
    let base = Url::from_directory_path(&root).unwrap();
    let mode = args[2].as_str();
    let group = args[3].as_str();
    let disk = matches!(mode, "cached" | "cached-edit" | "manifest-cached");
    assert!(matches!(mode, "shared" | "legacy" | "manifest") || disk);
    assert!(matches!(
        group,
        "file" | "full" | "js" | "ts" | "vue" | "sample"
    ));
    let start = Instant::now();
    let mut files = Files::new();
    if group == "file" {
        read(&root, &root.join(API), group, &mut files);
    } else {
        read(&root, &root, group, &mut files);
    }
    let read_us = start.elapsed().as_micros();
    let count = files.len();
    assert_ne!(count, 0);
    if group == "full" {
        let frontend = base.join("RuoYi-Vue3/").unwrap();
        let mut composition = (0, 0, 0);
        for uri in files.keys() {
            if uri.starts_with(frontend.as_str()) && uri.ends_with(".js") {
                composition.0 += 1;
            } else if uri.starts_with(frontend.as_str()) && uri.ends_with(".vue") {
                composition.1 += 1;
            } else if let Some(relative) = uri.strip_prefix(base.as_str())
                && !relative.contains('/')
                && relative.ends_with(".ts")
            {
                composition.2 += 1;
            } else {
                panic!("unexpected source in the fixed mixed snapshot");
            }
        }
        assert_eq!(composition, (69, 96, 1));
    }
    let api = base
        .join(if group == "sample" {
            "src/api/system/user.js"
        } else {
            API
        })
        .unwrap()
        .to_string();
    let edit = files.get(&api).map(|source| {
        assert!(source.contains("/system/user/list"));
        Change::Saved {
            uri: api.clone(),
            text: source
                .replacen("/system/user/list", "/system/user/probe", 1)
                .into(),
        }
    });
    let budget = Arc::new(Budget::new(100_000_000));
    let start = Instant::now();
    let mut shared = None;
    let provider = if mode == "manifest" {
        let rt = Runtime::new("W1", base.as_str(), budget.clone()).unwrap();
        let handle = rt
            .session("S1")
            .unwrap()
            .handle_with_files(Arc::new(Manifest(files)));
        assert!(handle.list().is_empty());
        create_provider(
            handle.host,
            json!({"rootUri":base.as_str(),"requireManifest":true}),
        )
    } else if mode == "shared" || disk {
        let rt = if disk {
            #[cfg(all(windows, feature = "persistent"))]
            {
                let dir = std::path::PathBuf::from(
                    std::env::var_os("WEB_PROBE_CACHE")
                        .expect("set an existing private WEB_PROBE_CACHE directory"),
                )
                .canonicalize()
                .unwrap();
                assert!(!dir.starts_with(&root));
                Runtime::open_cached("W1", base.as_str(), budget.clone(), &dir, 100_000_000)
                    .unwrap()
            }
            #[cfg(not(all(windows, feature = "persistent")))]
            panic!("cached mode requires Windows persistent")
        } else {
            Runtime::new("W1", base.as_str(), budget.clone()).unwrap()
        };
        let web = WebAnalysis::install(&rt, base.as_str(), 4_000_000).unwrap();
        let p = if mode == "manifest-cached" {
            web.provider_with_files(rt.session("S1").unwrap(), Arc::new(Manifest(files)))
                .unwrap()
        } else {
            rt.apply(&[Change::Rescan { files }]).unwrap();
            web.provider(rt.session("S1").unwrap()).unwrap()
        };
        shared = Some((rt, web));
        p
    } else {
        create_provider(
            Arc::new(MemoryHost::new(base.as_str(), SLICE, 7, files)),
            json!({"rootUri":base.as_str()}),
        )
    };
    let h = provider.attach("W1", json!(null), SLICE).unwrap();
    let attach_us = start.elapsed().as_micros();
    let parses = || shared.as_ref().map(|(_, w)| w.parses());
    let start = Instant::now();
    let (first, reason, pages) = query(&provider, &h);
    let cold_us = start.elapsed().as_micros();
    let cold_parses = parses();
    let start = Instant::now();
    let (hot, again, _) = query(&provider, &h);
    let hot_us = start.elapsed().as_micros();
    let hot_parses = parses();
    assert_eq!(reason, again);
    assert_eq!(signature(&first), signature(&hot));
    if group == "full" {
        assert_eq!(count, 166);
        assert_eq!(
            first
                .iter()
                .filter(|f| f.confidence == Confidence::Exact)
                .count(),
            81
        );
        assert_eq!(first.len(), 121);
    }
    if group == "sample" {
        assert_eq!(count, 4);
        assert!(edit.is_some());
    }
    let mut update_us = None;
    if let Some(change) = edit
        && !matches!(mode, "cached" | "manifest" | "manifest-cached")
    {
        assert!(first.iter().any(|f| f.uri == api
            && f.method == "GET"
            && f.path == "/system/user/list"
            && f.confidence == Confidence::Exact));
        let start = Instant::now();
        if let Some((rt, _)) = &shared {
            rt.apply(&[change]).unwrap();
        } else {
            provider.apply(&h, &[change]).unwrap();
        }
        let (edited, _, _) = query(&provider, &h);
        update_us = Some(start.elapsed().as_micros());
        assert_eq!(edited.len(), first.len());
        assert!(
            edited
                .iter()
                .any(|f| f.uri == api && f.path == "/system/user/probe")
        );
        assert!(
            !edited
                .iter()
                .any(|f| f.uri == api && f.path == "/system/user/list")
        );
    }
    let retained = shared.as_ref().map(|_| budget.in_use());
    provider.release(&h, None, "probe");
    #[cfg(all(windows, feature = "persistent"))]
    let stats = shared
        .as_ref()
        .and_then(|(rt, _)| rt.cache_stats().ok())
        .map(|s| json!({"hits":s.hits,"writes":s.writes,"database_bytes":s.database_bytes}));
    #[cfg(not(all(windows, feature = "persistent")))]
    let stats = serde_json::Value::Null;
    let final_parses = parses();
    let peak = shared.as_ref().map(|_| budget.peak());
    drop((h, provider, shared));
    assert_eq!(budget.in_use(), 0);
    if args.get(4).is_some_and(|v| v == "--rows") {
        println!("{}", serde_json::to_string(&first).unwrap());
        return;
    }
    let mut report = json!({
        "mode":mode,"group":group,"files":count,"routes":first.len(),"pages":pages,
        "reason":reason,"signature":format!("{:016x}",signature(&first)),
        "read_us":read_us,"attach_us":attach_us,"cold_us":cold_us,"hot_us":hot_us,
        "update_us":update_us,"parses":[cold_parses,hot_parses,final_parses],
        "disk":stats,"shared_peak_lease":peak,"shared_retained":retained
    });
    if args.get(5).is_some_and(|v| v == "--facts") {
        report["facts"] = serde_json::to_value(&first).unwrap();
    }
    println!("{report}");
    if args.get(4).is_some_and(|v| v == "--hold") {
        io::stdout().flush().unwrap();
        io::stdin().read_line(&mut String::new()).unwrap();
    }
}
