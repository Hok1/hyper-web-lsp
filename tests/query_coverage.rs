#[path = "support/query_coverage.rs"]
pub mod coverage;
use coverage::{Expected, check, check_pair};
use hyper_lsp_core::*;
use hyper_web_lsp::create_provider;
use serde_json::json;
use std::sync::Arc;
const TARGET: &str = "file:///fixture/api.ts";
const RUN: Range = Range {
    start: Position {
        line: 0,
        character: 16,
    },
    end: Position {
        line: 0,
        character: 19,
    },
};
fn scenario(barrel: &str, other: &str) -> (Request, Page, Request, Page) {
    let host = MemoryHost::new(
        "file:///fixture/",
        200_000,
        7,
        [
            (
                "file:///fixture/main.ts".into(),
                "import {run} from './barrel'; run()".into(),
            ),
            ("file:///fixture/barrel.ts".into(), barrel.into()),
            (TARGET.into(), "export function run() {}".into()),
            ("file:///fixture/other.ts".into(), other.into()),
        ]
        .into(),
    );
    let provider = create_provider(Arc::new(host), json!({"rootUri":"file:///fixture/"}));
    let h = provider.attach("W1", json!({}), 200_000).unwrap();
    let local:Request=serde_json::from_value(json!({"contract":"H1","requestId":"local","workspaceId":"W1","sessionId":"S1","revision":7,"operation":"definition","document":{"uri":"file:///fixture/main.ts","version":1},"position":{"line":0,"character":31}})).unwrap();
    let mut global = local.clone();
    global.request_id = "global".into();
    global.operation = Operation::WorkspaceSymbol;
    global.position = None;
    global.document = None;
    global.query = Some("run".into());
    let token = Cancellation::default();
    let def = collect(&provider, &h, &local, &token);
    let symbols = collect(&provider, &h, &global, &token);
    (local, def, global, symbols)
}
#[test]
fn unrelated_gap_does_not_taint_local() {
    let (q, p, g, s) = scenario(
        "export * from './api'",
        "import 'absent'; export const unfinished =",
    );
    check_pair((&q, &p), (&g, &s), TARGET, RUN).unwrap();
}
#[test]
fn missing_reexport_competes() {
    let (q, p, _, _) = scenario("export * from './api'; export * from 'missing'", "");
    check(&q, &p, Expected::Competition).unwrap();
    assert_eq!(p.items[0].uri, TARGET);
    assert_eq!(p.items[0].confidence, Confidence::Inferred);
}
#[test]
fn same_position_only_dependency_changes() {
    let (q, p, _, _) = scenario(
        "export {run} from './api'",
        "import {other} from 'unmounted'",
    );
    check(&q, &p, Expected::Direct(TARGET, RUN)).unwrap();
    let (q, p, _, _) = scenario(
        "export {run} from 'unmounted'",
        "import {other} from 'unmounted'",
    );
    check(&q, &p, Expected::Unresolved).unwrap();
    assert!(p.items.is_empty());
}
