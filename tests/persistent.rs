#![cfg(feature = "persistent")]
use serde_json::{Value, json};
use std::{fs, process::Command};
#[test]
fn restart_reconcile() {
    let tmp = std::env::temp_dir().join(format!(
        "web-cache-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let root = tmp.join("work");
    let cache = tmp.join("state");
    fs::create_dir_all(&root).unwrap();
    let invoke = |op: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hyper-web-lsp"));
        cmd.env("HYPER_WEB_CACHE_DIR", &cache)
            .args([op, "--json", "--root"])
            .arg(&root);
        if op == "query" {
            cmd.arg("--request").arg(tmp.join("q.json"));
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{:?}", out);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    fs::write(tmp.join("q.json"),json!({"contract":"H1","requestId":"w","workspaceId":"W","sessionId":"S","revision":1,"operation":"workspaceSymbol","query":""}).to_string()).unwrap();
    fs::write(root.join("a.ts"), "export const alpha=1").unwrap();
    fs::write(root.join("b.ts"), "export const beta=2").unwrap();
    let cold = invoke("index");
    assert_eq!(cold["parsed"], 2);
    assert_eq!(cold["cacheHits"], 0);
    assert_eq!(cold["cacheWrites"], 2);
    assert_eq!(cold["parserCalls"], 2);
    let hot = invoke("index");
    assert_eq!(hot["reused"], 2);
    assert_eq!(hot["parsed"], 0);
    assert_eq!(hot["cacheHits"], 2);
    assert_eq!(hot["cacheWrites"], 0);
    assert_eq!(hot["parserCalls"], 0);
    assert!(!cache.join("hyper-web-lsp/v3").exists());
    fs::write(root.join("a.ts"), "export const gamma=2").unwrap();
    let edit = invoke("index");
    assert_eq!(edit["parsed"], 1);
    assert_eq!(edit["reused"], 1);
    assert_eq!(edit["parserCalls"], 1);
    assert_eq!(edit["cacheHits"], 1);
    assert_eq!(edit["cacheWrites"], 1);
    eprintln!("cold={cold} warm={hot} edit={edit}");
    fs::remove_file(root.join("b.ts")).unwrap();
    let r = invoke("query");
    assert_eq!(r["items"].as_array().unwrap().len(), 1);
    assert_eq!(r["items"][0]["name"], "gamma");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    let domain = fs::read_dir(cache.join("hyper-web-lsp/shared-v1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    // Simulate a previous writer that never marked the directory clean.
    fs::write(domain.join(".shared-writer.lock"), []).unwrap();
    let uncached = invoke("index");
    assert_eq!(uncached["persistent"], false);
    assert_eq!(uncached["reused"], 0);
    assert_eq!(invoke("query")["items"][0]["name"], "gamma");
    fs::remove_dir_all(&tmp).unwrap();
}
