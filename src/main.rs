use hyper_web_lsp::Project;
use serde_json::{Value, json};
use std::{env, fs, io, path::Path};
use url::Url;
fn invalid() -> io::Error {
    io::Error::other("invalid arguments or request")
}
fn run() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let op = args.next().ok_or_else(invalid)?;
    if op == "--version" {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if op == "--stdio" {
        return stdio();
    }
    let mut root = None;
    let mut req = None;
    let mut json_flag = false;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--root" => root = args.next(),
            "--request" => req = args.next(),
            "--json" => json_flag = true,
            _ => return Err(invalid()),
        }
    }
    if !json_flag || !matches!(op.as_str(), "query" | "index") {
        return Err(invalid());
    }
    let start = std::time::Instant::now();
    let mut stats = Stats::default();
    let p = load(
        Path::new(&root.ok_or_else(invalid)?),
        &mut stats,
        op == "index",
    )?;
    if op == "index" {
        println!(
            "{}",
            json!({"status":"ok","files":stats.parsed+stats.reused,"parsed":stats.parsed,"reused":stats.reused,"scanUs":stats.scan,"readUs":stats.read,"parseUs":stats.parse,"persistent":stats.active,"cacheHits":stats.reused,"cacheWrites":stats.writes,"parserCalls":stats.parser_calls,"peakLeaseBytes":stats.peak,"databaseBytes":stats.db_bytes,"persistUs":stats.persist,"elapsedMicros":start.elapsed().as_micros()})
        );
        return Ok(());
    }
    let q: Value = serde_json::from_slice(&fs::read(req.ok_or_else(invalid)?)?)?;
    let result = p.query(&q, false);
    if result["status"] == "error" {
        return Err(invalid());
    }
    println!("{result}");
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        if env::args().nth(1).as_deref() == Some("--stdio") {
            eprintln!("{e}");
            std::process::exit(1)
        }
        println!(
            "{}",
            json!({"status":if e.to_string()=="budgetExceeded"{"budgetExceeded"}else{"error"},"reason":e.to_string()})
        );
        std::process::exit(1)
    }
}
#[derive(Default)]
struct Stats {
    active: bool,
    writes: u64,
    parser_calls: Option<usize>,
    peak: usize,
    db_bytes: u64,
    scan: u128,
    read: u128,
    parse: u128,
    persist: u128,
    parsed: usize,
    reused: usize,
}
fn load(root: &Path, stats: &mut Stats, _index_only: bool) -> io::Result<Project> {
    let scan = std::time::Instant::now();
    let root = root.canonicalize()?;
    let url = Url::from_directory_path(&root).map_err(|_| invalid())?;
    let mut p = Project::at(url);
    let mut declarations = std::collections::BTreeSet::new();
    let mut todo = vec![root.clone()];
    let mut inputs = vec![];
    let mut remaining = 8_000_000u64;
    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let ty = entry.file_type()?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if ty.is_symlink()
                || name.starts_with('.')
                || matches!(&*name, "node_modules" | "target" | "dist" | "build")
            {
                continue;
            }
            if ty.is_dir() && !path.canonicalize()?.starts_with(&root) {
                continue;
            }
            if ty.is_dir() {
                todo.push(path);
                continue;
            }
            if !ty.is_file()
                || !(matches!(
                    &*name,
                    "package.json" | "tsconfig.json" | "pnpm-workspace.yaml"
                ) || matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("ts" | "tsx" | "js" | "jsx" | "vue")
                ))
            {
                continue;
            }

            let rel = path
                .strip_prefix(&root)
                .unwrap()
                .to_str()
                .ok_or_else(invalid)?
                .replace('\\', "/");
            if rel.ends_with(".d.ts") {
                declarations.insert(rel);
                continue;
            }
            inputs.push(Input {
                path,
                rel,
                len: entry.metadata()?.len(),
                source: String::new(),
            });
        }
    }
    inputs.sort_unstable_by(|a, b| a.rel.cmp(&b.rel));
    let start = std::time::Instant::now();
    read_batch(&mut inputs, &mut remaining, &root)?;
    stats.read = start.elapsed().as_micros();
    #[cfg(all(windows, feature = "persistent"))]
    {
        let m = hyper_web_lsp::storage::reconcile(
            &root,
            &mut p,
            inputs.into_iter().map(|i| (i.rel, i.source)),
            _index_only && declarations.is_empty(),
        );
        stats.reused = m.reused;
        stats.persist = m.storage_us;
        stats.parse = m.parse_us;
        stats.active = m.active;
        stats.writes = m.writes;
        stats.parser_calls = m.active.then_some(m.calls);
        stats.peak = m.peak;
        stats.db_bytes = m.database_bytes;
        stats.parsed = m.discarded;
    }
    #[cfg(not(all(windows, feature = "persistent")))]
    {
        let start = std::time::Instant::now();
        for input in inputs {
            p.put(&input.rel, &input.source)
        }
        stats.parse = start.elapsed().as_micros();
    }
    for rel in p.needed_declarations(&declarations) {
        let path = root.join(&rel).canonicalize()?;
        if path.starts_with(&root) {
            let start = std::time::Instant::now();
            let source = read_source(&path, &mut remaining)?;
            stats.read += start.elapsed().as_micros();
            let start = std::time::Instant::now();
            p.put(&rel, &source);
            stats.parse += start.elapsed().as_micros();
        }
    }
    stats.scan = scan.elapsed().as_micros() - stats.read - stats.parse - stats.persist;
    stats.parsed += p.file_count();
    stats.parsed -= stats.reused;
    Ok(p)
}
struct Input {
    path: std::path::PathBuf,
    rel: String,
    len: u64,
    source: String,
}

fn read_batch(inputs: &mut [Input], remaining: &mut u64, root: &Path) -> io::Result<()> {
    for input in inputs.iter() {
        *remaining = remaining
            .checked_sub(input.len)
            .filter(|_| input.len <= 1_000_000)
            .ok_or_else(|| io::Error::other("budgetExceeded"))?;
    }
    if inputs.is_empty() {
        return Ok(());
    }
    // Standalone only. Bound both queued bytes and outstanding OS reads.
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(12);
    let chunk = inputs.len().div_ceil(workers).max(32);
    std::thread::scope(|scope| {
        let mut jobs = vec![];
        for batch in inputs.chunks_mut(chunk) {
            jobs.push(std::thread::Builder::new().spawn_scoped(
                scope,
                move || -> io::Result<()> {
                    for input in batch {
                        if !input.path.canonicalize()?.starts_with(root) {
                            return Err(invalid());
                        }
                        let mut limit = input.len;
                        input.source = read_source(&input.path, &mut limit)?;
                        if limit != 0 {
                            return Err(io::Error::other("source changed during index"));
                        }
                    }
                    Ok(())
                },
            )?);
        }
        for job in jobs {
            job.join()
                .map_err(|_| io::Error::other("reader failed"))??;
        }
        Ok(())
    })
}
fn read_source(path: &Path, remaining: &mut u64) -> io::Result<String> {
    use io::Read;
    let limit = (*remaining).min(1_000_000);
    let mut s = String::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_string(&mut s)?;
    if s.len() as u64 > limit {
        return Err(io::Error::other("budgetExceeded"));
    }
    *remaining -= s.len() as u64;
    Ok(s)
}
fn stdio() -> io::Result<()> {
    use io::{BufRead, Read, Write};
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let mut versions = std::collections::BTreeMap::new();
    let mut shutdown = false;
    let mut project = None;
    loop {
        let mut len = None;
        loop {
            let mut line = String::new();
            if input.by_ref().take(8192).read_line(&mut line)? == 0 {
                return Err(invalid());
            }
            if line.trim().is_empty() {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                len = value.trim().parse::<usize>().ok()
            }
        }
        let mut buf = vec![0; len.filter(|n| *n <= 2_000_000).ok_or_else(invalid)?];
        input.read_exact(&mut buf)?;
        let msg: Value = serde_json::from_slice(&buf)?;
        let params = &msg["params"];
        let id = &msg["id"];
        let method = msg["method"].as_str().unwrap_or("");
        let mut reply = json!({"jsonrpc":"2.0","id":id});
        match method {
            "exit" => return if shutdown { Ok(()) } else { Err(invalid()) },
            _ if shutdown => reply["error"] = json!({"code":-32600,"message":"shutdown"}),
            "initialize" => {
                let root = params["rootUri"]
                    .as_str()
                    .and_then(|s| Url::parse(s).ok())
                    .and_then(|u| u.to_file_path().ok());
                project = Some(if let Some(root) = root {
                    load(&root, &mut Stats::default(), false)?
                } else {
                    Project::default()
                });
                reply["result"] = json!({"capabilities":{"definitionProvider":true,"textDocumentSync":{"openClose":true,"change":1,"save":{"includeText":true}}}})
            }
            "shutdown" => {
                shutdown = true;
                reply["result"] = Value::Null
            }
            "textDocument/didOpen"
            | "textDocument/didChange"
            | "textDocument/didClose"
            | "textDocument/didSave" => {
                let Some(p) = project.as_mut() else { continue };
                let doc = &params["textDocument"];
                let Some(path) = doc["uri"].as_str().and_then(|u| p.relative(u)) else {
                    continue;
                };
                match method {
                    "textDocument/didClose" => {
                        p.close("stdio", &path);
                        versions.remove(&path);
                    }
                    "textDocument/didSave" => {
                        if let Some(text) = params["text"].as_str() {
                            p.put(&path, text)
                        }
                    }
                    _ => {
                        let text = doc["text"].as_str().or_else(|| {
                            params["contentChanges"].as_array()?.last()?["text"].as_str()
                        });
                        if let (Some(v), Some(text)) = (doc["version"].as_u64(), text)
                            && p.open("stdio", &path, v, text)
                        {
                            versions.insert(path, v);
                        }
                    }
                }
                continue;
            }
            "textDocument/definition" if project.is_some() => {
                let mut doc = params["textDocument"].clone();
                if let Some(path) = doc["uri"]
                    .as_str()
                    .and_then(|u| project.as_ref()?.relative(u))
                {
                    doc["version"] = json!(versions.get(&path).copied().unwrap_or(0))
                }
                let q = json!({"contract":"H1","requestId":id.to_string(),"workspaceId":"stdio","revision":0,"sessionId":"stdio","operation":"definition","document":doc,"position":params["position"]});
                let r = project.as_ref().unwrap().query(&q, false);
                reply["result"] = Value::Array(
                    r["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|x| x["confidence"] == "exact" && r["complete"] == true)
                        .map(|x| json!({"uri":x["uri"],"range":x["range"]}))
                        .collect(),
                )
            }
            _ => reply["error"] = json!({"code":-32601,"message":"unsupported method"}),
        }
        if !id.is_null() {
            let s = reply.to_string();
            write!(out, "Content-Length: {}\r\n\r\n{s}", s.len())?;
            out.flush()?
        }
    }
}
