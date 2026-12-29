use hyper_lsp_core::{hosted::*, shared::Runtime, *};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::sync::Arc;

const ROOT: &str = "file:///fixture/";
const URI: &str = "file:///fixture/a.ts";
fn saved(text: &str) -> Change {
    Change::Saved {
        uri: URI.into(),
        text: text.into(),
    }
}
fn symbols(p: &hyper_web_lsp::WebProvider, h: &Handle, id: &str) -> Page {
    let r=serde_json::from_value(json!({"contract":"H1","requestId":"q","workspaceId":"W","sessionId":id,"revision":h.revision(),"operation":"workspaceSymbol","query":""})).unwrap();
    collect(p, h, &r, &Cancellation::default())
}
#[test]
fn shared_entry_points() {
    let budget = Arc::new(Budget::new(8_000_000));
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    rt.apply(&[saved("export class Alpha {}")]).unwrap();
    let a = rt.session("A").unwrap();
    let b = rt.session("B").unwrap();
    let p = web.provider(a).unwrap();
    let q = web.provider(b).unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let k = q.attach("W", json!({}), 1_000_000).unwrap();
    let first = symbols(&p, &h, "A");
    assert_eq!(first.items[0].name, "Alpha");
    let generation = || k.revision();
    let v = Hosted::new(&k, "B", &generation, Some(&q));
    let d = Document {
        uri: URI.into(),
        version: k.read("B", URI).unwrap().version,
    };
    let page = v.structure(&v.query("s", d, None, 20), &Cancellation::default());
    assert_eq!(page.items[0].selection.start.character, 13);
    assert_eq!(symbols(&p, &h, "A").items.len(), 1);
    assert_eq!(web.parses(), 1);
    p.release(&h, None, "done");
    q.release(&k, None, "done");
    assert_eq!(budget.in_use(), 0);
}

fn connect(rt: &Runtime, web: &WebAnalysis, id: &str) -> (hyper_web_lsp::WebProvider, Handle) {
    let p = web.provider(rt.session(id).unwrap()).unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    (p, h)
}
fn edit(session: &str, text: &str) -> Change {
    Change::Edit {
        session: session.into(),
        document: Document {
            uri: URI.into(),
            version: 2,
        },
        text: text.into(),
    }
}
#[test]
fn isolated_drafts_and_base() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (a, h) = connect(&rt, &web, "A");
    let (b, k) = connect(&rt, &web, "B");
    let (clean, l) = connect(&rt, &web, "C");
    rt.apply(&[
        saved("class Base{}"),
        edit("A", "class Left{}"),
        edit("B", "class Right{}"),
    ])
    .unwrap();
    assert_eq!(symbols(&a, &h, "A").items[0].name, "Left");
    assert_eq!(symbols(&b, &k, "B").items[0].name, "Right");
    assert_eq!(symbols(&clean, &l, "C").items[0].name, "Base");
    assert_eq!(web.parses(), 3);
    let generation = || h.revision();
    let va = Hosted::new(&h, "A", &generation, Some(&a));
    let stale = va.query(
        "before",
        Document {
            uri: URI.into(),
            version: 2,
        },
        None,
        20,
    );
    rt.apply(&[Change::Close {
        session: "A".into(),
        uri: URI.into(),
    }])
    .unwrap();
    assert_eq!(
        va.structure(&stale, &Cancellation::default()).status,
        Status::Stale
    );
    assert_eq!(symbols(&a, &h, "A").items[0].name, "Base");
    assert_eq!(symbols(&b, &k, "B").items[0].name, "Right");
    assert_eq!(web.parses(), 3);
    rt.apply(&[saved("class Base{}")]).unwrap();
    assert_eq!(symbols(&clean, &l, "C").items[0].name, "Base");
    assert_eq!(web.parses(), 3);
    rt.apply(&[saved("class Changed{}")]).unwrap();
    assert_eq!(symbols(&clean, &l, "C").items[0].name, "Changed");
    assert_eq!(symbols(&b, &k, "B").items[0].name, "Right");
    assert_eq!(web.parses(), 4);
    rt.revoke();
    assert!(symbols(&a, &h, "A").items.is_empty());
}

fn put(path: &str, text: &str) -> Change {
    Change::Saved {
        uri: format!("{ROOT}{path}"),
        text: text.into(),
    }
}
#[test]
fn vue_template_and_js_routes() {
    let budget = Arc::new(Budget::new(8_000_000));
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let js: String = (1..=251).map(|i| format!("fetch('/api/{i}');\n")).collect();
    rt.apply(&[
        put("a.js", &js),
        put(
            "src/Users.vue",
            include_str!("../examples/users/src/Users.vue"),
        ),
        put(
            "src/api/user.ts",
            include_str!("../examples/users/src/api/user.ts"),
        ),
        put(
            "tsconfig.json",
            include_str!("../examples/users/tsconfig.json"),
        ),
    ])
    .unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let uri = format!("{ROOT}src/Users.vue");
    let doc = Document {
        uri: uri.clone(),
        version: h.read("A", &uri).unwrap().version,
    };
    let req:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"sessionId":"A","requestId":"def","operation":"definition","document":doc,"position":{"line":0,"character":27}})).unwrap();
    let c = Cancellation::default();
    let t = std::time::Instant::now();
    let page = collect(&p, &h, &req, &c);
    let cold = t.elapsed();
    let item = page.direct(&req).unwrap();
    assert_eq!(item.uri, format!("{ROOT}src/api/user.ts"));
    assert_eq!(
        (item.range.start.character, item.range.end.character),
        (16, 20)
    );
    let count = web.parses();
    let mut r:Request=serde_json::from_value(json!({"contract":"H1","requestId":"routes","workspaceId":"W","sessionId":"A","revision":h.revision(),"operation":"routes","query":"/api/","limit":200})).unwrap();
    let first = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(first.items.len(), 200);
    r.cursor = first.next_cursor;
    let next = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(next.items.len(), 51);
    assert_eq!(next.items[0].path, "/api/201");
    assert_eq!(next.items[50].path, "/api/251");
    // The independent route source is first needed by the route query.
    assert_eq!(web.parses(), count + 1);
    let count = web.parses();
    let generation = || h.revision();
    let v = Hosted::new(&h, "A", &generation, Some(&p));
    let result = v.structure(&v.query("s", doc, None, 50), &c);
    assert!(matches!(result.status, Status::Ok | Status::Partial));
    let mut samples = vec![];
    for _ in 0..20 {
        let t = std::time::Instant::now();
        assert!(collect(&p, &h, &req, &c).direct(&req).is_some());
        samples.push(t.elapsed());
    }
    samples.sort();
    assert_eq!(web.parses(), count);
    eprintln!(
        "fixture cold={cold:?} warm_p95={:?} peak={} retained={} parses={count}",
        samples[18],
        budget.peak(),
        budget.in_use()
    );
    let stop = Cancellation::default();
    stop.cancel();
    assert!(matches!(
        p.routes_page(&h, &r, &stop),
        Err(Status::Cancelled)
    ));
    rt.apply(&[put("a.js", "fetch(base+'/api/x',{method:m})")])
        .unwrap();
    assert!(matches!(p.routes_page(&h, &r, &c), Err(Status::Stale)));
    r.cursor = None;
    r.revision = h.revision();
    let partial = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(partial.status, Status::Partial);
    assert_eq!(partial.items[0].method, "ANY");
    assert_eq!(web.parses(), count + 1);
    p.release(&h, None, "done");
    assert_eq!(budget.in_use(), 0);
}

#[test]
fn late_invalidation_and_module_binding() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let other = shared::Analysis {
        provider: "other".into(),
        version: 1,
        config: "same".into(),
    };
    rt.install(other.clone(), 1024, |_, _, _| Ok(vec![7]))
        .unwrap();
    let a = rt.session("A").unwrap();
    let p = web.provider(a.clone()).unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let cfg = r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#;
    rt.apply(&[put("tsconfig.json",cfg),saved("import {Parent as P} from '@/index'; class A extends P { override run(x: number): void {} }"),put("src/base.ts","export class Base { run(x: number): void {} }"),put("src/index.ts","export {Base as Parent} from './base'"),put("src/other.ts","export class Base { run(x: number): void {} }")]).unwrap();
    let c = Cancellation::default();
    let other_view = a.view(&other, URI).unwrap();
    let old = a.facts(&other_view, &c).unwrap();
    let generation = || h.revision();
    let v = Hosted::new(&h, "A", &generation, Some(&p));
    let query = || {
        v.query(
            "q",
            Document {
                uri: URI.into(),
                version: h.read("A", URI).unwrap().version,
            },
            None,
            40,
        )
    };
    let prior = query();
    let links = v.relations(&prior, &c);
    assert_eq!(links.status, Status::Partial);
    assert_eq!(links.items.len(), 1);
    assert_eq!(links.items[0].kind, RelationKind::Override);
    assert_eq!(
        links.items[0].target.document.uri,
        format!("{ROOT}src/base.ts")
    );
    assert_eq!(links.items[0].target.selection.start.character, 20);
    // The same-name other.ts is not referenced until the barrel changes.
    assert_eq!(web.parses(), 3);
    rt.invalidate(web.spec(), &[URI]).unwrap();
    assert_eq!(v.relations(&prior, &c).status, Status::Stale);
    assert!(Arc::ptr_eq(&old, &a.facts(&other_view, &c).unwrap()));
    assert_eq!(v.relations(&query(), &c).items.len(), 1);
    assert_eq!(web.parses(), 4);
    rt.apply(&[put(
        "src/base.ts",
        "export class Base { run(x: number): void; run(x: number): void {} }",
    )])
    .unwrap();
    let ambiguous = v.relations(&query(), &c);
    assert_eq!(ambiguous.status, Status::Partial);
    assert!(ambiguous.items.is_empty());
    assert_eq!(web.parses(), 5);
    rt.apply(&[put(
        "src/index.ts",
        "export {Base as Parent} from './other'",
    )])
    .unwrap();
    assert_eq!(
        v.relations(&query(), &c).items[0].target.document.uri,
        format!("{ROOT}src/other.ts")
    );
    // Reparse the barrel and extract the newly reachable target.
    assert_eq!(web.parses(), 7);
    rt.apply(&[Change::Renamed {
        old: format!("{ROOT}src/other.ts"),
        uri: format!("{ROOT}src/moved.ts"),
    }])
    .unwrap();
    assert!(v.relations(&query(), &c).items.is_empty());
    rt.apply(&[Change::Deleted {
        uri: format!("{ROOT}src/moved.ts"),
    }])
    .unwrap();
    assert!(v.relations(&query(), &c).items.is_empty());
}

#[test]
fn compact_budget_fails_closed() {
    let budget = Arc::new(Budget::new(2_000_000));
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 8192).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    // Leave room for the attached slice and Core slot, but not a live projection.
    let peer = budget.reserve(2_000_000 - 1_000_000 - 8192).unwrap();
    // A small source with many rows can exceed the output allowance.
    rt.apply(&[saved(&"class A{}\n".repeat(8))]).unwrap();
    assert_eq!(symbols(&p, &h, "A").status, Status::BudgetExceeded);
    drop(peer);
    assert_eq!(budget.in_use(), 0);
    rt.apply(&[saved("class Single{}")]).unwrap();
    assert_eq!(symbols(&p, &h, "A").items[0].name, "Single");
}

#[test]
fn unsaved_new_file_is_enumerated_only_in_its_own_session() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (a, h) = connect(&rt, &web, "A");
    let (b, k) = connect(&rt, &web, "B");
    let (clean, l) = connect(&rt, &web, "C");
    rt.apply(&[edit("A", "class Left{}")]).unwrap();
    let names = |p: &hyper_web_lsp::WebProvider, h: &Handle, s: &str| {
        symbols(p, h, s)
            .items
            .into_iter()
            .map(|i| i.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&a, &h, "A"), ["Left"]);
    assert!(names(&b, &k, "B").is_empty());
    assert!(names(&clean, &l, "C").is_empty());
    rt.apply(&[edit("B", "class Right{}")]).unwrap();
    assert_eq!(names(&b, &k, "B"), ["Right"]);
    assert_eq!(names(&a, &h, "A"), ["Left"]);
    assert_eq!(web.parses(), 2);
    rt.apply(&[saved("class Left{}")]).unwrap();
    assert_eq!(names(&clean, &l, "C"), ["Left"]);
    assert_eq!(names(&b, &k, "B"), ["Right"]);
    assert_eq!(names(&a, &h, "A"), ["Left"]);
    assert_eq!(web.parses(), 3);
    rt.apply(&[Change::Close {
        session: "B".into(),
        uri: URI.into(),
    }])
    .unwrap();
    assert_eq!(names(&b, &k, "B"), ["Left"]);
    assert_eq!(web.parses(), 3);
    assert!(
        rt.apply(&[Change::Edit {
            session: "A".into(),
            document: Document {
                uri: "file:///other/x.ts".into(),
                version: 2
            },
            text: "class Outside{}".into()
        }])
        .is_err()
    );
    assert_eq!(names(&a, &h, "A"), ["Left"]);
    assert!(h.read("B", URI).is_err());
}

fn route_request(h: &Handle, needle: &str) -> Request {
    serde_json::from_value(json!({
        "contract":"H1","requestId":"first","workspaceId":"W",
        "sessionId":"A","revision":h.revision(),"operation":"routes",
        "query":needle,"limit":200
    }))
    .unwrap()
}

#[test]
fn routes_defer_unrelated_files_without_losing_dynamic_hits() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    rt.apply(&[
        put(
            "api.js",
            include_str!("fixtures/ruoyi/src/api/system/user.js"),
        ),
        put(
            "widget.vue",
            "<script>export function draw(){requestAnimationFrame(draw)}</script>",
        ),
        put("local.ts", "export const hidden=42"),
        put("b.ts", "fetch('/system/user/list', {method: verb});"),
    ])
    .unwrap();
    let c = Cancellation::default();
    let mut request = route_request(&h, "/");
    let first = p.routes_page(&h, &request, &c).unwrap();
    assert_eq!(first.status, Status::Partial);
    assert!(!first.complete);
    let hits: Vec<_> = first
        .items
        .iter()
        .filter(|r| r.path == "/system/user/list")
        .collect();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].method, "GET");
    assert_eq!(hits[0].confidence, Confidence::Exact);
    assert_eq!(hits[0].range.start.line, 6);
    assert_eq!(hits[1].method, "ANY");
    assert_eq!(hits[1].confidence, Confidence::Inferred);
    assert_eq!(web.parses(), 2);
    rt.apply(&[put("local.ts", "export const hidden=43")])
        .unwrap();
    request.revision = h.revision();
    assert_eq!(
        p.routes_page(&h, &request, &c).unwrap().items.len(),
        first.items.len()
    );
    assert_eq!(web.parses(), 2);
    rt.apply(&[put(
        "local.ts",
        "export const hidden=43; axios.get('/added')",
    )])
    .unwrap();
    request.revision = h.revision();
    assert!(
        p.routes_page(&h, &request, &c)
            .unwrap()
            .items
            .iter()
            .any(|r| r.path == "/added")
    );
    assert_eq!(web.parses(), 3);
    assert!(
        symbols(&p, &h, "A")
            .items
            .iter()
            .any(|i| i.name == "hidden")
    );
    assert_eq!(web.parses(), 4);
}

#[test]
fn route_filter_keeps_syntax_gap_and_vue_expressions() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    rt.apply(&[
        put(
            "a.vue",
            r#"<template><button @click="fetch('/static/a')"/></template>"#,
        ),
        put(
            "b.ts",
            "request /*gap*/ ({url:'/dynamic',method:runtime}); axios.get<string>('/static/b')",
        ),
        put("bad.js", "const broken = ;"),
    ])
    .unwrap();
    let c = Cancellation::default();
    let mut r = route_request(&h, "/static/");
    let first = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(first.status, Status::Partial);
    assert!(!first.complete);
    assert_eq!(
        first
            .items
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        ["/static/a", "/static/b"]
    );
    assert!(first.reason.unwrap().contains("syntax"));
    rt.apply(&[put("bad.js", "const fixed = true")]).unwrap();
    r.revision = h.revision();
    let second = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(second.status, Status::Ok);
    assert!(second.complete);
    r.query = Some("/dynamic".into());
    let dynamic = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(dynamic.status, Status::Partial);
    assert_eq!(dynamic.items[0].method, "ANY");
}

#[test]
fn route_scan_keeps_declaration_reachability() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    rt.apply(&[
        put("use.ts", "import type {T} from './dep'; export type X=T"),
        put("dep.d.ts", "export interface T {"),
        put("caller.ts", "axios.post('/static', data)"),
    ])
    .unwrap();
    let c = Cancellation::default();
    let r = route_request(&h, "/");
    let page = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.status, Status::Partial);
    assert!(!page.complete);
    assert_eq!(web.parses(), 3);
}

#[cfg(all(windows, feature = "persistent"))]
#[test]
fn persistent_provider_reopens_only_authorized_saved_facts() {
    let path = std::env::temp_dir().join(format!(
        "web-shared-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let budget = Arc::new(Budget::new(8_000_000));
    for (round, (expected_calls, hits, writes)) in
        [(1, 0, 1), (0, 1, 0), (1, 0, 1)].into_iter().enumerate()
    {
        let start = std::time::Instant::now();
        let rt = Runtime::open_cached("W", ROOT, budget.clone(), &path, 4_000_000).unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
        let (a, h) = connect(&rt, &web, "A");
        let (b, k) = connect(&rt, &web, "B");
        let text = if round == 2 {
            "export class Changed {}"
        } else {
            "export class Base {} // never-save-comment-7851"
        };
        let name = if round == 2 { "Changed" } else { "Base" };
        rt.apply(&[saved(text)]).unwrap();
        let opened = start.elapsed();
        let g = || k.revision();
        let view = Hosted::new(&k, "B", &g, Some(&b));
        let d = Document {
            uri: URI.into(),
            version: k.read("B", URI).unwrap().version,
        };
        let cancelled = Cancellation::default();
        cancelled.cancel();
        assert_eq!(
            view.structure(&view.query("stop", d.clone(), None, 20), &cancelled)
                .status,
            Status::Cancelled
        );
        assert_eq!(web.parses(), 0);
        let t = std::time::Instant::now();
        assert_eq!(symbols(&a, &h, "A").items[0].name, name);
        let first = t.elapsed();
        let t = std::time::Instant::now();
        let page = view.structure(&view.query("s", d, None, 20), &Cancellation::default());
        assert_eq!(page.items[0].name, name);
        assert_eq!(page.items[0].selection.start.character, 13);
        let hot = t.elapsed();
        let stats = rt.cache_stats().unwrap();
        assert_eq!(
            (web.parses(), stats.hits, stats.writes),
            (expected_calls, hits, writes)
        );
        eprintln!(
            "disk round={round} open={opened:?} first={first:?} second={hot:?} calls={} peak={} {stats:?}",
            web.parses(),
            budget.peak()
        );
        if round == 0 {
            rt.apply(&[edit("A", "class DraftOnly7851{}")]).unwrap();
            assert_eq!(symbols(&a, &h, "A").items[0].name, "DraftOnly7851");
            assert_eq!(symbols(&b, &k, "B").items[0].name, "Base");
            assert_eq!(rt.cache_stats().unwrap().writes, 1);
        }
        if round == 2 {
            rt.invalidate(web.spec(), &[URI]).unwrap();
            assert_eq!(symbols(&a, &h, "A").items[0].name, "Changed");
            assert_eq!(web.parses(), 2);
            rt.try_revoke().unwrap();
            assert!(symbols(&a, &h, "A").items.is_empty());
        }
        a.release(&h, None, "done");
        b.release(&k, None, "done");
        drop((a, b, h, k, rt));
        assert_eq!(budget.in_use(), 0);
        if round == 0 {
            let data = std::fs::read(path.join("index-v1.sqlite")).unwrap();
            for secret in ["DraftOnly7851", "never-save-comment-7851"] {
                assert!(
                    !data
                        .windows(secret.len())
                        .any(|window| window == secret.as_bytes())
                );
            }
            assert!(matches!(
                Runtime::open_cached("other", ROOT, budget.clone(), &path, 4_000_000),
                Err(Error::Denied)
            ));
        }
    }
    std::fs::remove_dir_all(path).unwrap();
}

#[cfg(all(windows, feature = "persistent"))]
#[test]
fn reopened_config_rebinds_without_reusing_old_edges() {
    let path = std::env::temp_dir().join(format!(
        "web-alias-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    for (i, target) in ["one", "two", "missing"].iter().enumerate() {
        let rt = Runtime::open_cached(
            "W",
            ROOT,
            Arc::new(Budget::new(8_000_000)),
            &path,
            4_000_000,
        )
        .unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
        let cfg = json!({"compilerOptions":{"paths":{"@/service":[target]}}}).to_string();
        rt.apply(&[
            put("tsconfig.json", &cfg),
            saved("import {I} from '@/service'; class A implements I {}"),
            put("one.ts", "export interface I {}"),
            put("two.ts", "export interface I {}"),
        ])
        .unwrap();
        let (p, h) = connect(&rt, &web, "A");
        let generation = || h.revision();
        let view = Hosted::new(&h, "A", &generation, Some(&p));
        let query = view.query(
            "links",
            Document {
                uri: URI.into(),
                version: 1,
            },
            None,
            20,
        );
        let result = view.relations(&query, &Cancellation::default());
        if i == 2 {
            assert_eq!(result.status, Status::Partial);
            assert!(result.items.is_empty());
        } else {
            assert_eq!(result.items.len(), 1);
            assert_eq!(
                result.items[0].target.document.uri,
                format!("{ROOT}{target}.ts")
            );
        }
        assert_eq!(web.parses(), [2, 1, 0][i]);
        assert_eq!(rt.cache_stats().unwrap().hits, [0, 1, 1][i]);
        p.release(&h, None, "done");
    }
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn ruoyi_static_vite_alias_tracks_authorized_config() {
    use hyper_lsp_core::editor::{Action, Editor, Entry};
    let config = r#"import { defineConfig, loadEnv } from 'vite'
import path from 'path'
export default defineConfig(({ mode, command }) => {
 const env = loadEnv(mode, process.cwd())
 return {plugins: makePlugins(env),resolve:{alias:{'~':path.resolve(__dirname,'./'),
 // static root alias
 '@':path.resolve(__dirname,'./src')
 }}}
})"#;
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(24_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let page = "src/views/system/user/index.vue";
    let api = "src/api/system/user.js";
    let text = include_str!("fixtures/ruoyi/src/views/system/user/index.vue");
    let js = include_str!("fixtures/ruoyi/src/api/system/user.js");
    rt.apply(&[put(page, text), put(api, js), put("vite.config.js", config)])
        .unwrap();
    let editor = Editor::new(&h, "A", &|| 1, Some(&p));
    let doc = Document {
        uri: format!("{ROOT}{page}"),
        version: 1,
    };
    let site = Position {
        line: 247,
        character: 4,
    };
    let c = Cancellation::default();
    let ticket = || editor.query("hover", Some(doc.clone()), Action::Hover(site), 10);
    let check = |resolved: bool| {
        let q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"requestId":"def","sessionId":"A","operation":"definition","document":doc,"position":site})).unwrap();
        let nav = collect(&p, &h, &q, &c);
        let hover = editor.run(ticket(), &c);
        if resolved {
            let target = nav
                .direct(&q)
                .expect("Vite mapping should resolve listUser");
            assert_eq!(target.uri, format!("{ROOT}{api}"));
            assert!(
                matches!(&hover.items[..],[Entry::Hover{source,..}] if source.document.uri==target.uri&&source.range==target.range)
            );
        } else {
            assert!(nav.items.is_empty() && hover.items.is_empty());
            assert_eq!(nav.status, Status::Partial);
        }
    };
    check(true);
    rt.apply(&[put("tsconfig.json", "{")]).unwrap();
    check(false);
    rt.apply(&[Change::Deleted {
        uri: format!("{ROOT}tsconfig.json"),
    }])
    .unwrap();
    check(true);
    let old = ticket();
    let parses = web.parses();
    check(true);
    assert_eq!(web.parses(), parses);
    for bad in [
        config.replace("'./src'", "process.env.DIR"),
        config.replace("'./src'", "'../src'"),
        config.replace("from 'path'", "from './fake'"),
        config.replace("const env", "const path=other; const env"),
        config.replace("return {", "return {...dynamic,"),
        config.replace("return {", "if(mode) return {};return {"),
        config.replace("'@':", "'@':'wrong','@':"),
        config.replace("'@':", "...other,'@':"),
        config.replace("'@':", "[key]:"),
        config.replace("'@':", "'@/api':'other','@':"),
        format!("/*{config}*/"),
    ] {
        rt.apply(&[put("vite.config.js", &bad)]).unwrap();
        check(false);
    }
    assert_eq!(editor.run(old, &c).status, Status::Stale);
    rt.apply(&[
        put("vite.config.js", config),
        put("src/api/system/user.ts", "export function listUser(){}"),
    ])
    .unwrap();
    check(false);
    rt.apply(&[Change::Deleted {
        uri: format!("{ROOT}src/api/system/user.ts"),
    }])
    .unwrap();
    check(true);
    rt.apply(&[Change::Deleted {
        uri: format!("{ROOT}vite.config.js"),
    }])
    .unwrap();
    check(false);
}

#[test]
fn ruoyi_user_flow_across_shared_provider_surfaces() {
    use hyper_lsp_core::editor::{Action, Editor, Entry};
    const API: &str = "src/api/system/user.js";
    const VIEW: &str = "src/views/system/user/index.vue";
    let api = include_str!("fixtures/ruoyi/src/api/system/user.js");
    let budget = Arc::new(Budget::new(24_000_000));
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    rt.apply(&[
        put(
            "tsconfig.json",
            include_str!("fixtures/ruoyi/tsconfig.json"),
        ),
        put(API, api),
        put(
            VIEW,
            include_str!("fixtures/ruoyi/src/views/system/user/index.vue"),
        ),
    ])
    .unwrap();
    let (a, h) = connect(&rt, &web, "A");
    let (b, k) = connect(&rt, &web, "B");
    let source = format!("{ROOT}{VIEW}");
    let target = format!("{ROOT}{API}");
    let c = Cancellation::default();
    let doc = Document {
        uri: source.clone(),
        version: 1,
    };
    let site = Position {
        line: 247,
        character: 4,
    };
    let check = |provider: &hyper_web_lsp::WebProvider,
                 handle: &Handle,
                 session: &str,
                 draft: bool| {
        let start = std::time::Instant::now();
        let before = web.parses();
        let request: Request = serde_json::from_value(json!({
            "contract":"H1","workspaceId":"W","sessionId":session,"revision":handle.revision(),
            "requestId":"def","operation":"definition","document":doc,"position":site
        }))
        .unwrap();
        let nav = collect(provider, handle, &request, &c);
        let hit = nav.direct(&request).expect("unique listUser definition");
        assert_eq!(hit.uri, target);
        assert_eq!(hit.name, "listUser");
        let line = if draft { 5 } else { 4 };
        assert_eq!(
            hit.range,
            Range {
                start: Position {
                    line,
                    character: 16
                },
                end: Position {
                    line,
                    character: 24
                }
            }
        );
        let generation = || handle.revision();
        let editor = Editor::new(handle, session, &generation, Some(provider));
        let ask = |action| editor.run(editor.query("user", Some(doc.clone()), action, 10), &c);
        let hover = ask(Action::Hover(site));
        let [
            Entry::Hover {
                source, signature, ..
            },
        ] = &hover.items[..]
        else {
            panic!("hover: {:?}", hover.status)
        };
        assert_eq!(source.document.uri, hit.uri);
        assert_eq!(source.document.version, if draft { 2 } else { 1 });
        assert_eq!(source.range, hit.range);
        assert_eq!(
            signature,
            if draft {
                "listUser(filters)"
            } else {
                "listUser(query)"
            }
        );
        let help = ask(Action::SignatureHelp(Position {
            line: 247,
            character: 11,
        }));
        assert!(
            matches!(&help.items[..],[Entry::SignatureHelp{signatures,active_parameter:Some(0),..}] if signatures.as_slice()==std::slice::from_ref(signature))
        );
        let mut routes = route_request(handle, "/");
        routes.session_id = session.into();
        let page = provider.routes_page(handle, &routes, &c).unwrap();
        assert_eq!(page.status, Status::Partial);
        assert!(!page.complete && page.next_cursor.is_none());
        let paths = page
            .items
            .iter()
            .filter(|r| {
                r.uri == target
                    && r.method == "GET"
                    && matches!(r.path.as_str(), "/system/user/list" | "/system/user/edited")
            })
            .map(|r| r.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [if draft {
                "/system/user/edited"
            } else {
                "/system/user/list"
            }]
        );
        let delta = web.parses() - before;
        eprintln!(
            "ruoyi-flow session={session} draft={draft} parses={delta} elapsed_us={} lease_peak_bytes={} lease_live_bytes={}",
            start.elapsed().as_micros(),
            budget.peak(),
            budget.in_use()
        );
        delta
    };
    assert!(check(&a, &h, "A", false) > 0);
    assert_eq!(check(&b, &k, "B", false), 0);
    let revision = || h.revision();
    let editor = Editor::new(&h, "A", &revision, Some(&a));
    let old = editor.query("old", Some(doc.clone()), Action::Hover(site), 10);
    let edited = format!(
        "// 😀\r\n{}",
        api.replacen("listUser(query)", "listUser(filters)", 1)
            .replacen("params: query", "params: filters", 1)
            .replacen("/system/user/list", "/system/user/edited", 1)
    );
    rt.apply(&[Change::Edit {
        session: "A".into(),
        document: Document {
            uri: target.clone(),
            version: 2,
        },
        text: edited.into(),
    }])
    .unwrap();
    assert_eq!(editor.run(old, &c).status, Status::Stale);
    assert_eq!(check(&a, &h, "A", true), 1);
    assert_eq!(check(&b, &k, "B", false), 0);
    rt.apply(&[Change::Close {
        session: "A".into(),
        uri: target.clone(),
    }])
    .unwrap();
    assert_eq!(check(&a, &h, "A", false), 0);
    a.release(&h, None, "done");
    b.release(&k, None, "done");
    assert_eq!(budget.in_use(), 0);
}

#[test]
fn ruoyi_routes_before_typescript_barrel_navigation() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    rt.apply(&[
        saved("import {users as load} from './index';\nload({})"),
        put(
            "index.ts",
            "export {listUser as users} from '@/api/system/user'",
        ),
        put(
            "tsconfig.json",
            include_str!("fixtures/ruoyi/tsconfig.json"),
        ),
        put(
            "src/api/system/user.js",
            include_str!("fixtures/ruoyi/src/api/system/user.js"),
        ),
    ])
    .unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let c = Cancellation::default();
    let routes = p
        .routes_page(&h, &route_request(&h, "/system/user/list"), &c)
        .unwrap();
    assert!(
        routes
            .items
            .iter()
            .any(|r| r.path == "/system/user/list" && r.method == "GET")
    );
    let query = || {
        let req: Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"sessionId":"A","requestId":"def","operation":"definition","document":{"uri":URI,"version":1},"position":{"line":1,"character":2}})).unwrap();
        collect(&p, &h, &req, &c)
    };
    let found = query();
    assert_eq!(found.items.len(), 1);
    let hit = &found.items[0];
    assert_eq!(hit.uri, format!("{ROOT}src/api/system/user.js"));
    assert_eq!(
        (
            hit.range.start.line,
            hit.range.start.character,
            hit.range.end.character
        ),
        (4, 16, 24)
    );
    let before = web.parses();
    assert_eq!(query().items.len(), 1);
    assert_eq!(before, web.parses());
    rt.apply(&[put(
        "index.ts",
        "export {listUser as users} from './missing'",
    )])
    .unwrap();
    let missing = query();
    assert!(missing.items.is_empty());
    assert_eq!(missing.status, Status::Partial);
    assert_eq!(web.parses(), before + 1);
}

#[cfg(windows)]
#[test]
fn released_batch_requires_fresh_authorization() {
    let budget = Arc::new(Budget::new(8_000_000));
    #[cfg(feature = "persistent")]
    let path = std::env::temp_dir().join(format!(
        "web-release-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    #[cfg(feature = "persistent")]
    let rt = {
        std::fs::create_dir(&path).unwrap();
        Runtime::open_cached("W", ROOT, budget.clone(), &path, 4_000_000).unwrap()
    };
    #[cfg(not(feature = "persistent"))]
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let session = rt.session("A").unwrap();
    let p = web.provider(session.clone()).unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let c = Cancellation::default();
    let source = "export class Base {} // 中文";
    rt.apply(&[saved(source)]).unwrap();
    let revision = h.revision();
    assert_eq!(symbols(&p, &h, "A").items[0].name, "Base");
    assert_eq!(web.parses(), 1);
    assert_eq!(
        rt.release_saved(&session, revision, &[URI], &c).unwrap(),
        source.len()
    );
    assert!(h.read("A", URI).is_err());
    assert!(symbols(&p, &h, "A").items.is_empty());
    rt.apply(&[saved(source)]).unwrap();
    assert!(matches!(
        rt.release_saved(&session, revision, &[URI], &c),
        Err(Error::Stale)
    ));
    assert_eq!(symbols(&p, &h, "A").items[0].name, "Base");
    let parses = if cfg!(feature = "persistent") { 1 } else { 2 };
    assert_eq!(web.parses(), parses);
    #[cfg(feature = "persistent")]
    assert_eq!(rt.cache_stats().unwrap().hits, 1);
    rt.release_saved(&session, h.revision(), &[URI], &c)
        .unwrap();
    rt.apply(&[put("other.ts", "export class Changed {}")])
        .unwrap();
    assert_eq!(symbols(&p, &h, "A").items[0].name, "Changed");
    assert_eq!(web.parses(), parses + 1);
    p.release(&h, None, "done");
    drop((h, p, session, rt));
    assert_eq!(budget.in_use(), 0);
    #[cfg(feature = "persistent")]
    std::fs::remove_dir_all(path).unwrap();
}

#[cfg(all(windows, feature = "persistent"))]
#[test]
fn saved_batch_feeds_provider_after_release_and_reopen() {
    let path = std::env::temp_dir().join(format!(
        "web-batch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let budget = Arc::new(Budget::new(8_000_000));
    let c = Cancellation::default();
    let uris = [URI, "file:///fixture/b.js"];
    for round in 0..3 {
        let rt = Runtime::open_cached("W", ROOT, budget.clone(), &path, 4_000_000).unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
        let session = rt.session("A").unwrap();
        let p = web.provider(session.clone()).unwrap();
        let h = p.attach("W", json!({}), 1_000_000).unwrap();
        let route = if round == 2 { "/new" } else { "/old" };
        rt.apply(&[
            saved("export class Base {}"),
            put("b.js", &format!("fetch('{route}')")),
        ])
        .unwrap();
        let revision = h.revision();
        let views = uris.map(|uri| session.view(web.spec(), uri).unwrap());
        assert!(matches!(session.facts_batch(&[], &c), Err(Error::Invalid)));
        assert_eq!(session.facts_batch(&views, &c).unwrap().len(), 2);
        let expected = [2, 0, 1][round];
        assert_eq!(web.parses(), expected);
        assert_eq!(rt.cache_stats().unwrap().hits, [0, 2, 1][round]);
        assert!(symbols(&p, &h, "A").items.iter().any(|i| i.name == "Base"));
        let page = p.routes_page(&h, &route_request(&h, "/"), &c).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].path, route);
        assert_eq!(web.parses(), expected);
        rt.release_saved(&session, revision, &uris, &c).unwrap();
        assert!(session.facts_batch(&views, &c).is_err());
        assert!(uris.iter().all(|uri| h.read("A", uri).is_err()));
        struct Released(String);
        impl shared::WorkspaceFiles for Released {
            fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
                f(URI)?;
                f("file:///fixture/b.js")
            }
            fn read(&self, uri: &str) -> Result<Arc<str>> {
                match uri {
                    URI => Ok("export class Base {}".into()),
                    "file:///fixture/b.js" => Ok(self.0.as_str().into()),
                    _ => Err(Error::Denied),
                }
            }
        }
        let files = Arc::new(Released(format!("fetch('{route}')")));
        let bound = web.provider_with_files(session.clone(), files).unwrap();
        let bh = bound.attach("W", json!({}), 1_000_000).unwrap();
        let released_revision = bh.revision();
        let before = rt.cache_stats().unwrap().hits;
        let page = bound
            .routes_page(&bh, &route_request(&bh, "/"), &c)
            .unwrap();
        assert_eq!(page.items[0].path, route);
        assert_eq!(rt.cache_stats().unwrap().hits, before + 2);
        assert!(
            symbols(&bound, &bh, "A")
                .items
                .iter()
                .any(|i| i.name == "Base")
        );
        assert_eq!(web.parses(), expected);
        assert_eq!(bh.revision(), released_revision);
        assert!(h.list().is_empty());
        let old = route_request(&bh, "/");
        rt.apply(&[put("other.ts", "export class Changed {}")])
            .unwrap();
        assert!(bound.routes_page(&bh, &old, &c).is_err());
        bound.release(&bh, None, "done");
        p.release(&h, None, "done");
    }
    assert_eq!(budget.in_use(), 0);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn nonresident_sources_in_routes_and_reverse_discovery() {
    struct Files;
    impl shared::WorkspaceFiles for Files {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            f("file:///fixture/b.ts")?;
            f("file:///fixture/c.ts")
        }
        fn read(&self, uri: &str) -> Result<Arc<str>> {
            match uri {
                "file:///fixture/b.ts" => Ok(format!(
                    "/*{}*/import {{Api}} from './a';class B implements Api{{}}",
                    "x".repeat(150_000)
                )
                .into()),
                "file:///fixture/c.ts" => Ok("fetch('/batch/page')".into()),
                _ => Err(Error::Denied),
            }
        }
    }
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    rt.apply(&[saved("export interface Api {}")]).unwrap();
    let session = rt.session("A").unwrap();
    let h = session.handle_with_files(Arc::new(Files));
    let p = hyper_web_lsp::create_provider(h.host.clone(), json!({"rootUri":ROOT}));
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let c = Cancellation::default();
    let page = p.routes_page(&h, &route_request(&h, "/batch"), &c).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].path, "/batch/page");
    let generation = || h.revision();
    let view = Hosted::new(&h, "A", &generation, Some(&p));
    let q = view.query(
        "q",
        Document {
            uri: URI.into(),
            version: 1,
        },
        None,
        20,
    );
    let links = view.relations(&q, &c);
    assert_eq!(links.items.len(), 1);
    assert_eq!(links.items[0].target.document.uri, "file:///fixture/b.ts");
    assert_eq!(session.handle().list().len(), 1);
    rt.apply(&[saved("export interface Other{}")]).unwrap();
    assert_eq!(view.relations(&q, &c).status, Status::Stale);
}

#[test]
fn manifest_routes_hold_only_the_current_page() {
    struct Files;
    impl shared::WorkspaceFiles for Files {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            for i in 1..=251 {
                f(&format!("{ROOT}{i:03}.ts"))?;
            }
            Ok(())
        }
        fn read(&self, uri: &str) -> Result<Arc<str>> {
            let name = uri.strip_prefix(ROOT).unwrap().strip_suffix(".ts").unwrap();
            Ok(format!("fetch('/api/{name}');").into())
        }
    }
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(1_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 200_000).unwrap();
    let p = web
        .provider_with_files(rt.session("A").unwrap(), Arc::new(Files))
        .unwrap();
    let h = p.attach("W", json!({}), 100_000).unwrap();
    let mut req = route_request(&h, "/api");
    let c = Cancellation::default();
    let first = p.routes_page(&h, &req, &c).unwrap();
    assert_eq!(first.items.len(), 200);
    assert_eq!(web.parses(), 251);
    req.cursor = first.next_cursor;
    let last = p.routes_page(&h, &req, &c).unwrap();
    assert_eq!(last.items.len(), 51);
    assert_eq!(last.items[0].path, "/api/201");
    assert_eq!(last.items[50].path, "/api/251");
    req.query = Some("/another".into());
    assert!(matches!(p.routes_page(&h, &req, &c), Err(Status::Stale)));
}

#[test]
fn manifest_tail_preserves_partial_and_discards_failed_traversals() {
    struct Tail(&'static str, bool);
    impl shared::WorkspaceFiles for Tail {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            f(URI)?;
            if self.1 {
                return Err(Error::Unavailable);
            }
            f("file:///fixture/b.ts")
        }
        fn read(&self, uri: &str) -> Result<Arc<str>> {
            Ok(if uri == URI {
                "fetch('/first')"
            } else {
                self.0
            }
            .into())
        }
    }
    for (text, failure) in [
        ("const bad = ;", false),
        ("fetch('/late',{method:verb})", false),
        ("", true),
    ] {
        let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(1_000_000))).unwrap();
        let h = rt
            .session("A")
            .unwrap()
            .handle_with_files(Arc::new(Tail(text, failure)));
        let p = hyper_web_lsp::create_provider(h.host, json!({"rootUri":ROOT}));
        let h = p.attach("W", json!({}), 100_000).unwrap();
        let c = Cancellation::default();
        let mut req = route_request(&h, "/");
        req.limit = Some(1);
        let first = p.routes_page(&h, &req, &c);
        if failure {
            assert!(first.is_err());
            continue;
        }
        let page = first.unwrap();
        assert_eq!(page.status, Status::Partial);
        assert!(!page.complete);
        assert_eq!(page.items[0].path, "/first");
        if text.starts_with("fetch") {
            req.cursor = Some(page.next_cursor.unwrap());
            let next = p.routes_page(&h, &req, &c).unwrap();
            assert_eq!(next.items[0].method, "ANY");
        }
    }
}

#[test]
fn required_manifest_cannot_fallback_to_partial_resident_list() {
    struct Offline;
    impl shared::WorkspaceFiles for Offline {
        fn visit(&self, _: &Cancellation, _: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            Err(Error::Unavailable)
        }
        fn read(&self, _: &str) -> Result<Arc<str>> {
            Err(Error::Denied)
        }
    }
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(1_000_000))).unwrap();
    rt.apply(&[saved("fetch('/only-resident')")]).unwrap();
    let h = rt
        .session("A")
        .unwrap()
        .handle_with_files(Arc::new(Offline));
    let p = hyper_web_lsp::create_provider(h.host, json!({"rootUri":ROOT}));
    let h = p.attach("W", json!({}), 100_000).unwrap();
    assert!(
        p.routes_page(&h, &route_request(&h, "/"), &Cancellation::default())
            .is_err()
    );
    let page = symbols(&p, &h, "A");
    assert_ne!(page.status, Status::Ok);
}

#[test]
fn bound_draft_and_clean_manifest_use_distinct_facts() {
    struct Disk;
    impl shared::WorkspaceFiles for Disk {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            f(URI)
        }
        fn read(&self, uri: &str) -> Result<Arc<str>> {
            if uri != URI {
                return Err(Error::Denied);
            }
            Ok("export class Clean {}".into())
        }
    }
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let a = rt.session("A").unwrap();
    rt.apply(&[edit("A", "export class Draft {}")]).unwrap();
    for (id, name, session) in [("A", "Draft", a), ("B", "Clean", rt.session("B").unwrap())] {
        let p = web.provider_with_files(session, Arc::new(Disk)).unwrap();
        let h = p.attach("W", json!({}), 1_000_000).unwrap();
        let generation = || h.revision();
        let v = Hosted::new(&h, id, &generation, Some(&p));
        let q = v.query(
            "s",
            Document {
                uri: URI.into(),
                version: h.read(id, URI).unwrap().version,
            },
            None,
            20,
        );
        let cancelled = Cancellation::default();
        cancelled.cancel();
        assert_eq!(v.structure(&q, &cancelled).status, Status::Cancelled);
        let page = v.structure(&q, &Cancellation::default());
        assert_eq!(page.items[0].name, name);
        p.release(&h, None, "done");
    }
    assert_eq!(web.parses(), 2);
}

#[test]
fn vue_declaration_ranges_match_core_across_script_blocks() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let src = format!(
        "<template>😀</template>\r\n<script lang='ts'>/*😀*/class Alpha {{}}\r\n</script>\r\n<script setup lang='ts'>{}/*😀*/class Beta {{\r\n}}</script>",
        "//😄\r\n".repeat(250)
    );
    rt.apply(&[put("a.vue", &src)]).unwrap();
    let uri = format!("{ROOT}a.vue");
    let generation = || h.revision();
    let hosted = Hosted::new(&h, "A", &generation, Some(&p));
    let doc = Document {
        version: h.read("A", &uri).unwrap().version,
        uri,
    };
    let page = hosted.structure(
        &hosted.query("span", doc, None, 10),
        &Cancellation::default(),
    );
    assert_eq!(page.items.len(), 2);
    for (row, name) in page.items.iter().zip(["Alpha", "Beta"]) {
        let i = src.find(name).unwrap();
        assert_eq!(row.selection.start, position(&src, i).unwrap());
        assert_eq!(row.selection.end, position(&src, i + name.len()).unwrap());
        assert_eq!(row.range.start, position(&src, i - 6).unwrap());
        assert_eq!(
            row.range.end,
            position(&src, i + src[i..].find('}').unwrap() + 1).unwrap()
        );
    }
}

#[test]
fn desktop_large_source_tail_is_visible_across_entry_points() {
    use hyper_lsp_core::editor::{Action, Editor, Entry, Scope};
    let budget = Arc::new(Budget::new(100_000_000));
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let text = format!(
        "/*{}*/\r\nexport function tailUser(){{}}\r\ntailUser();fetch('/tail');const bad:number='x';",
        "a".repeat(2_000_000)
    );
    rt.apply(&[saved(&text)]).unwrap();
    let doc = Document {
        uri: URI.into(),
        version: h.read("A", URI).unwrap().version,
    };
    let c = Cancellation::default();
    let gen_id = || h.revision();
    let editor = Editor::new(&h, "A", &gen_id, Some(&p));
    let pos = Position {
        line: 2,
        character: 4,
    };
    let ask = |action| editor.run(editor.query("large", Some(doc.clone()), action, 20), &c);
    let page = ask(Action::Completion {
        position: pos,
        trigger: None,
    });
    assert!(
        page.items
            .iter()
            .any(|i| matches!(i,Entry::Completion{label,..} if label=="tailUser")),
        "{:?}",
        page.status
    );
    let page = ask(Action::Diagnostics(Scope::File));
    assert!(
        page.items.iter().any(
            |i| matches!(i,Entry::Diagnostic{rule,..} if rule=="web.incompatible-initializer")
        )
    );
    let hosted = Hosted::new(&h, "A", &gen_id, Some(&p));
    assert_eq!(
        hosted
            .structure(&hosted.query("large", doc.clone(), None, 20), &c)
            .items[0]
            .selection
            .start
            .line,
        1
    );
    let req:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"sessionId":"A","requestId":"def","operation":"definition","document":doc,"position":pos})).unwrap();
    assert_eq!(
        collect(&p, &h, &req, &c)
            .direct(&req)
            .unwrap()
            .range
            .start
            .line,
        1
    );
    assert_eq!(
        p.routes_page(&h, &route_request(&h, "/tail"), &c)
            .unwrap()
            .items[0]
            .path,
        "/tail"
    );
    assert_eq!(web.parses(), 1);
    eprintln!(
        "large source peak={} retained={}",
        budget.peak(),
        budget.in_use()
    );
}

#[test]
fn dense_projection_exceeds_the_initial_scratch_without_reparsing() {
    let budget = Arc::new(Budget::new(100_000_000));
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let mut text = (0..3000)
        .map(|i| format!("export const value{i}=1;\n"))
        .collect::<String>();
    text.push_str("fetch('/dense');");
    rt.apply(&[saved(&text)]).unwrap();
    let c = Cancellation::default();
    let g = || h.revision();
    let v = Hosted::new(&h, "A", &g, Some(&p));
    let q = v.query(
        "large",
        Document {
            version: h.read("A", URI).unwrap().version,
            uri: URI.into(),
        },
        None,
        20,
    );
    assert_eq!(v.structure(&q, &c).items.len(), 20);
    assert_eq!(
        p.routes_page(&h, &route_request(&h, "/dense"), &c)
            .unwrap()
            .items[0]
            .path,
        "/dense"
    );
    assert_eq!(web.parses(), 1);
    assert!(budget.in_use() > 0);
    c.cancel();
    assert_eq!(v.structure(&q, &c).status, Status::Cancelled);
}

#[cfg(all(windows, feature = "persistent"))]
#[test]
fn elastic_dense_batch_restores_every_declaration() {
    let dir = std::env::temp_dir().join(format!(
        "elastic-web-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let source = (0..3000)
        .map(|i| format!("export const value{i}=1;\n"))
        .collect::<String>();
    let c = Cancellation::default();
    let budget = Arc::new(Budget::new(100_000_000));
    for round in 0..3 {
        let rt = Runtime::open_cached("W", ROOT, budget.clone(), &dir, 64_000_000).unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
        let session = rt.session("A").unwrap();
        let p = web.provider(session.clone()).unwrap();
        let h = p.attach("W", json!({}), 1_000_000).unwrap();
        let changed = if round == 2 {
            source.replace("value2999", "newTail")
        } else {
            source.clone()
        };
        rt.apply(&[saved(&changed), put("b.js", "fetch('/base')")])
            .unwrap();
        let views = ["file:///fixture/b.js", URI].map(|u| session.view(web.spec(), u).unwrap());
        if round == 0 {
            let stop = Cancellation::default();
            stop.cancel();
            assert!(matches!(
                session.facts_batch(&views, &stop),
                Err(Error::Cancelled)
            ));
            assert_eq!(web.parses(), 0);
            let peer = budget.reserve(96_000_000).unwrap();
            let held = budget.in_use();
            assert!(matches!(
                session.facts_batch(&views, &c),
                Err(Error::BudgetExceeded)
            ));
            assert_eq!(rt.cache_stats().unwrap().writes, 0);
            assert_eq!(budget.in_use(), held);
            drop(peer);
        }
        let initial = web.parses();
        assert_eq!(session.facts_batch(&views, &c).unwrap().len(), 2);
        assert_eq!(rt.cache_stats().unwrap().hits, [0, 2, 1][round]);
        assert_eq!(web.parses() - initial, [2, 0, 1][round]);
        let g = || h.revision();
        let api = Hosted::new(&h, "A", &g, Some(&p));
        let doc = Document {
            uri: URI.into(),
            version: h.read("A", URI).unwrap().version,
        };
        let mut q = api.query("dense", doc, None, 200);
        let mut n = 0;
        loop {
            let page = api.structure(&q, &c);
            assert_eq!(page.items.len(), 200);
            for item in &page.items {
                let name = if round == 2 && n == 2999 {
                    "newTail".into()
                } else {
                    format!("value{n}")
                };
                assert_eq!(item.name, name);
                assert_eq!(item.selection.start.line, n);
                n += 1;
            }
            let Some(next) = page.next_query(format!("dense-{n}")) else {
                break;
            };
            q = next;
        }
        assert_eq!(n, 3000);
        assert_eq!(web.parses() - initial, [2, 0, 1][round]);
        rt.release_saved(&session, h.revision(), &[URI, "file:///fixture/b.js"], &c)
            .unwrap();
    }
    assert_eq!(budget.in_use(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn nested_vite_uses_only_the_importers_nearest_authorized_mapping() {
    use hyper_lsp_core::editor::{Action, Editor, Entry};
    let config = "import { defineConfig } from 'vite'; import path from 'path'; export default defineConfig({resolve:{alias:{'@':path.resolve(__dirname,'./src')}}})";
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(24_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let page = "RuoYi-Vue3/src/views/system/user/index.vue";
    let api = "RuoYi-Vue3/src/api/system/user.js";
    let cfg = "RuoYi-Vue3/vite.config.js";
    let js = include_str!("fixtures/ruoyi/src/api/system/user.js");
    rt.apply(&[
        put(
            page,
            include_str!("fixtures/ruoyi/src/views/system/user/index.vue"),
        ),
        put(api, js),
        put("other/vite.config.js", config),
        put("other/src/api/system/user.js", js),
        put("src/api/system/user.js", js),
    ])
    .unwrap();
    let doc = Document {
        uri: format!("{ROOT}{page}"),
        version: 1,
    };
    let editor = Editor::new(&h, "A", &|| 1, Some(&p));
    let site = Position {
        line: 247,
        character: 4,
    };
    let c = Cancellation::default();
    let check = |resolved: bool| {
        let q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"requestId":"def","sessionId":"A","operation":"definition","document":doc,"position":site})).unwrap();
        let nav = collect(&p, &h, &q, &c);
        let hover = editor.run(
            editor.query("nested", Some(doc.clone()), Action::Hover(site), 10),
            &c,
        );
        if resolved {
            let target = nav.direct(&q).expect("nested listUser");
            assert_eq!(target.uri, format!("{ROOT}{api}"));
            assert!(
                matches!(&hover.items[..],[Entry::Hover{source,..}] if source.document.uri==target.uri&&source.range==target.range)
            );
        } else {
            assert!(nav.items.is_empty() && hover.items.is_empty());
            assert_eq!(nav.status, Status::Partial);
        }
    };
    check(false);
    rt.apply(&[put(cfg, config)]).unwrap();
    check(true);
    let count = web.parses();
    check(true);
    assert_eq!(count, web.parses());
    rt.apply(&[put("vite.config.js", config)]).unwrap();
    check(true);
    for bad in [
        "export default makeConfig()",
        "{",
        &config.replace("./src", "../src"),
    ] {
        rt.apply(&[put(cfg, bad)]).unwrap();
        check(false);
    }
    rt.apply(&[put(cfg, config), put("RuoYi-Vue3/vite.config.ts", config)])
        .unwrap();
    check(false);
    rt.apply(&[Change::Deleted {
        uri: format!("{ROOT}RuoYi-Vue3/vite.config.ts"),
    }])
    .unwrap();
    check(true);
    let paths = r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#;
    rt.apply(&[
        put("tsconfig.json", paths),
        put("RuoYi-Vue3/tsconfig.json", paths),
    ])
    .unwrap();
    check(true);
    rt.apply(&[put("RuoYi-Vue3/tsconfig.json", "{")]).unwrap();
    check(false);
    rt.apply(&[Change::Deleted {
        uri: format!("{ROOT}RuoYi-Vue3/tsconfig.json"),
    }])
    .unwrap();
    check(true);
    rt.apply(&[Change::Deleted {
        uri: format!("{ROOT}{api}"),
    }])
    .unwrap();
    check(false);
}

#[test]
fn nested_script_tail_survives_paging_edits_and_editor_projection() {
    use hyper_lsp_core::editor::{Action, Editor, Entry, Scope};
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(24_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let prefix: String = (0..200).map(|i| format!("fetch('/deep/{i}');\n")).collect();
    let source = format!(
        "{prefix}{}\nconst count:number='bad';\nrequest({{url:'/deep/end',method:mode}});\n{}\nconst done=1;;",
        "if(true){".repeat(125),
        "}".repeat(125)
    );
    rt.apply(&[saved(&source)]).unwrap();
    let c = Cancellation::default();
    let mut r = route_request(&h, "/deep/");
    let first = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(first.items.len(), 200);
    assert_eq!(first.status, Status::Partial);
    r.cursor = Some(first.next_cursor.expect("deep route must appear after 200"));
    let tail = p.routes_page(&h, &r, &c).unwrap();
    assert_eq!(tail.items.len(), 1);
    assert_eq!(tail.items[0].path, "/deep/end");
    assert_eq!(tail.items[0].method, "ANY");
    assert_eq!(tail.items[0].range.start.line, 202);
    assert!(!tail.complete && tail.next_cursor.is_none());
    let doc = Document {
        uri: URI.into(),
        version: 1,
    };
    let editor = Editor::new(&h, "A", &|| 1, Some(&p));
    let diags = editor.run(
        editor.query("deep", Some(doc), Action::Diagnostics(Scope::File), 10),
        &c,
    );
    assert!(diags.items.iter().any(|e|matches!(e,Entry::Diagnostic{rule,location,..} if rule=="web.incompatible-initializer"&&location.range.start.line==201)));
    assert!(
        diags
            .items
            .iter()
            .any(|e| matches!(e,Entry::Diagnostic{rule,..} if rule=="web.extra-semicolon"))
    );
    assert_eq!(web.parses(), 1);
    rt.apply(&[saved(&source.replace("method:mode", "method:'get'"))])
        .unwrap();
    assert!(matches!(p.routes_page(&h, &r, &c), Err(Status::Stale)));
    let fixed = p
        .routes_page(&h, &route_request(&h, "/deep/end"), &c)
        .unwrap();
    assert_eq!(fixed.items[0].method, "GET");
    assert!(fixed.complete);
    assert_eq!(web.parses(), 2);
}

#[cfg(all(windows, feature = "persistent"))]
#[test]
fn compact_ids_ignore_legacy_v27_and_reopen_with_stable_disambiguation() {
    let dir = std::env::temp_dir().join(format!(
        "web-id-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let open = || {
        Runtime::open_cached(
            "W",
            ROOT,
            Arc::new(Budget::new(12_000_000)),
            &dir,
            4_000_000,
        )
        .unwrap()
    };
    let signature = format!("read(value:{}):void", "T".repeat(4096));
    let text = format!("export function {signature};\nexport function {signature};");
    let c = Cancellation::default();
    {
        let rt = open();
        let legacy = shared::Analysis {
            provider: "web".into(),
            version: 27,
            config: json!(["W", ROOT, "ts-tsx-vue"]).to_string(),
        };
        rt.install(legacy.clone(), 2_000_000, |_, _, _| {
            Ok(b"legacy toolchain facts".to_vec())
        })
        .unwrap();
        rt.apply(&[saved(&text)]).unwrap();
        let session = rt.session("A").unwrap();
        session
            .facts(&session.view(&legacy, URI).unwrap(), &c)
            .unwrap();
        assert_eq!(rt.cache_stats().unwrap().writes, 1);
    }
    for round in 0..2 {
        let rt = open();
        let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
        rt.apply(&[saved(&text)]).unwrap();
        let (p, h) = connect(&rt, &web, "A");
        let view = Hosted::new(&h, "A", &|| 1, Some(&p));
        let page = view.structure(
            &view.query(
                "ids",
                Document {
                    uri: URI.into(),
                    version: 1,
                },
                None,
                10,
            ),
            &c,
        );
        assert_eq!(rt.cache_stats().unwrap().hits, [0, 1][round]);
        assert_eq!(web.parses(), [1, 0][round]);
        assert_eq!(page.items.len(), 2);
        for (i, row) in page.items.iter().enumerate() {
            assert_eq!(row.signature.as_deref(), Some(signature.as_str()));
            assert_eq!(
                row.symbol_id,
                format!("web-long:fd27f5e1d32816766c5a6b87ed04c458#{}", i + 1)
            );
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn manifest_navigation_reads_each_source_once_and_rejects_lost_authority() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    #[derive(Default)]
    struct Files {
        reads: AtomicUsize,
        deny_at: AtomicUsize,
        revoke_at: AtomicUsize,
    }
    impl shared::WorkspaceFiles for Files {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            f(URI)?;
            f("file:///fixture/b.ts")
        }
        fn current(&self) -> bool {
            self.revoke_at.load(SeqCst) == 0
                || self.reads.load(SeqCst) < self.revoke_at.load(SeqCst)
        }
        fn read(&self, uri: &str) -> Result<Arc<str>> {
            let n = self.reads.fetch_add(1, SeqCst) + 1;
            if self.deny_at.load(SeqCst) == n {
                return Err(Error::Denied);
            }
            Ok(if uri == URI {
                "export const alpha=1"
            } else {
                "export const beta=2"
            }
            .into())
        }
    }
    let files = Arc::new(Files::default());
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let p = web
        .provider_with_files(rt.session("A").unwrap(), files.clone())
        .unwrap();
    let h = p.attach("W", json!({}), 1_000_000).unwrap();
    let q:Request=serde_json::from_value(json!({"contract":"H1","requestId":"q","workspaceId":"W","sessionId":"A","revision":h.revision(),"operation":"workspaceSymbol","query":"absent"})).unwrap();
    let c = Cancellation::default();
    let page = collect(&p, &h, &q, &c);
    assert_eq!(page.status, Status::Ok);
    assert!(page.items.is_empty());
    // No returned ranges to reauthorize in Delivery.
    assert_eq!(files.reads.swap(0, SeqCst), 2);
    files.deny_at.store(2, SeqCst);
    let failed = symbols(&p, &h, "A");
    assert!(!failed.complete && failed.items.is_empty());
    assert!(matches!(failed.status, Status::Stale | Status::Error));
    files.deny_at.store(0, SeqCst);
    assert_eq!(symbols(&p, &h, "A").items.len(), 2);
    let stopped = Cancellation::default();
    stopped.cancel();
    let reads = files.reads.load(SeqCst);
    assert_eq!(collect(&p, &h, &q, &stopped).status, Status::Cancelled);
    assert_eq!(files.reads.load(SeqCst), reads);
    // Invalidate the bound epoch inside the next read. No result may escape.
    files.revoke_at.store(reads + 1, SeqCst);
    let revoked = symbols(&p, &h, "A");
    assert_eq!(revoked.status, Status::Stale);
    assert!(revoked.items.is_empty());
}

#[test]
fn shared_definition_does_not_materialize_unrelated_modules() {
    const PAGE: &str = "file:///fixture/src/views/system/user/index.vue";
    const API: &str = "file:///fixture/src/api/system/user.js";
    const OTHER: &str = "file:///fixture/src/other.ts";
    const CONFIG: &str = "file:///fixture/tsconfig.json";
    #[derive(Clone, Copy)]
    enum Case {
        Direct,
        Barrel,
        Ambiguous,
        Denied,
    }
    struct Disk(Case);
    impl shared::WorkspaceFiles for Disk {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            for u in [API, OTHER, PAGE, CONFIG] {
                f(u)?;
            }
            Ok(())
        }
        fn read(&self, u: &str) -> Result<Arc<str>> {
            Ok(match u {
                CONFIG if matches!(self.0, Case::Ambiguous) => {
                    r#"{"compilerOptions":{"paths":{"@/*":["src/*","src/other"]}}}"#
                }
                CONFIG => r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
                PAGE => include_str!("fixtures/ruoyi/src/views/system/user/index.vue"),
                API if matches!(self.0, Case::Denied) => return Err(Error::Denied),
                API if matches!(self.0, Case::Barrel) => "export { listUser } from '../../other'",
                API => include_str!("fixtures/ruoyi/src/api/system/user.js"),
                OTHER => "export function listUser(){}",
                _ => return Err(Error::Denied),
            }
            .into())
        }
    }
    for case in [Case::Direct, Case::Barrel, Case::Ambiguous, Case::Denied] {
        for resident in [true, false] {
            if resident && matches!(case, Case::Denied) {
                continue;
            }
            let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(16_000_000))).unwrap();
            let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
            let disk = Disk(case);
            let session = rt.session("A").unwrap();
            let p = if resident {
                use shared::WorkspaceFiles;
                rt.apply(&[API, OTHER, PAGE, CONFIG].map(|u| Change::Saved {
                    uri: u.into(),
                    text: disk.read(u).unwrap(),
                }))
                .unwrap();
                web.provider(session).unwrap()
            } else {
                web.provider_with_files(session, Arc::new(disk)).unwrap()
            };
            let h = p.attach("W", json!({}), 1_000_000).unwrap();
            let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"requestId":"def","sessionId":"A","operation":"definition","document":{"uri":PAGE,"version":1},"position":{"line":247,"character":4}})).unwrap();
            q.limit = Some(1);
            let page = collect(&p, &h, &q, &Cancellation::default());
            if matches!(case, Case::Denied) {
                assert!(!page.complete && page.items.is_empty());
                continue;
            }
            if matches!(case, Case::Ambiguous) {
                assert_eq!(page.status, Status::Partial);
                assert!(page.direct(&q).is_none());
                assert_eq!(page.items[0].uri, API);
                q.cursor = Some(page.next_cursor.unwrap());
                let next = collect(&p, &h, &q, &Cancellation::default());
                assert_eq!(next.status, Status::Partial);
                assert!(next.next_cursor.is_none());
                assert_eq!(next.items[0].uri, OTHER);
                continue;
            }
            let barrel = matches!(case, Case::Barrel);
            assert_eq!(
                page.direct(&q).unwrap().uri,
                if barrel { OTHER } else { API }
            );
            let before = web.parses();
            assert!(symbols(&p, &h, "A").items.iter().any(|x| x.uri == OTHER));
            assert_eq!(
                web.parses() - before,
                usize::from(!barrel),
                "unrelated module must remain deferred until workspace search"
            );
        }
    }
}
#[test]
fn first_references_defer_unrelated_facts_but_follow_renames_and_stars() {
    const API: &str = "file:///fixture/api.ts";
    const BARREL: &str = "file:///fixture/barrel.ts";
    const CALLER: &str = "file:///fixture/caller.ts";
    const OTHER: &str = "file:///fixture/unrelated.ts";
    const BODY: &str = "import {listUser} from './api';\nlistUser()";
    struct Disk(&'static str, bool);
    impl shared::WorkspaceFiles for Disk {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            for path in [URI, API, BARREL, CALLER, OTHER] {
                f(path)?
            }
            Ok(())
        }
        fn read(&self, uri: &str) -> Result<Arc<str>> {
            Ok(match uri {
                URI => BODY,
                API => "export function listUser(){}",
                BARREL if self.0.is_empty() => "/** docs */ export function ignored(){}",
                BARREL => self.0,
                CALLER if self.0.is_empty() => "import {listUser as load} from './api';\nload()",
                CALLER if self.0.contains('*') => {
                    "import {listUser as load} from './barrel';\nload()"
                }
                CALLER => "import {users as load} from './barrel';\nload()",
                OTHER if self.1 => return Ok(" ".repeat(750_000).into()),
                OTHER => "/* dimensions */ const area = (w,h) => w*h; const label = `*`;",
                _ => return Err(Error::Denied),
            }
            .into())
        }
    }
    let cases = [
        "",
        "export * from './api'",
        "export\r\n* from './api'",
        "export {listUser as users} from './api'",
        "import {listUser as fn} from './api';export {fn as users}",
    ];
    for (barrel, pressure, resident) in cases
        .into_iter()
        .flat_map(|s| [(s, false, true), (s, false, false)])
        .chain([("", true, false)])
    {
        let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(550_000))).unwrap();
        let web = WebAnalysis::install(&rt, ROOT, 50_000).unwrap();
        let disk = Disk(barrel, pressure);
        let session = rt.session("A").unwrap();
        let p = if resident {
            use shared::WorkspaceFiles;
            rt.apply(&[URI, API, BARREL, CALLER, OTHER].map(|u| Change::Saved {
                uri: u.into(),
                text: disk.read(u).unwrap(),
            }))
            .unwrap();
            web.provider(session).unwrap()
        } else {
            web.provider_with_files(session, Arc::new(disk)).unwrap()
        };
        let h = p.attach("W", json!({}), 100_000).unwrap();
        let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":h.revision(),"requestId":"r","sessionId":"A","operation":"references","includeDeclaration":false,"document":{"uri":URI,"version":1},"position":{"line":1,"character":1},"limit":1})).unwrap();
        let c = Cancellation::default();
        let mut locations = Vec::new();
        loop {
            let page = collect(&p, &h, &q, &c);
            if pressure {
                assert_eq!(page.status, Status::BudgetExceeded);
                assert!(page.items.is_empty());
                break;
            }
            assert_eq!(page.status, Status::Partial, "{barrel}");
            assert!(!page.complete);
            if barrel.is_empty() && q.cursor.is_none() {
                assert_eq!(web.parses(), 3, "only importer, definition and caller");
            }
            for i in page.items {
                locations.push((i.uri, i.range.start.line))
            }
            q.cursor = page.next_cursor;
            if q.cursor.is_none() {
                break;
            }
        }
        if pressure {
            continue;
        }
        assert!(
            locations.contains(&(CALLER.to_owned(), 1)),
            "{barrel}: {locations:?}"
        );
        assert!(locations.contains(&(URI.to_owned(), 1)));
    }
}

#[test]
fn dense_business_source_is_admitted_before_parsing_and_retries_after_release() {
    let budget = Arc::new(Budget::new(100_000_000));
    let rt = Runtime::new("W", ROOT, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let text = format!("const values=[{}];fetch('/tail');", "1,".repeat(40_000));
    rt.apply(&[saved(&text)]).unwrap();
    let c = Cancellation::default();
    let peer = budget.reserve(90_000_000).unwrap();
    let q = route_request(&h, "/tail");
    assert!(matches!(
        p.routes_page(&h, &q, &c),
        Err(Status::BudgetExceeded)
    ));
    assert_eq!(web.parses(), 0, "no tree in saved or live fallback");
    drop(peer);
    assert_eq!(p.routes_page(&h, &q, &c).unwrap().items[0].path, "/tail");
    assert_eq!(web.parses(), 1);
}

#[test]
fn rejected_dense_draft_does_not_block_clean_session_navigation() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(16_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (a, h) = connect(&rt, &web, "A");
    let (b, k) = connect(&rt, &web, "B");
    let dense = format!("const values=[{}];", "1,".repeat(40_000));
    rt.apply(&[saved("class Base{}"), edit("A", &dense)])
        .unwrap();
    std::thread::scope(|s| {
        let blocked = s.spawn(|| symbols(&a, &h, "A"));
        let clean = symbols(&b, &k, "B");
        assert_eq!(clean.items[0].name, "Base");
        let denied = blocked.join().unwrap();
        assert_eq!(denied.status, Status::BudgetExceeded);
        assert!(!denied.complete && denied.items.is_empty());
    });
    assert_eq!(web.parses(), 1);
}

#[test]
fn dense_vue_interpolation_is_charged_before_its_own_tree() {
    let rt = Runtime::new("W", ROOT, Arc::new(Budget::new(16_000_000))).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    let (p, h) = connect(&rt, &web, "A");
    let body = format!("<template>{{{{ [{}] }}}}</template>", "1,".repeat(40_000));
    rt.apply(&[put("dense.vue", &body)]).unwrap();
    let page = symbols(&p, &h, "A");
    assert_eq!(page.status, Status::BudgetExceeded);
    assert!(!page.complete);
    assert_eq!(web.parses(), 0);
    rt.apply(&[put("dense.vue", "<script setup>const tail=1</script>")])
        .unwrap();
    assert_eq!(symbols(&p, &h, "A").items[0].name, "tail");
}

#[cfg(all(windows, feature = "persistent"))]
#[test]
#[ignore]
fn release_admission() {
    let key = std::env::var("PROBE").unwrap();
    let cap: usize = std::env::var("CAP").unwrap().parse().unwrap();
    let (path,source)=match key.as_str(){
 "js"=>("api.js",include_str!("fixtures/ruoyi/src/api/system/user.js").to_owned()),
 "vue"=>("view.vue",include_str!("fixtures/ruoyi/src/views/system/user/index.vue").to_owned()),
 "compact"=>("business.js",format!("const v=[{}];","1,".repeat(1_000_000))),
 "sparse"=>("business.ts",format!("/*{}*/export const value=1;","a".repeat(2_000_000))),
 _=>("orders.ts",(0..key.parse::<usize>().unwrap()).map(|i|format!("export function orderTotal{i}(price: number, quantity: number, discount: number): number {{\n    const subtotal = price * quantity;\n    return Math.max(0, subtotal - discount);\n}}\n\n")).collect::<String>())};
    let b = Arc::new(Budget::new(cap));
    let dir = std::env::temp_dir().join(format!("web-probe-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let rt = Runtime::open_managed("W", ROOT, b.clone(), &dir, 0).unwrap();
    let web = WebAnalysis::install(&rt, ROOT, 2_000_000).unwrap();
    rt.apply(&[put(path, &source)]).unwrap();
    let s = rt.session("A").unwrap();
    let view = s.view(web.spec(), &format!("{ROOT}{path}")).unwrap();
    let start = std::time::Instant::now();
    let r = s.facts_batch(&[view], &Cancellation::default()).map(|_| ());
    println!(
        "measure key={key} bytes={} cap={cap} peak={} parses={} duration={:?} result={r:?}",
        source.len(),
        b.peak(),
        web.parses(),
        start.elapsed()
    );
    std::thread::sleep(std::time::Duration::from_millis(150));
    if key == "compact" {
        assert_eq!(web.parses(), 0);
        assert!(r.is_err())
    } else if cap == 200_000_000 || key != "11000" {
        r.unwrap()
    }
}
