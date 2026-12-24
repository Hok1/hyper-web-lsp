use hyper_lsp_core::{Cancellation, LanguageProvider, MemoryHost, Page, Request, collect};
use hyper_web_lsp::{Project, create_provider};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    sync::Arc,
};
use url::Url;
const ROOT: &str = "tests/fixtures/ruoyi";
const FILES: [&str; 5] = [
    "tsconfig.json",
    "src/views/system/user/index.vue",
    "src/views/system/role/index.vue",
    "src/api/system/user.js",
    "src/api/system/role.js",
];
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_hyper-web-lsp"))
}
fn stdio(root: &Url, requests: &[Value]) -> Vec<Value> {
    let mut child = cli()
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let reader = std::thread::spawn(move || child.wait_with_output().unwrap());
    let mut send = |m: Value| {
        let body = m.to_string();
        write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    };
    send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":root.as_str()}}));
    send(json!({"jsonrpc":"2.0","method":"initialized","params":{}}));
    for (i, r) in requests.iter().enumerate() {
        send(
            json!({"jsonrpc":"2.0","id":i+2,"method":"textDocument/definition","params":{"textDocument":{"uri":r["document"]["uri"]},"position":r["position"]}}),
        )
    }
    send(json!({"jsonrpc":"2.0","id":requests.len()+2,"method":"shutdown"}));
    send(json!({"jsonrpc":"2.0","method":"exit"}));
    drop(input);
    let out = reader.join().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let frames: Vec<Value> = stdout
        .split("Content-Length: ")
        .skip(1)
        .enumerate()
        .map(|(i, frame)| {
            let (len, body) = frame.split_once("\r\n\r\n").unwrap();
            assert_eq!(len.parse::<usize>().unwrap(), body.len());
            let frame: Value = serde_json::from_str(body).unwrap();
            assert_eq!(frame["id"], i + 1);
            assert!(frame.get("error").is_none());
            frame["result"].clone()
        })
        .collect();
    assert_eq!(frames.len(), requests.len() + 2);
    frames[1..frames.len() - 1].to_vec()
}
fn location(item: &Value) -> Value {
    json!({"uri":item["uri"],"range":item["range"]})
}
fn classify(hits: &[Value], direct: bool, expected: &Value) -> &'static str {
    if hits.is_empty() {
        "miss"
    } else if direct {
        if hits.len() == 1 && location(&hits[0]) == *expected {
            "direct"
        } else {
            "wrong"
        }
    } else if hits.iter().any(|v| location(v) == *expected) {
        "candidate"
    } else {
        "wrongCandidate"
    }
}
#[test]
fn real_navigation() {
    let root = Url::from_directory_path(fs::canonicalize(ROOT).unwrap()).unwrap();
    let mut project = Project::at(root.clone());
    let docs = FILES
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(format!("{ROOT}/{path}")).unwrap();
            project.put(path, &text);
            (root.join(path).unwrap().to_string(), Arc::from(text))
        })
        .collect();
    let provider = create_provider(
        Arc::new(MemoryHost::new(root.as_str(), 4_000_000, 7, docs)),
        json!({"rootUri":root.as_str()}),
    );
    let h = provider.attach("W1", json!({}), 2_000_000).unwrap();
    let mut queries = vec![];
    let mut expected = vec![];
    for (idx, row) in include_str!("fixtures/navigation.txt").lines().enumerate() {
        let cells: Vec<_> = row.split_whitespace().collect();
        let num = |i: usize| cells[i].parse::<usize>().unwrap();
        let module = cells[0];
        let source = format!("src/views/system/{module}/index.vue");
        let dest = if cells[7] == "vue" {
            source.clone()
        } else {
            format!("src/api/system/{module}.js")
        };
        let line = fs::read_to_string(format!("{ROOT}/{dest}")).unwrap();
        assert_eq!(&line.lines().nth(num(4)).unwrap()[num(5)..num(6)], cells[3]);
        let source_text = fs::read_to_string(format!("{ROOT}/{source}")).unwrap();
        assert!(source_text.lines().nth(num(1)).unwrap()[num(2) - 2..].starts_with(cells[3]));
        queries.push(json!({"contract":"H1","requestId":format!("case-{idx}"),"workspaceId":"W1","sessionId":"S1","revision":7,"operation":"definition","document":{"uri":root.join(&source).unwrap().as_str(),"version":1},"position":{"line":num(1),"character":num(2)}}));
        expected.push(json!({"uri":root.join(&dest).unwrap().as_str(),"range":{"start":{"line":num(4),"character":num(5)},"end":{"line":num(4),"character":num(6)}}}));
    }
    // These two real imports point outside the deliberately mounted slice.
    for (module, line, character) in [("user", 195, 47), ("role", 379, 4)] {
        let uri = root
            .join(&format!("src/views/system/{module}/index.vue"))
            .unwrap();
        queries.push(json!({"contract":"H1","requestId":format!("missing-{module}"),"workspaceId":"W1","sessionId":"S1","revision":7,"operation":"definition","document":{"uri":uri.as_str(),"version":1},"position":{"line":line,"character":character}}));
    }
    let lsp = stdio(&root, &queries);
    let dir = std::path::Path::new("target");
    fs::create_dir_all(dir).unwrap();
    let file = dir.join(format!("case-{}.json", std::process::id()));
    let mut report = vec![];
    for (i, q) in queries.iter().enumerate() {
        let r: Request = serde_json::from_value(q.clone()).unwrap();
        let raw = project.query(q, false);
        let core = collect(&provider, &h, &r, &Cancellation::default());
        fs::write(&file, q.to_string()).unwrap();
        let out = cli()
            .args(["query", "--root", ROOT, "--json", "--request"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(out.status.success());
        let cli: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut scores = vec![];
        for v in [raw, serde_json::to_value(core).unwrap(), cli] {
            let page: Page = serde_json::from_value(v.clone()).unwrap();
            if i >= expected.len() {
                assert_eq!(page.status, hyper_lsp_core::Status::Partial);
                assert!(
                    !page.complete
                        && page.items.is_empty()
                        && page.reason.is_some_and(|s| !s.trim().is_empty())
                );
                scores.push("unresolved");
                continue;
            }
            scores.push(classify(
                v["items"].as_array().unwrap(),
                page.direct(&r).is_some(),
                &expected[i],
            ));
        }
        let hits = lsp[i].as_array().unwrap();
        if i < expected.len() {
            scores.push(classify(hits, hits.len() == 1, &expected[i]));
        } else {
            assert!(hits.is_empty());
            scores.push("empty");
        }
        report.push(scores);
    }
    fs::remove_file(file).unwrap();
    fs::write(
        dir.join("navigation.json"),
        serde_json::to_string_pretty(&json!({"columns":["library","core","cli","stdio"],"navigation":&report[..expected.len()],"negative":&report[expected.len()..]})).unwrap(),
    )
    .unwrap();
    assert!(
        report[..expected.len()]
            .iter()
            .flatten()
            .all(|v| *v == "direct"),
        "{report:?}"
    );
}
