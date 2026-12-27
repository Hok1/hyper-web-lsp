use hyper_lsp_core::{hosted::*, *};
use hyper_web_lsp::{WebProvider, create_provider};
use std::sync::Arc;
fn setup(files: &[(&str, &str)]) -> (WebProvider, Handle) {
    let docs = files
        .iter()
        .map(|(path, text)| (doc(path).uri, Arc::from(*text)))
        .collect();
    let host = MemoryHost::new("file:///fixture/", 2_000_000, 7, docs);
    let p = create_provider(
        Arc::new(host),
        serde_json::json!({"rootUri":"file:///fixture/"}),
    );
    let h = p.attach("W", serde_json::json!({}), 500_000).unwrap();
    (p, h)
}
fn doc(path: &str) -> Document {
    Document {
        uri: format!("file:///fixture/{path}"),
        version: 1,
    }
}
fn links(v: &Hosted, path: &str) -> Vec<Relation> {
    let page = v.relations(
        &v.query(path, doc(path), None, 50),
        &Cancellation::default(),
    );
    assert_eq!(page.status, Status::Partial);
    assert!(page.reason.is_some_and(|x| !x.is_empty()));
    page.items
}
#[test]
fn explicit_import() {
    let (p, h) = setup(&[
        ("a.ts", "export interface Api {}"),
        ("b.ts", "export interface Api {}"),
        (
            "impl.ts",
            "import type {Api as I} from './b'; export class Impl implements I {}",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let edges = links(&v, "impl.ts");
    assert_eq!(edges.len(), 1);
    let declared = v.structure(
        &v.query("b", doc("b.ts"), None, 10),
        &Cancellation::default(),
    );
    assert_eq!(edges[0].target.document, doc("b.ts"));
    assert_eq!(edges[0].target.symbol_id, declared.items[0].symbol_id);
    assert_eq!(edges[0].target.selection, declared.items[0].selection);
    assert_eq!(edges[0].kind, RelationKind::Implements);
    assert_eq!(links(&v, "b.ts")[0].kind, RelationKind::ImplementedBy);
    assert!(links(&v, "a.ts").is_empty());
}
const CONFIG: &str = r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#;
#[test]
fn path_alias() {
    let (p, h) = setup(&[
        ("tsconfig.json", CONFIG),
        ("src/i.ts", "export interface I {}"),
        ("a.ts", "import {I} from '@/i';class A implements I{}"),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert_eq!(links(&v, "a.ts")[0].target.document, doc("src/i.ts"));
}
#[test]
fn vite_barrel_uses_the_same_origin_for_both_relation_directions() {
    let (p, h) = setup(&[
        (
            "vite.config.js",
            "import {defineConfig} from 'vite'; import path from 'node:path'; export default defineConfig({ resolve:{alias:{'@':path.resolve(__dirname,'./src')}} })",
        ),
        (
            "src/types.ts",
            "export interface Api {} export class Base { run(n:number): void {} }",
        ),
        (
            "src/barrel.ts",
            "export { Api as UserApi, Base as Parent } from './types'",
        ),
        (
            "app.ts",
            "import {UserApi, Parent} from '@/barrel'; class User extends Parent implements UserApi {override run(n:number): void {}}",
        ),
        (
            "elsewhere.ts",
            "export interface UserApi {} export class Parent { run(n:number): void {} }",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let forward = links(&v, "app.ts");
    let reverse = links(&v, "src/types.ts");
    assert_eq!(forward.len(), 2);
    assert_eq!(reverse.len(), 2);
    for (kind, back) in [
        (RelationKind::Implements, RelationKind::ImplementedBy),
        (RelationKind::Override, RelationKind::OverriddenBy),
    ] {
        let edge = forward.iter().find(|e| e.kind == kind).unwrap();
        assert_eq!(edge.target.document, doc("src/types.ts"));
        assert!(reverse.iter().any(|r| r.kind == back
            && r.target.symbol_id == edge.source.symbol_id
            && r.source.symbol_id == edge.target.symbol_id));
    }
    assert!(links(&v, "elsewhere.ts").is_empty());
}

#[test]
fn renamed_barrel() {
    let (p, h) = setup(&[
        ("tsconfig.json", CONFIG),
        ("src/i.ts", "export interface I {}"),
        ("src/m.ts", "export {I as Api} from './i'"),
        ("src/index.ts", "export * from './m'"),
        (
            "a.ts",
            "import {Api} from '@/index';class A implements Api{}",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert_eq!(links(&v, "src/i.ts")[0].target.document, doc("a.ts"));
}
#[test]
fn override_in_barrel() {
    let (p, h) = setup(&[
        ("tsconfig.json", CONFIG),
        (
            "src/base.ts",
            "export class Base { run(x: number): void {} }",
        ),
        ("src/index.ts", "export {Base as Parent} from './base'"),
        (
            "a.ts",
            "import {Parent as P} from '@/index'; class A extends P { override run(x: number): void {} }",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let f = links(&v, "a.ts");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].kind, RelationKind::Override);
    assert_eq!(f[0].target.document, doc("src/base.ts"));
    let rev = links(&v, "src/base.ts");
    assert_eq!(rev[0].kind, RelationKind::OverriddenBy);
    assert_eq!(rev[0].source.symbol_id, f[0].target.symbol_id);
}
#[test]
fn conflicting_bindings() {
    for src in [
        "import {I} from './b';import {I} from './c';class A implements I{}",
        "import {I} from '@/api'; class A implements I{}",
        "import {I} from './missing';class A implements I{}",
        "import {I} from './barrel';class A implements I{}",
        "const I=import('./b');class A implements I{}",
    ] {
        let (p, h) = setup(&[
            ("a.ts", src),
            ("b.ts", "export interface I {}"),
            ("c.ts", "export interface I {}"),
            ("barrel.ts", "export {I} from './loop'"),
            ("loop.ts", "export {I} from './barrel'"),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"@/api":["b","c"]}}}"#,
            ),
        ]);
        let v = Hosted::new(&h, "S", &|| 1, Some(&p));
        assert!(links(&v, "a.ts").is_empty(), "{src}");
    }
}
#[test]
fn no_unsafe_override() {
    for (base, export) in [
        ("run(x: string): void {}", "export {B} from './b'"),
        (
            "run(x: number): void; run(x: number): void {}",
            "export {B} from './b'",
        ),
        ("run(x: number): void {}", "export type {B} from './b'"),
        ("run(x: number): void {}", "export {type B} from './b'"),
        ("static run(x: number): void {}", "export {B} from './b'"),
    ] {
        let (p, h) = setup(&[
            ("b.ts", &format!("export class B {{ {base} }}")),
            ("index.ts", export),
            (
                "a.ts",
                "import {B} from './index';class A extends B {override run(x: number): void {}}",
            ),
        ]);
        let v = Hosted::new(&h, "S", &|| 1, Some(&p));
        assert!(links(&v, "b.ts").is_empty(), "{base} {export}");
    }
}
#[test]
fn window_cannot_hide_competing_alias() {
    let fillers: Vec<_> = (0..130).map(|i| format!("e{i}.ts")).collect();
    let mut files = vec![
        ("a.ts", "import {I} from '@/i';class A implements I{}"),
        ("b.ts", "export interface I{}"),
        ("z.ts", "export interface I{}"),
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/i":["b","z"],"@/ok":["b"]}}}"#,
        ),
        ("c.ts", "import {I} from '@/ok';class C implements I{}"),
    ];
    files.extend(fillers.iter().map(|s| (s.as_str(), "")));
    let (p, h) = setup(&files);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert!(links(&v, "a.ts").is_empty());
    assert_eq!(links(&v, "c.ts").len(), 1);
}
#[test]
fn paging_guards() {
    let (p, h) = setup(&[
        ("i.ts", "export interface I{}"),
        ("a.ts", "import {I} from './i';class A implements I{}"),
        ("b.ts", "import {I} from './i';class B implements I{}"),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let c = Cancellation::default();
    let q = v.query("1", doc("i.ts"), None, 1);
    let a = v.relations(&q, &c);
    assert_eq!(a.items[0].target.document, doc("a.ts"));
    let next = a.next_query("2").unwrap();
    let b = v.relations(&next, &c);
    assert_eq!(b.items[0].target.document, doc("b.ts"));
    assert!(!b.has_more());
    let stop = Cancellation::default();
    stop.cancel();
    assert_eq!(v.relations(&next, &stop).status, Status::Cancelled);
    let mut edit = doc("b.ts");
    edit.version = 2;
    p.apply(
        &h,
        &[Change::Edit {
            session: "S".into(),
            document: edit.clone(),
            text: "import {I} from './i'; class New implements I{}".into(),
        }],
    )
    .unwrap();
    assert_eq!(v.relations(&next, &c).status, Status::Stale);
    assert_eq!(links(&v, "i.ts")[1].target.document, edit);
    let other = Hosted::new(&h, "T", &|| 1, Some(&p));
    assert_eq!(links(&other, "i.ts")[1].target.document, doc("b.ts"));
    let (foreign, handle) = setup(&[("i.ts", "export interface I{}")]);
    let denied = Hosted::new(&handle, "S", &|| 1, Some(&p));
    assert_eq!(
        denied
            .relations(&denied.query("foreign", doc("i.ts"), None, 1), &c)
            .status,
        Status::Error
    );
    drop(foreign);
}
#[test]
fn prefer_import_chain() {
    let fillers: Vec<_> = (0..130).map(|i| format!("e{i}.ts")).collect();
    let mut files = vec![
        ("a.ts", "import {I} from '@/barrel';class A implements I{}"),
        ("src/barrel.ts", "export {I} from './z'"),
        ("src/z.ts", "export interface I{}"),
        ("tsconfig.json", CONFIG),
    ];
    files.extend(fillers.iter().map(|s| (s.as_str(), "")));
    let (p, h) = setup(&files);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert_eq!(links(&v, "a.ts")[0].target.document, doc("src/z.ts"));
}
#[test]
fn split_reexport() {
    let (p, h) = setup(&[
        (
            "a.ts",
            "import {Api} from './index';class A implements Api {}",
        ),
        (
            "index.ts",
            "import {I as Local} from './b';export {Local as Api}",
        ),
        ("b.ts", "interface I{} export {I}"),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert_eq!(links(&v, "a.ts")[0].target.document, doc("b.ts"));
}
#[test]
fn local_import_collision() {
    let (p, h) = setup(&[
        ("b.ts", "export interface I{}"),
        (
            "a.ts",
            "import {I} from './b'; interface I {} class A implements I {}",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert!(links(&v, "a.ts").is_empty());
}
#[test]
fn named_default_class() {
    let (p, h) = setup(&[
        ("b.ts", "export default class Base { run(): void {} }"),
        (
            "a.ts",
            "import Parent from './b';class A extends Parent {override run(): void {}}",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert_eq!(links(&v, "a.ts")[0].target.document, doc("b.ts"));
}
#[test]
fn root_and_visible_guard() {
    let (p, h) = setup(&[
        (
            "src/impl.ts",
            "import {I} from '../../outside';class A implements I{}",
        ),
        ("outside.ts", "export interface I{}"),
        (
            "src/valid.ts",
            "import {I} from '../outside';\nclass X implements I{}",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    assert!(links(&v, "src/impl.ts").is_empty());
    let range = Range {
        start: Position {
            line: 0,
            character: 0,
        },
        end: Position {
            line: 1,
            character: 0,
        },
    };
    assert!(
        v.relations(
            &v.query("off", doc("src/valid.ts"), Some(range), 1),
            &Cancellation::default()
        )
        .items
        .is_empty()
    );
    assert_eq!(links(&v, "src/valid.ts").len(), 1);
    let mut foreign = doc("outside.ts");
    foreign.uri = "file:///other/outside.ts".into();
    assert!(
        v.relations(&v.query("bad", foreign, None, 1), &Cancellation::default())
            .items
            .is_empty()
    );
}

#[test]
fn namespace_import_through_alias_and_named_barrel() {
    let (p, h) = setup(&[
        ("tsconfig.json", CONFIG),
        ("src/index.ts", "export type {I as Api} from './service'"),
        ("src/service.ts", "export interface I{}"),
        ("other.ts", "export interface Api{}"),
        (
            "use.vue",
            "<script lang=\"ts\">import type * as Contract from '@/index'; class A implements Contract.Api {}</script>",
        ),
    ]);
    let v = Hosted::new(&h, "S", &|| 1, Some(&p));
    let direct = links(&v, "use.vue");
    assert_eq!(direct.len(), 1);
    assert_eq!(direct[0].kind, RelationKind::Implements);
    assert_eq!(direct[0].target.document, doc("src/service.ts"));
    assert_eq!(direct[0].target.selection.start.character, 17);
    let reverse = links(&v, "src/service.ts");
    assert_eq!(reverse.len(), 1);
    assert_eq!(reverse[0].target.document, doc("use.vue"));
    assert!(links(&v, "other.ts").is_empty());
}

#[test]
fn namespace_override_needs_one_static_value_import() {
    for (source, expected) in [
        (
            "import * as M from './b'; class A extends M.Base {override f(): void {}}",
            1,
        ),
        (
            "import type * as M from './b'; class A extends M.Base {override f(): void {}}",
            0,
        ),
        (
            "import * as M from './b'; class A extends M[key] {override f(): void {}}",
            0,
        ),
        (
            "import * as M from './b'; const M=other; class A extends M.Base {override f(): void {}}",
            0,
        ),
        (
            "import * as M from './b'; import * as M from './c'; class A extends M.Base {override f(): void {}}",
            0,
        ),
        (
            "const M=import('./b'); class A extends M.Base {override f(): void {}}",
            0,
        ),
    ] {
        let (p, h) = setup(&[
            ("a.ts", source),
            ("b.ts", "export class Base { f(): void {} }"),
            ("c.ts", "export class Base { f(): void {} }"),
        ]);
        let view = Hosted::new(&h, "S", &|| 1, Some(&p));
        let forward = links(&view, "a.ts");
        assert_eq!(forward.len(), expected, "{source}");
        assert_eq!(links(&view, "b.ts").len(), expected, "{source}");
        assert!(links(&view, "c.ts").is_empty());
        if expected == 1 {
            assert_eq!(forward[0].kind, RelationKind::Override);
            assert_eq!(forward[0].target.document, doc("b.ts"));
        }
    }
}

#[test]
fn star_exports_need_one_proven_origin() {
    for (right, expected) in [
        ("export interface Other {}", 1),
        ("export {I} from './base'", 1),
        ("export interface I {}", 0),
        ("export * from './missing'", 0),
        ("export * as I from './base'", 0),
        ("export /* indirect */ * from './missing'", 0),
        ("export * from './index'", 0),
        ("export {Missing as I} from './base'", 0),
    ] {
        let (p, h) = setup(&[
            ("base.ts", "export interface I {}"),
            ("left.ts", "export {I} from './base'"),
            ("right.ts", right),
            (
                "index.ts",
                "export * from './left'; export * from './right'",
            ),
            (
                "impl.ts",
                "import {I} from './index'; class Impl implements I {}",
            ),
        ]);
        let v = Hosted::new(&h, "S", &|| 1, Some(&p));
        let hits = links(&v, "impl.ts");
        assert_eq!(hits.len(), expected, "{right}");
        assert_eq!(links(&v, "base.ts").len(), expected, "{right}");
        if expected == 1 {
            assert_eq!(hits[0].target.document, doc("base.ts"));
        }
    }
}

#[test]
fn renamed_required_parameters_keep_the_override() {
    for (param, expected) in [
        ("x: number", 1),
        ("x?: number", 0),
        ("x: number = 1", 0),
        ("...x: number[]", 0),
        ("x: string", 0),
        ("x", 0),
    ] {
        let child = format!(
            "import {{Base as B}} from './base'; class Child extends B {{override f({param}): void {{}}}}"
        );
        let (p, h) = setup(&[
            ("base.ts", "export class Base { f(value:number):void {} }"),
            ("child.ts", &child),
        ]);
        let view = Hosted::new(&h, "S", &|| 1, Some(&p));
        assert_eq!(links(&view, "child.ts").len(), expected, "{param}");
        assert_eq!(links(&view, "base.ts").len(), expected, "{param}");
    }
}

#[test]
fn reverse_relation_after_unrelated_modules() {
    let names: Vec<_> = (0..160).map(|i| format!("m{i}.ts")).collect();
    let mut files = vec![
        ("a.ts", "export interface Api {}"),
        (
            "z.ts",
            "import {Api} from './a'; class Impl implements Api {}",
        ),
    ];
    files.extend(names.iter().map(|s| (s.as_str(), "const local = 42;")));
    let (p, h) = setup(&files);
    let view = Hosted::new(&h, "S", &|| 1, Some(&p));
    let found = links(&view, "a.ts");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].target.document, doc("z.ts"));
}

#[test]
fn reverse_after_many_unrelated_exports_under_small_lease() {
    let names: Vec<_> = (0..520).map(|i| format!("m{i}.ts")).collect();
    let mut files = vec![
        ("a.ts", "export interface Api {}"),
        (
            "z.ts",
            "import {Api} from './barrel'; class Impl implements Api {}",
        ),
        ("barrel.ts", "export * from './a'"),
    ];
    files.extend(
        names
            .iter()
            .map(|s| (s.as_str(), "export const local = 42;")),
    );
    let (p, h) = setup(&files);
    let view = Hosted::new(&h, "S", &|| 1, Some(&p));
    let found = links(&view, "a.ts");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].target.document, doc("z.ts"));
}

#[test]
fn nested_paths_bind_both_relation_directions_without_inheriting_a_root_decoy() {
    let defs = "export interface Api {} export class Base {run(x:number): void {}}";
    let app = "import {I,B} from '@/barrel'; class A extends B implements I {override run(y:number): void {}}";
    let barrel = "export {Api as I, Base as B} from '@/types'";
    for (cfg, count) in [
        (
            r#"{"compilerOptions":{"baseUrl":"./lib","paths":{"@/*":["src/*"]}}}"#,
            2,
        ),
        ("{", 0),
        ("{}", 0),
        (
            r#"{"compilerOptions":{"paths":{"@/*":["../../../src/*"]}}}"#,
            0,
        ),
    ] {
        let (p, h) = setup(&[
            ("tsconfig.json", CONFIG),
            ("src/types.ts", defs),
            ("src/barrel.ts", barrel),
            ("packages/ui/tsconfig.json", cfg),
            ("packages/ui/lib/src/types.ts", defs),
            ("packages/ui/lib/src/barrel.ts", barrel),
            ("packages/ui/views/app.ts", app),
        ]);
        let v = Hosted::new(&h, "S", &|| 1, Some(&p));
        let target = "packages/ui/lib/src/types.ts";
        let source = "packages/ui/views/app.ts";
        let forward = links(&v, source);
        assert!(links(&v, "src/types.ts").is_empty(), "root decoy");
        assert_eq!(forward.len(), count);
        let reverse = links(&v, target);
        assert_eq!(reverse.len(), count);
        for edge in forward {
            assert_eq!(edge.target.document, doc(target));
            assert!(
                reverse
                    .iter()
                    .any(|r| r.target.symbol_id == edge.source.symbol_id
                        && r.source.symbol_id == edge.target.symbol_id)
            );
        }
    }
}

#[test]
fn deep_shared_reexports_prove_one_origin_or_stay_partial() {
    for (side, expected) in [
        ("export * from './layer0'", 2),
        ("export * from './missing'", 0),
        ("export * from './index'", 0),
        (
            "export interface Api {} export class Base {run(n:number): void {}}",
            0,
        ),
    ] {
        let mut files=vec![
            ("app.ts".to_string(),"import {Api,Base} from './index'; class Service extends Base implements Api {override run(v:number): void {}}".to_string()),
            ("index.ts".into(),"export * from './layer0'; export * from './side'".into()),
            ("side.ts".into(),side.into()),
            ("layer40.ts".into(),"export interface Api {} export class Base {run(n:number): void {}}".into()),
        ];
        for i in 0..40 {
            files.push((
                format!("layer{i}.ts"),
                format!("export {{Api,Base}} from './layer{}'", i + 1),
            ));
        }
        let refs = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect::<Vec<_>>();
        let (p, h) = setup(&refs);
        let v = Hosted::new(&h, "S", &|| 1, Some(&p));
        let edges = links(&v, "app.ts");
        assert_eq!(edges.len(), expected, "{side}");
        assert!(edges.iter().all(|e| e.target.document == doc("layer40.ts")));
        let reverse = links(&v, "layer40.ts");
        assert_eq!(reverse.len(), expected, "{side}");
        for edge in edges {
            assert!(
                reverse
                    .iter()
                    .any(|r| r.source.symbol_id == edge.target.symbol_id
                        && r.target.symbol_id == edge.source.symbol_id)
            );
        }
    }
}
