#![cfg(not(feature = "persistent"))]
use hyper_lsp_core::{
    editor::{Action, Editor, Entry},
    shared::Runtime,
    *,
};
use hyper_web_lsp::{Project, WebAnalysis};
use serde_json::json;
use std::sync::Arc;

#[test]
fn references_reach_10001() {
    let mut p = Project::default();
    p.put("api.ts", "export const x=1");
    for i in 0..100 {
        p.put(
            &format!("u{i:02}.ts"),
            &format!(
                "import {{x}} from './api';\n{}",
                "x;\n".repeat(99 + usize::from(i == 99))
            ),
        );
    }
    let mut q = json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":7,"requestId":"start","operation":"references","document":{"uri":"file:///fixture/api.ts","version":1},"position":{"line":0,"character":13},"includeDeclaration":false,"limit":200});
    let mut seen = 0usize;
    for page in 0..51 {
        let r = p.query(&q, false);
        assert_eq!(r["status"], "partial");
        let rows = r["items"].as_array().unwrap();
        assert_eq!(rows.len(), if page == 50 { 1 } else { 200 });
        for item in rows {
            let file = (seen / 100).min(99);
            assert_eq!(item["uri"], format!("file:///fixture/u{file:02}.ts"));
            assert_eq!(item["range"]["start"]["line"], seen - file * 100);
            seen += 1;
        }
        q["cursor"] = r["nextCursor"].clone();
        assert_eq!(q["cursor"].is_null(), page == 50);
    }
    assert_eq!(seen, 10001);
}

#[test]
fn completions_reach_10001() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/app.ts";
    let rt = Runtime::new("W", root, Arc::new(Budget::new(100_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, root, 2_000_000).unwrap();
    let mut text: String = (0..10001)
        .map(|i| format!("const row{i:05}=0;\n"))
        .collect();
    text.push_str("row");
    rt.apply(&[Change::Saved {
        uri: uri.into(),
        text: text.into(),
    }])
    .unwrap();
    let p = web.provider(rt.session("A").unwrap()).unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let e = Editor::new(&h, "A", &|| 1, Some(&p));
    let mut next = Some(e.query(
        "all",
        Some(Document {
            uri: uri.into(),
            version: 1,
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
    let mut seen = 0usize;
    for page in 0..51 {
        let r = e.run(next.take().unwrap(), &Cancellation::default());
        assert_eq!(r.status, Status::Partial);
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
    assert_eq!(seen, 10001);
    assert_eq!(web.parses(), 1);
}
