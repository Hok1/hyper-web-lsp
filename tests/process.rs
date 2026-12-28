use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_hyper-web-lsp"))
}
#[test]
fn cli_example() {
    let out = cli()
        .args([
            "query",
            "--root",
            "examples/users",
            "--request",
            "examples/request.json",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["items"][0]["path"], "/system/user/list");
    assert_eq!(
        r["items"][0]["range"]["start"],
        json!({"line":1,"character":16})
    );
}
#[test]
fn stdio_vue() {
    stdio_update("", 0);
}
#[test]
fn stdio_vue_large_full_sync() {
    stdio_update(&format!("<!--{}🚀-->\r\n", "x".repeat(2_000_000)), 1);
}
#[test]
fn stdio_rejects_ambiguous_or_truncated_length_before_dispatch() {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#;
    for header in [
        format!("Content-Length: 1\r\nContent-Length: {}", body.len()),
        format!("Content-Length: {}", body.len() + 1),
    ] {
        let mut child = cli()
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{header}\r\n\r\n{body}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
}
fn stdio_update(prefix: &str, line: usize) {
    let root =
        url::Url::from_directory_path(std::fs::canonicalize("examples/users").unwrap()).unwrap();
    let uri = root.join("src/Users.vue").unwrap();
    let mut child = cli()
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for mut m in [
        json!({"id":1,"method":"initialize","params":{"rootUri":root.as_str()}}),
        json!({"method":"initialized"}),
        json!({"id":2,"method":"textDocument/definition","params":{"textDocument":{"uri":uri.as_str()},"position":{"line":0,"character":27}}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri.as_str(),"version":1,"text":"<template><button @click=\"gone\"/></template>"}}}),
        json!({"id":4,"method":"textDocument/definition","params":{"textDocument":{"uri":uri.as_str()},"position":{"line":0,"character":27}}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri.as_str(),"version":2},"contentChanges":[{"text":format!("{prefix}{}", include_str!("../examples/users/src/Users.vue"))} ]}}),
        json!({"id":5,"method":"textDocument/definition","params":{"textDocument":{"uri":uri.as_str()},"position":{"line":line,"character":27}}}),
        json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":uri.as_str()}}}),
        json!({"id":3,"method":"shutdown"}),
        json!({"method":"exit"}),
    ] {
        m["jsonrpc"] = json!("2.0");
        let b = m.to_string();
        write!(input, "Content-Length: {}\r\n\r\n{}", b.len(), b).unwrap()
    }
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let raw = String::from_utf8(out.stdout).unwrap();
    let mut frames = vec![];
    for part in raw.split("Content-Length: ").skip(1) {
        let (n, b) = part.split_once("\r\n\r\n").unwrap();
        assert_eq!(n.parse::<usize>().unwrap(), b.len());
        frames.push(serde_json::from_str::<Value>(b).unwrap())
    }
    assert_eq!(frames.len(), 5);
    assert_eq!(frames[2]["result"], json!([]));
    assert_eq!(frames[3]["result"], frames[1]["result"]);
    assert_eq!(
        frames[1]["result"][0],
        json!({"uri":root.join("src/api/user.ts").unwrap().as_str(),"range":{"start":{"line":0,"character":16},"end":{"line":0,"character":20}}})
    );
}

#[test]
fn index_summary() {
    let o = cli()
        .args(["index", "--root", "examples/users", "--json"])
        .output()
        .unwrap();
    let r: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(r["files"], 2);
    assert!(r["elapsedMicros"].is_number());
}
#[test]
fn large_declarations_loaded_only_when_referenced() {
    let root = std::env::temp_dir().join(format!("web-test-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("large.d.ts");
    std::fs::write(&file, vec![b' '; 1_000_001]).unwrap();
    let index = || {
        cli()
            .args(["index", "--json", "--root"])
            .arg(&root)
            .output()
            .unwrap()
    };
    let unused = index();
    std::fs::write(root.join("main.ts"), "import type {A} from './large'").unwrap();
    let needed = index();
    std::fs::remove_file(file).unwrap();
    std::fs::remove_file(root.join("main.ts")).unwrap();
    std::fs::remove_dir(root).unwrap();
    assert!(unused.status.success());
    assert!(needed.status.success());
    let stats = |out: &std::process::Output| {
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["files"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(stats(&unused), 0);
    assert_eq!(stats(&needed), 2);
}
#[test]
fn cli_h1_document() {
    let base =
        url::Url::from_directory_path(std::fs::canonicalize("examples/users").unwrap()).unwrap();
    let file = std::env::temp_dir().join(format!("web-request-{}.json", std::process::id()));
    let mut q = json!({"contract":"H1","workspaceId":"W1","sessionId":"S1","revision":7,"requestId":"r1","operation":"definition","document":{"uri":base.join("src/Users.vue").unwrap().as_str(),"version":1},"position":{"line":0,"character":27}});
    let run = |q: &Value| {
        std::fs::write(&file, q.to_string()).unwrap();
        cli()
            .args(["query", "--json", "--root", "examples/users", "--request"])
            .arg(&file)
            .output()
            .unwrap()
    };
    let good = run(&q);
    q["document"].as_object_mut().unwrap().remove("version");
    let invalid = run(&q);
    std::fs::remove_file(file).unwrap();
    let result: Value = serde_json::from_slice(&good.stdout).unwrap();
    assert_eq!(
        result["items"][0]["uri"],
        base.join("src/api/user.ts").unwrap().as_str()
    );
    assert_eq!(
        result["items"][0]["range"],
        json!({"start":{"line":0,"character":16},"end":{"line":0,"character":20}})
    );
    assert!(!invalid.status.success());
}
#[test]
fn timing_breakdown() {
    let out = cli()
        .args(["index", "--root", "examples/users", "--json"])
        .output()
        .unwrap();
    let info: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        info["parsed"].as_u64().unwrap() + info["reused"].as_u64().unwrap(),
        2
    );
    for k in ["scanUs", "readUs", "parseUs", "persistUs"] {
        assert!(info[k].is_u64())
    }
}

#[test]
fn index_streams_past_eight_mb() {
    let dir = std::env::temp_dir().join(format!("web-batches-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let src = format!("/*{}*/export const flag=true;", "x".repeat(1_000_001));
    for i in 0..9 {
        std::fs::write(dir.join(format!("f{i}.ts")), &src).unwrap();
    }
    let index = cli()
        .args(["index", "--json", "--root"])
        .arg(&dir)
        .output()
        .unwrap();
    for i in 0..9 {
        std::fs::remove_file(dir.join(format!("f{i}.ts"))).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
    assert!(index.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&index.stdout).unwrap()["files"],
        9
    );
}

#[test]
fn build_named_view_is_source() {
    let dir = std::env::temp_dir().join(format!("web-build-view-{}", std::process::id()));
    let source = dir.join("src/views/tool/build");
    let output = dir.join("build");
    for folder in [&source, &output] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(
            folder.join("index.vue"),
            "<script setup>const msg='hello'</script>",
        )
        .unwrap();
    }
    let index = cli()
        .args(["index", "--json", "--root"])
        .arg(&dir)
        .output()
        .unwrap();
    for folder in [&source, &output] {
        std::fs::remove_file(folder.join("index.vue")).unwrap();
    }
    for folder in [
        "src/views/tool/build",
        "src/views/tool",
        "src/views",
        "src",
        "build",
        "",
    ] {
        std::fs::remove_dir(dir.join(folder)).unwrap();
    }
    assert!(index.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&index.stdout).unwrap()["files"],
        1
    );
}

#[test]
fn standalone_routes_cover_dist_and_dot_sources_but_skip_outputs_and_dependencies() {
    let root = std::env::temp_dir().join(format!("web-scan-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let files = [
        ("dist/regions.ts", "/regions"),
        (".storybook/preview.ts", "/preview"),
        ("src/.client.ts", "/client"),
        ("src/out/list.js", "/out-view"),
        ("build/bundle.js", "/built"),
        ("out/bundle.js", "/output"),
        ("target/generated.js", "/target"),
        (".git/hooks/pre.ts", "/git"),
        ("node_modules/pkg/main.js", "/dependency"),
    ];
    for (name, url) in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("fetch('{url}')")).unwrap();
    }
    let response = cli()
        .args([
            "query",
            "--json",
            "--request",
            "examples/request.json",
            "--root",
        ])
        .arg(&root)
        .output()
        .unwrap();
    for (name, _) in files {
        let path = root.join(name);
        std::fs::remove_file(&path).unwrap();
        for dir in path
            .parent()
            .unwrap()
            .ancestors()
            .take_while(|d| *d != root)
        {
            if std::fs::read_dir(dir).unwrap().next().is_none() {
                std::fs::remove_dir(dir).unwrap();
            }
        }
    }
    std::fs::remove_dir(root).unwrap();
    assert!(response.status.success());
    let result: Value = serde_json::from_slice(&response.stdout).unwrap();
    let mut urls: Vec<_> = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["path"].as_str().unwrap())
        .collect();
    urls.sort_unstable();
    assert_eq!(urls, ["/client", "/out-view", "/preview", "/regions"]);
}
