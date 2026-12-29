use hyper_lsp_core::{Cancellation, LanguageProvider, MemoryHost, Page, Request, collect};
use hyper_web_lsp::{Project, create_provider};
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use url::Url;
const ROOT: &str = "tests/fixtures/ruoyi";
const FILES: [&str; 5] = [
    "tsconfig.json",
    "src/views/system/user/index.vue",
    "src/views/system/role/index.vue",
    "src/api/system/user.js",
    "src/api/system/role.js",
];
fn location(item: &Value) -> Value {
    json!({"uri":item["uri"],"range":item["range"]})
}
fn classify(hits: &[Value], direct: bool, expected: &Value) -> &'static str {
    if hits.is_empty() {
        "miss"
    } else if direct {
        if hits.len() == 1 && location(&hits[0]) == *expected {
            "direct"
        } else {
            "wrong"
        }
    } else if hits.iter().any(|v| location(v) == *expected) {
        "candidate"
    } else {
        "wrongCandidate"
    }
}
#[test]
fn real_navigation() {
    let root = Url::from_directory_path(fs::canonicalize(ROOT).unwrap()).unwrap();
    let mut project = Project::at(root.clone());
    let docs: std::collections::BTreeMap<String, Arc<str>> = FILES
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(format!("{ROOT}/{path}")).unwrap();
            project.put(path, &text);
            (root.join(path).unwrap().to_string(), Arc::from(text))
        })
        .collect();
    let budget = Arc::new(hyper_lsp_core::Budget::new(8_000_000));
    let runtime =
        hyper_lsp_core::shared::Runtime::new("W1", root.as_str(), budget.clone()).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&runtime, root.as_str(), 2_000_000).unwrap();
    runtime
        .apply(&[hyper_lsp_core::Change::Rescan {
            files: docs.clone(),
        }])
        .unwrap();
    let shared = web.provider(runtime.session("S1").unwrap()).unwrap();
    let handle = shared.attach("W1", json!({}), 2_000_000).unwrap();
    let provider = create_provider(
        Arc::new(MemoryHost::new(root.as_str(), 4_000_000, 7, docs)),
        json!({"rootUri":root.as_str()}),
    );
    let h = provider.attach("W1", json!({}), 2_000_000).unwrap();
    let mut queries = vec![];
    let mut expected = vec![];
    for (idx, row) in include_str!("fixtures/navigation.txt").lines().enumerate() {
        let cells: Vec<_> = row.split_whitespace().collect();
        let num = |i: usize| cells[i].parse::<usize>().unwrap();
        let module = cells[0];
        let source = format!("src/views/system/{module}/index.vue");
        let dest = if cells[7] == "vue" {
            source.clone()
        } else {
            format!("src/api/system/{module}.js")
        };
        let line = fs::read_to_string(format!("{ROOT}/{dest}")).unwrap();
        assert_eq!(&line.lines().nth(num(4)).unwrap()[num(5)..num(6)], cells[3]);
        let source_text = fs::read_to_string(format!("{ROOT}/{source}")).unwrap();
        assert!(source_text.lines().nth(num(1)).unwrap()[num(2) - 2..].starts_with(cells[3]));
        queries.push(json!({"contract":"H1","requestId":format!("case-{idx}"),"workspaceId":"W1","sessionId":"S1","revision":7,"operation":"definition","document":{"uri":root.join(&source).unwrap().as_str(),"version":1},"position":{"line":num(1),"character":num(2)}}));
        expected.push(json!({"uri":root.join(&dest).unwrap().as_str(),"range":{"start":{"line":num(4),"character":num(5)},"end":{"line":num(4),"character":num(6)}}}));
    }
    // These two real imports point outside the deliberately mounted slice.
    for (module, line, character) in [("user", 195, 47), ("role", 379, 4)] {
        let uri = root
            .join(&format!("src/views/system/{module}/index.vue"))
            .unwrap();
        queries.push(json!({"contract":"H1","requestId":format!("missing-{module}"),"workspaceId":"W1","sessionId":"S1","revision":7,"operation":"definition","document":{"uri":uri.as_str(),"version":1},"position":{"line":line,"character":character}}));
    }
    let dir = std::path::Path::new("target");
    fs::create_dir_all(dir).unwrap();
    let mut report = vec![];
    let mut reached = std::collections::BTreeSet::new();
    let mut parsed = 0;
    for (i, q) in queries.iter().enumerate() {
        let r: Request = serde_json::from_value(q.clone()).unwrap();
        let raw = project.query(q, false);
        let core = collect(&provider, &h, &r, &Cancellation::default());
        let mut current = r.clone();
        current.revision = handle.revision();
        let cached = collect(&shared, &handle, &current, &Cancellation::default());
        assert_eq!(cached.status, core.status);
        assert_eq!(cached.complete, core.complete);
        assert_eq!(
            serde_json::to_value(&cached.items).unwrap(),
            serde_json::to_value(&core.items).unwrap()
        );
        if i < expected.len() {
            assert!(cached.direct(&current).is_some());
        } else {
            assert!(cached.items.is_empty() && cached.reason.is_some());
        }
        // These queries reach each user/role view before its API module.
        // Only a first visit to a new target may extract more facts.
        if let Some(target) = expected.get(i)
            && reached.insert(target["uri"].as_str().unwrap())
        {
            assert!(web.parses() > parsed);
            parsed = web.parses();
        }
        assert_eq!(web.parses(), parsed);
        let again = collect(&shared, &handle, &current, &Cancellation::default());
        assert_eq!(again.status, cached.status);
        assert_eq!(again.items, cached.items);
        assert_eq!(web.parses(), parsed);

        let mut scores = vec![];
        // The shared Runtime assigns its own revision. Validate each page
        // against the request that actually produced it.
        for (v, request) in [
            (raw, &r),
            (serde_json::to_value(core).unwrap(), &r),
            (serde_json::to_value(cached).unwrap(), &current),
        ] {
            let page: Page = serde_json::from_value(v.clone()).unwrap();
            if i >= expected.len() {
                assert_eq!(page.status, hyper_lsp_core::Status::Partial);
                assert!(
                    !page.complete
                        && page.items.is_empty()
                        && page.reason.is_some_and(|s| !s.trim().is_empty())
                );
                scores.push("unresolved");
                continue;
            }
            scores.push(classify(
                v["items"].as_array().unwrap(),
                page.direct(request).is_some(),
                &expected[i],
            ));
        }
        report.push(scores);
    }
    eprintln!(
        "ruoyi positive={} negative={} parses={} peak={} retained={}",
        expected.len(),
        queries.len() - expected.len(),
        parsed,
        budget.peak(),
        budget.in_use()
    );
    shared.release(&handle, None, "done");
    assert_eq!(budget.in_use(), 0);
    let observed = json!({
        "columns": ["library", "core", "shared"],
        "navigation": &report[..expected.len()],
        "negative": &report[expected.len()..]
    });
    fs::write(
        dir.join("navigation.json"),
        serde_json::to_vec_pretty(&observed).unwrap(),
    )
    .unwrap();
    let oracle: Value = serde_json::from_str(include_str!("../docs/g2/navigation.json")).unwrap();
    assert_eq!(observed, oracle);
    assert!(
        report[..expected.len()]
            .iter()
            .flatten()
            .all(|v| *v == "direct"),
        "{report:?}"
    );
}
