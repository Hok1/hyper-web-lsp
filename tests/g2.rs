use hyper_lsp_core::{Cancellation, Confidence, LanguageProvider, MemoryHost, Request, Route};
use hyper_web_lsp::create_provider;
use serde_json::{Value, json};
use std::sync::Arc;

#[test]
fn bidirectional_static_export() {
    let calls: Vec<Route> =
        serde_json::from_str(include_str!("../docs/g2/web-calls.json")).unwrap();
    let definitions: Vec<Route> =
        serde_json::from_str(include_str!("../docs/g2/java-expected.json")).unwrap();
    let host = MemoryHost::new(
        "file:///fixture/",
        1_000_000,
        7,
        [
            (
                "file:///fixture/src/api/system/user.js".into(),
                include_str!("fixtures/ruoyi/src/api/system/user.js").into(),
            ),
            (
                "file:///fixture/src/api/system/role.js".into(),
                include_str!("fixtures/ruoyi/src/api/system/role.js").into(),
            ),
        ]
        .into(),
    );
    let provider = create_provider(Arc::new(host), json!({"rootUri":"file:///fixture/"}));
    let h = provider.attach("W1", json!({}), 500_000).unwrap();
    let request:Request=serde_json::from_value(json!({"contract":"H1","requestId":"routes","workspaceId":"W1","sessionId":"S1","revision":7,"operation":"routes","query":""})).unwrap();
    let exported = provider
        .routes(&h, &request, &Cancellation::default())
        .unwrap();
    assert_eq!(calls.len(), 17);
    assert_eq!(definitions.len(), 17);
    for (call, expected) in calls.iter().zip(&definitions) {
        let matching: Vec<_> = exported
            .iter()
            .filter(|r| r.confidence == Confidence::Exact && r.compatible(expected))
            .collect();
        assert_eq!(serde_json::to_value(matching).unwrap(), json!([call]));
        let forward: Vec<_> = definitions.iter().filter(|d| call.compatible(d)).collect();
        assert_eq!(serde_json::to_value(forward).unwrap(), json!([expected]));
        for (name, wrong) in [
            ("workspaceId", json!("W2")),
            ("revision", json!(6)),
            ("method", json!("PATCH")),
            ("path", json!(format!("{}/", expected.path))),
        ] {
            let mut other: Value = json!(expected);
            other[name] = wrong;
            let mismatch: Route = serde_json::from_value(other).unwrap();
            assert!(!call.compatible(&mismatch) && !mismatch.compatible(call));
        }
    }
    assert!(
        exported
            .iter()
            .any(|x| x.confidence == Confidence::Inferred && x.path.contains("userId"))
    );
}
