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

    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let ty = entry.file_type()?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if ty.is_symlink()
                || name.starts_with('.')
                || matches!(&*name, "node_modules" | "target" | "dist")
                // Vue views may legitimately be named build inside a source tree.
                || (name == "build" && !dir.strip_prefix(&root).map_err(|_|invalid())?.iter().any(|part|part=="src"))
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
    // Limit concurrent reads, not workspace coverage. A larger file runs alone.
    let discard = _index_only && declarations.is_empty();
    let mut read_error = None;
    let mut pending = inputs.into_iter().peekable();
    let mut batch = Vec::new().into_iter();
    let inputs = std::iter::from_fn(|| {
        if let Some(input) = batch.next() {
            return Some(input);
        }
        let first = pending.next()?;
        let mut bytes = first.len;
        let mut group = vec![first];
        while group.len() < 512
            && pending
                .peek()
                .is_some_and(|next| bytes.saturating_add(next.len) <= 4_000_000)
        {
            let next = pending.next().unwrap();
            bytes += next.len;
            group.push(next);
        }
        let start = std::time::Instant::now();
        if let Err(e) = read_batch(&mut group, &root) {
            read_error = Some(e);
            return None;
        }
        stats.read += start.elapsed().as_micros();
        batch = group.into_iter();
        batch.next()
    });
    #[cfg(all(windows, feature = "persistent"))]
    {
        let m = hyper_web_lsp::storage::reconcile(
            &root,
            &mut p,
            inputs.map(|i| (i.rel, i.source)),
            discard,
        );
        stats.reused = m.reused;
        stats.persist = m.storage_us.saturating_sub(stats.read);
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
            if discard {
                let mut one =
                    Project::at(url::Url::from_directory_path(&root).map_err(|_| invalid())?);
                one.put(&input.rel, &input.source);
                stats.parsed += one.file_count();
            } else {
                p.put(&input.rel, &input.source)
            }
        }
        stats.parse = start.elapsed().as_micros().saturating_sub(stats.read);
    }
    if let Some(e) = read_error {
        return Err(e);
    }
    for rel in p.needed_declarations(&declarations) {
        let path = root.join(&rel).canonicalize()?;
        if path.starts_with(&root) {
            let start = std::time::Instant::now();
            let source = read_source(&path, fs::metadata(&path)?.len())?;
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

fn read_batch(inputs: &mut [Input], root: &Path) -> io::Result<()> {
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
                        input.source = read_source(&input.path, input.len)?;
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
fn read_source(path: &Path, len: u64) -> io::Result<String> {
    use io::Read;
    let mut s = String::new();
    s.try_reserve_exact(usize::try_from(len).map_err(|_| invalid())?)
        .map_err(|_| io::Error::other("budgetExceeded"))?;
    fs::File::open(path)?
        .take(len.saturating_add(1))
        .read_to_string(&mut s)?;
    if s.len() as u64 != len {
        return Err(io::Error::other("source changed during index"));
    }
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
            if input.by_ref().take(8192).read_line(&mut line)? == 0 || !line.ends_with('\n') {
                return Err(invalid());
            }
            if line.trim().is_empty() {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                let digits = value.trim();
                if len.is_some() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(invalid());
                }
                len = Some(digits.parse::<u64>().map_err(|_| invalid())?);
            }
        }
        // Bound the decoder, not the document. Never allocate from a peer's
        // advertised length or read ahead into the next JSON-RPC frame.
        let mut frame = io::BufReader::new(input.by_ref().take(len.ok_or_else(invalid)?));
        let msg: Value = serde_json::from_reader(&mut frame)?;
        if frame.get_ref().limit() != 0 {
            return Err(invalid());
        }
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
