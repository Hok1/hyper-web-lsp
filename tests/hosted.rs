use hyper_lsp_core::{hosted::*, *};
use hyper_web_lsp::{WebProvider, create_provider};
use std::sync::Arc;
fn setup(path: &str, text: &str) -> (WebProvider, Handle, Document) {
    let uri = format!("file:///fixture/{path}");
    let host = MemoryHost::new(
        "file:///fixture/",
        2_000_000,
        7,
        [(uri.clone(), text.into())].into(),
    );
    let p = create_provider(
        Arc::new(host),
        serde_json::json!({"rootUri":"file:///fixture/"}),
    );
    let h = p.attach("W", serde_json::json!({}), 500_000).unwrap();
    (p, h, Document { uri, version: 1 })
}
fn pos(line: u32, character: u32) -> Position {
    Position { line, character }
}
#[test]
fn overloads() {
    let (p, h, d) = setup(
        "a.ts",
        "export class A {\r\n f(a: number): void;\r\n f(a: string): void;\r\n f(a: unknown){ function inner(){} }\r\n}",
    );
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let c = Cancellation::default();
    let page = v.structure(&v.query("1", d.clone(), None, 2), &c);
    assert_eq!(page.status, Status::Ok);
    let a = &page.items[0];
    assert_eq!(
        a.range,
        Range {
            start: pos(0, 0),
            end: pos(4, 1)
        }
    );
    assert_eq!(a.selection.start, pos(0, 13));
    let f = &page.items[1];
    assert_eq!(f.parent_id.as_ref(), Some(&a.symbol_id));
    assert_eq!(f.parameter_types, Some(vec![Some("number".into())]));
    assert_eq!(f.return_type.as_deref(), Some("void"));
    let next = v.structure(&page.next_query("2").unwrap(), &c);
    assert_ne!(f.symbol_id, next.items[0].symbol_id);
    let last = v.structure(&next.next_query("3").unwrap(), &c);
    assert_eq!(
        last.items[0].parent_id.as_ref(),
        Some(&next.items[1].symbol_id)
    );
    assert!(!last.has_more());
}
#[test]
fn vue_visible() {
    let (p, h, d) = setup(
        "a.vue",
        "<template>你好</template>\r\n<script setup>/*🚀*/function go(x){\r\n return x\r\n}</script>",
    );
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let c = Cancellation::default();
    let page = v.structure(
        &v.query(
            "1",
            d,
            Some(Range {
                start: pos(2, 0),
                end: pos(3, 0),
            }),
            10,
        ),
        &c,
    );
    assert_eq!(page.items.len(), 1);
    let f = &page.items[0];
    assert_eq!(f.selection.start, pos(1, 29));
    assert_eq!(f.range.end, pos(3, 1));
    assert_eq!(f.parameter_types, Some(vec![None]));
    assert_eq!(f.return_type, None);
}
#[test]
fn local_edges() {
    let (p, h, d) = setup(
        "a.ts",
        "interface I {}\nclass Base { f(): void {} }\nclass A extends Base implements I { override f(): void {} }\nclass B implements I {}",
    );
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let c = Cancellation::default();
    let page = v.relations(
        &v.query(
            "1",
            d.clone(),
            Some(Range {
                start: pos(0, 0),
                end: pos(1, 0),
            }),
            1,
        ),
        &c,
    );
    assert_eq!(page.status, Status::Partial);
    assert!(page.reason.is_some());
    assert_eq!(page.items[0].kind, RelationKind::ImplementedBy);
    let next = v.relations(&page.next_query("2").unwrap(), &c);
    assert_eq!(next.items[0].target.selection.start, pos(3, 6));
    let all = v.relations(&v.query("3", d, None, 20), &c);
    assert_eq!(all.items.len(), 6);
    assert!(all.items.iter().any(|x| x.kind == RelationKind::Override
        && x.source.selection.start.line == 2
        && x.target.selection.start.line == 1));
}
#[test]
fn no_guesses() {
    for (path, text) in [
        (
            "a.ts",
            "class Base { static f(): void {} } class Child extends Base {override f(): void {}}",
        ),
        (
            "a.vue",
            "<template><I/></template><script setup>interface I {}</script>",
        ),
        ("a.ts", "interface I{} interface I{} class X implements I{}"),
    ] {
        let (p, h, d) = setup(path, text);
        let v = Hosted::new(&h, "S", &|| 1, Some(&p));
        let page = v.relations(&v.query("q", d, None, 20), &Cancellation::default());
        assert!(page.items.is_empty());
        assert!(!page.complete);
    }
}
#[test]
fn guarded_js() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let (p, h, d) = setup("a.js", "function go(x){} function next(){}");
    let gen_id = AtomicU64::new(1);
    let generation = || gen_id.load(Ordering::SeqCst);
    let v = Hosted::new(&h, "S", &generation, Some(&p));
    let c = Cancellation::default();
    let q = v.query("1", d.clone(), None, 1);
    let page = v.structure(&q, &c);
    let first = &page.items[0];
    assert_eq!(first.parameter_types, Some(vec![None]));
    assert_eq!(first.return_type, None);
    let next = page.next_query("2").unwrap();
    gen_id.store(2, Ordering::SeqCst);
    assert_eq!(v.structure(&next, &c).status, Status::Stale);
    p.apply(
        &h,
        &[Change::Saved {
            uri: d.uri.clone(),
            text: "\nfunction go(x){} function next(){}".into(),
        }],
    )
    .unwrap();
    let new = v.query("3", d, None, 1);
    assert_eq!(v.structure(&new, &c).items[0].symbol_id, first.symbol_id);
    c.cancel();
    assert_eq!(v.relations(&new, &c).status, Status::Cancelled);
}
#[test]
fn structure_after_navigation() {
    let (p, h, d) = setup("a.ts", "function run(){}");
    let _occupied = h.reserve(1_500_000).unwrap();
    let c = Cancellation::default();
    let r:Request=serde_json::from_value(serde_json::json!({"contract":"H1","workspaceId":"W","sessionId":"S","revision":7,"requestId":"a","operation":"documentSymbol","document":d})).unwrap();
    assert_eq!(collect(&p, &h, &r, &c).status, Status::Ok);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert_eq!(
        v.structure(&v.query("b", d, None, 10), &c).status,
        Status::Ok
    );
}
#[test]
fn no_namespace_leak() {
    let (p, h, d) = setup(
        "a.ts",
        "namespace Hidden { export interface I {} } class X implements I {}",
    );
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert!(
        v.relations(&v.query("q", d, None, 10), &Cancellation::default())
            .items
            .is_empty()
    );
}

#[test]
fn visible_after_two_thousand_declarations() {
    let mut source = "var a;\n".repeat(2000);
    source.push_str("function last() {}");
    let (p, h, d) = setup("large.ts", &source);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let page = v.structure(
        &v.query(
            "tail",
            d,
            Some(Range {
                start: pos(2000, 0),
                end: pos(2000, 17),
            }),
            1,
        ),
        &Cancellation::default(),
    );
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].name, "last");
    assert_eq!(page.items[0].selection.start, pos(2000, 9));
}

#[test]
fn long_method_signature_keeps_overload_identity_and_child_across_pages() {
    let fields = (0..350)
        .map(|i| format!("field{i}:string;"))
        .collect::<String>();
    let source = format!(
        "export class Api {{\n load(value:{{{fields}end:number}}):void;\n load(value:{{{fields}end:string}}):void;\n load(value:{{{fields}end:unknown}}):void {{function inner(){{}}}}\n}}"
    );
    let read = |text: &str| {
        let (p, h, d) = setup("api.ts", text);
        let v = Hosted::new(&h, "S", &|| 1, Some(&p));
        let c = Cancellation::default();
        let mut q = v.query("first", d, None, 2);
        let mut rows = vec![];
        loop {
            let page = v.structure(&q, &c);
            assert_eq!(page.status, Status::Ok);
            let next = page.next_query("next");
            rows.extend(page.items);
            let Some(next) = next else { break };
            q = next;
            assert!(rows.len() <= 5);
        }
        assert_eq!(rows.len(), 5);
        for method in &rows[1..4] {
            assert_eq!(method.parent_id.as_ref(), Some(&rows[0].symbol_id));
            assert!(method.signature.as_deref().unwrap().len() > 4096);
        }
        assert_ne!(rows[1].symbol_id, rows[2].symbol_id);
        assert_eq!(rows[4].name, "inner");
        assert_eq!(rows[4].parent_id.as_ref(), Some(&rows[3].symbol_id));
        rows.into_iter().map(|d| d.symbol_id).collect::<Vec<_>>()
    };
    let ids = read(&source);
    assert_eq!(ids, read(&format!("// 😀\r\n{source}")));
    let changed = read(&source.replace("end:number", "end:boolean"));
    assert_ne!(ids[1], changed[1]);
    assert_eq!(ids[2..], changed[2..]);
}
