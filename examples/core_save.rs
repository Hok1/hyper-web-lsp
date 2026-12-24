use hyper_lsp_core::{Cancellation, Change, LanguageProvider, MemoryHost, Request, collect};
use hyper_web_lsp::create_provider;
use serde_json::json;
use std::{sync::Arc, time::Instant};

fn main() {
    let files = (0..10000)
        .map(|i| {
            (
                format!("file:///fixture/f{i}.ts"),
                format!("export function user{i}(){{return fetch('/users/{i}')}} user{i}()").into(),
            )
        })
        .collect();
    let host = Arc::new(MemoryHost::new("file:///fixture/", 32_000_000, 1, files));
    let provider = create_provider(host, json!({"rootUri":"file:///fixture/"}));
    let handle = provider.attach("W1", json!({}), 24_000_000).unwrap();
    let mut request:Request=serde_json::from_value(json!({
 "contract":"H1","workspaceId":"W1","sessionId":"S1","revision":1,"requestId":"initial",
 "operation":"definition","document":{"uri":"file:///fixture/f0.ts","version":1},"position":{"line":0,"character":52}})).unwrap();
    let cancel = Cancellation::default();
    let start = Instant::now();
    let first = collect(&provider, &handle, &request, &cancel);
    let initial = start.elapsed().as_micros();
    assert_eq!(first.direct(&request).unwrap().name, "user0");
    let mut updates = Vec::new();
    for i in 1..=30 {
        let name = format!("edit{}", i % 10);
        let change = Change::Saved {
            uri: "file:///fixture/f0.ts".into(),
            text: format!("export function {name}(){{return fetch('/users/0')}} {name}()").into(),
        };
        let start = Instant::now();
        request.revision = provider.apply(&handle, &[change]).unwrap().revision;
        request.request_id = format!("save-{i}");
        let page = collect(&provider, &handle, &request, &cancel);
        updates.push(start.elapsed().as_micros());
        assert_eq!(page.direct(&request).unwrap().name, name);
    }
    provider.release(&handle, None, "benchmark complete");
    let mut sorted = updates.clone();
    sorted.sort_unstable();
    println!(
        "{}",
        json!({"files":10000,"memoryHostInitialUs":initial,"saveAndDefinitionUs":updates,"p95Us":sorted[28]})
    );
}
