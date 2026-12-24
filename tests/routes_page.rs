use hyper_lsp_core::*;
use hyper_web_lsp::{WebProvider, create_provider};
use serde_json::json;
use std::sync::Arc;
fn fixture(dynamic: bool) -> (WebProvider, Handle, Request) {
    let mut text: String = (1..=251).map(|i| format!("fetch('/api/{i}');\n")).collect();
    if dynamic {
        text.push_str("fetch(base+'/api/x',{method:m})")
    }
    let host = MemoryHost::new(
        "file:///fixture/",
        1_000_000,
        7,
        [("file:///fixture/a.ts".into(), text.into())].into(),
    );
    let p = create_provider(Arc::new(host), json!({"rootUri":"file:///fixture/"}));
    let h = p.attach("W", json!({}), 500_000).unwrap();
    let r=serde_json::from_value(json!({"contract":"H1","requestId":"one","workspaceId":"W","sessionId":"S","revision":7,"operation":"routes","query":"/api/","limit":200})).unwrap();
    (p, h, r)
}
#[test]
fn reaches_last_call() {
    let (p, h, mut r) = fixture(false);
    let c = Cancellation::default();
    assert!(matches!(p.routes(&h, &r, &c), Err(Status::Partial)));
    let first = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(first.items.len(), 200);
    assert!(first.complete);
    assert_eq!(first.status, Status::Ok);
    r.cursor = Some(first.next_cursor.unwrap());
    r.request_id = "two".into();
    let second = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(second.request_id, "two");
    assert_eq!(second.items.len(), 51);
    assert!(second.next_cursor.is_none());
    assert_eq!(second.items[0].path, "/api/201");
    assert_eq!(second.items[50].path, "/api/251");
}
#[test]
fn keep_partial() {
    let (p, h, mut r) = fixture(true);
    let c = Cancellation::default();
    let first = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(first.status, Status::Partial);
    assert_eq!(first.items.len(), 200);
    r.cursor = first.next_cursor;
    r.request_id = "next".into();
    let page = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(page.status, Status::Partial);
    assert!(!page.complete);
    assert!(!page.reason.unwrap().is_empty());
    assert_eq!(page.items.len(), 52);
    assert_eq!(page.items[51].method, "ANY");
    assert_eq!(page.items[51].confidence, Confidence::Inferred);
}
#[test]
fn reject_replay() {
    let (p, h, mut r) = fixture(false);
    let c = Cancellation::default();
    r.cursor = p.routes_page(&h, &r, &c).unwrap().next_cursor;
    r.request_id = "next".into();
    let stale = |q: &Request| assert!(matches!(p.routes_page(&h, q, &c), Err(Status::Stale)));
    let mut q = r.clone();
    q.session_id = "other".into();
    stale(&q);
    let mut q = r.clone();
    q.query = Some("/api/2".into());
    stale(&q);
    let mut q = r.clone();
    q.workspace_id = "other".into();
    stale(&q);
    let stop = Cancellation::default();
    stop.cancel();
    assert!(matches!(
        p.routes_page(&h, &r, &stop),
        Err(Status::Cancelled)
    ));
    let mut q = r.clone();
    q.cursor.as_mut().unwrap().push('0');
    stale(&q);
    let (other, foreign, _) = fixture(false);
    assert!(matches!(
        other.routes_page(&foreign, &r, &c),
        Err(Status::Stale)
    ));
    assert!(p.routes_page(&foreign, &r, &c).is_err());
    let uri = "file:///fixture/a.ts";
    let text = h.read("S", uri).unwrap().text;
    p.apply(
        &h,
        &[Change::Edit {
            session: "S".into(),
            document: Document {
                uri: uri.into(),
                version: 2,
            },
            text,
        }],
    )
    .unwrap();
    stale(&r);
    p.apply(
        &h,
        &[Change::Saved {
            uri: uri.into(),
            text: "fetch('/api/new')".into(),
        }],
    )
    .unwrap();
    stale(&r);
    r.revision = h.revision();
    stale(&r);
}
