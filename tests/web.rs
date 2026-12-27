use hyper_web_lsp::Project;
use serde_json::{Value, json};
fn project() -> Project {
    let mut p = Project::default();
    p.put(
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
    );
    p.put("src/index.ts", "export * from './user'");
    p.put(
        "src/user.ts",
        "export default function load(){} export function list(){}",
    );
    p.put("main.ts", "import {list} from '@/index'; list()");
    p
}
#[test]
fn alias_barrel() {
    assert_eq!(
        project().definition("main.ts", 0, 31)[0]["uri"],
        "file:///fixture/src/user.ts"
    );
}
#[test]
fn default_through_named_cycle() {
    let mut p = project();
    p.put(
        "src/index.ts",
        "export * from './cycle'; export {default as run} from './user'",
    );
    p.put("src/cycle.ts", "export * from './index'");
    p.put("app.js", "import {run} from './src/cycle'; run()");
    assert_eq!(p.definition("app.js", 0, 34)[0]["name"], "load");
}
#[test]
fn config_rebinds_without_guessing() {
    let mut p = project();
    p.put("other/index.ts", "export const list = 1");
    p.put(
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["src/*","other/*"]}}}"#,
    );
    let hits = p.definition("main.ts", 0, 31);
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|x| x["confidence"] == "inferred"));
    p.put(
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":"other","paths":{"@/*":["*"]}}}"#,
    );
    assert_eq!(
        p.definition("main.ts", 0, 31)[0]["uri"],
        "file:///fixture/other/index.ts"
    );
}
#[test]
fn vue_event() {
    let mut p = Project::default();
    p.put(
        "tsconfig.json",
        include_str!("../examples/users/tsconfig.json"),
    );
    p.put(
        "src/api/user.ts",
        include_str!("../examples/users/src/api/user.ts"),
    );
    p.put(
        "src/Users.vue",
        include_str!("../examples/users/src/Users.vue"),
    );
    assert_eq!(
        p.definition("src/Users.vue", 0, 27)[0]["range"],
        json!({"start":{"line":0,"character":16},"end":{"line":0,"character":20}})
    );
}
fn request(op: &str) -> Value {
    json!({"contract":"H1","workspaceId":"W1","sessionId":"S1","revision":7,"requestId":"r1","operation":op,"query":""})
}
#[test]
fn common_call() {
    let fix: Value = serde_json::from_str(include_str!("../docs/fixtures.json")).unwrap();
    let mut p = Project::default();
    p.put("user.ts", fix["documents"]["user.ts"].as_str().unwrap());
    assert_eq!(
        p.query(&request("routes"), false)["items"][0],
        fix["routes"][1]
    );
}
#[test]
fn uncertain_and_static_calls() {
    let mut p = Project::default();
    p.put("a.ts",r#"axios.post('/Users/'+'42/');request({url:`/api/${42}`,method:'get'});fetch(base+'/users',{method:m});axios({baseURL:host,url:'/a',method:'POST'})"#);
    let r = p.query(&request("routes"), false);
    assert_eq!(r["status"], "partial");
    let facts: Vec<_> = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| json!([x["method"], x["path"], x["confidence"]]))
        .collect();
    assert_eq!(
        json!(facts),
        json!([
            ["POST", "/Users/42/", "exact"],
            ["GET", "/api/42", "exact"],
            ["ANY", "base+'/users'", "inferred"],
            ["POST", "/a", "inferred"]
        ])
    );
}
#[test]
fn session_snapshot() {
    let mut p = project();
    p.bind("W1", 7);
    let mut q = request("definition");
    q["document"] = json!({"uri":"file:///fixture/main.ts","version":2});
    q["position"] = json!({"line":0,"character":31});
    assert!(p.open("S1", "main.ts", 2, "import {load} from './x';     load()"));
    assert!(!p.open("S1", "main.ts", 1, ""));
    assert_eq!(p.query(&q, false)["status"], "partial");
    q["sessionId"] = json!("S2");
    assert_eq!(p.query(&q, false)["items"][0]["name"], "list");
    assert_eq!(p.query(&q, true)["status"], "cancelled");
    for (field, value) in [("workspaceId", json!("W2")), ("revision", json!(6))] {
        let mut old = q.clone();
        old[field] = value;
        let r = p.query(&old, false);
        assert_eq!(r["status"], "stale");
        assert_eq!(r["items"], json!([]));
    }
}
#[test]
fn structure() {
    let mut p = Project::default();
    let fixture: Value = serde_json::from_str(include_str!("../docs/fixtures.json")).unwrap();
    p.put(
        "unicode.ts",
        fixture["documents"]["unicode.ts"].as_str().unwrap(),
    );
    p.put(
        "a.ts",
        "interface Api {run():void}\r\ntype T=Api; class C implements Api {run(){}}",
    );
    let r = p.query(&request("workspaceSymbol"), false);
    assert_eq!(r["items"][6]["range"], fixture["utf16"]["range"]);
    let names: Vec<_> = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| &x["name"])
        .collect();
    assert_eq!(
        json!(names),
        json!(["Api", "run", "T", "C", "run", "s", "openFile"])
    );
}
#[test]
fn packages() {
    let mut p = Project::default();
    p.put("package.json", r#"{"workspaces":["packages/*"]}"#);
    p.put(
        "packages/ui/package.json",
        r#"{"name":"@app/ui","main":"index.js","types":"index.d.ts"}"#,
    );
    p.put("packages/ui/index.js", "export default function Button(){}");
    p.put(
        "packages/ui/index.d.ts",
        "export declare function Layout():void;",
    );
    p.put("a.tsx", "import Button from '@app/ui'; const app=<Button/>");
    p.put("b.ts", "import type {Layout} from '@app/ui';");
    assert_eq!(
        p.definition("a.tsx", 0, 42)[0]["uri"],
        "file:///fixture/packages/ui/index.js"
    );
    assert_eq!(
        p.definition("b.ts", 0, 14)[0]["uri"],
        "file:///fixture/packages/ui/index.d.ts"
    );
}
#[test]
fn pages() {
    let p = project();
    let mut q = request("workspaceSymbol");
    q["limit"] = json!(1);
    let r = p.query(&q, false);
    assert_eq!(r["items"].as_array().unwrap().len(), 1);
    q["cursor"] = r["nextCursor"].clone();
    assert!(q["cursor"].is_string());
    assert_eq!(p.query(&q, false)["items"][0]["name"], "list");
    q["sessionId"] = json!("S2");
    assert_eq!(p.query(&q, false)["status"], "stale");
}
#[test]
fn vue_multiple_blocks() {
    let mut p = project();
    p.put("A.vue","<script>export default {methods:{save(){}}}</script>\r\n<template>中🚀<Widget @submit='save'>{{ count }}</Widget></template>\r\n<script setup>import Widget from './src/user';const count=1</script>");
    for (col, name, line) in [(14, "load", 0), (30, "save", 0), (40, "count", 2)] {
        let hits = p.definition("A.vue", 1, col);
        assert_eq!(hits[0]["name"], name);
        assert_eq!(hits[0]["range"]["start"]["line"], line);
    }
}
fn at(op: &str, path: &str, col: usize) -> Value {
    let mut q = request(op);
    q["document"] = json!({"uri":format!("file:///fixture/{path}"),"version":1});
    q["position"] = json!({"line":0,"character":col});
    q
}
#[test]
fn references_by_binding() {
    let mut p = project();
    p.put("other.ts", "function list(){} list()");
    let mut q = at("references", "main.ts", 31);
    q["includeDeclaration"] = json!(false);
    let r = p.query(&q, false);
    let hits = r["items"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|x| x["uri"] == "file:///fixture/main.ts"));
    q["includeDeclaration"] = json!(true);
    assert_eq!(
        p.query(&q, false)["items"][2]["uri"],
        "file:///fixture/src/user.ts"
    );
}
#[test]
fn declared_type_chain() {
    let mut p = Project::default();
    p.put(
        "api.ts",
        "interface Api {} class Client implements Api {} const server: Api = new Client()",
    );
    let ty = p.query(&at("typeDefinition", "api.ts", 55), false);
    assert_eq!(ty["items"][0]["name"], "Api");
    let imp = p.query(&at("implementation", "api.ts", 11), false);
    assert_eq!(imp["items"][0]["name"], "Client");
    let hover = p.query(&at("hover", "api.ts", 55), false);
    assert_eq!(hover["items"][0]["text"], "variable server: Api");
}
#[test]
fn no_speculative_member_jump() {
    let mut p = Project::default();
    p.put("a.ts", "class X {run(){}} unknown.run()");
    assert!(
        p.definition("a.ts", 0, 27)
            .iter()
            .all(|x| x["confidence"] != "exact")
    );
    p.put("a.ts", "function run(){} run(); const a = ");
    let r = p.query(&at("definition", "a.ts", 18), false);
    assert_eq!(r["status"], "partial");
}
#[test]
fn router_path_to_component() {
    let mut p = project();
    let source = "import Users from './src/user'; const routes=[{path:'/users',component: Users}]";
    p.put("routes.ts", source);
    let hits = p.definition("routes.ts", 0, 55);
    assert_eq!(hits[0]["name"], "load");
    assert_eq!(hits[0]["confidence"], "inferred");
    assert_eq!(p.query(&request("routes"), false)["items"], json!([]));
}
#[test]
fn escaped_uri_hover_uses_original_position() {
    let mut p = project();
    p.put("中 文.ts", "import {list} from '@/index';\r\n'🚀'; list()");
    let mut q = at("hover", "%E4%B8%AD%20%E6%96%87.ts", 7);
    q["position"]["line"] = json!(1);
    let r = p.query(&q, false);
    assert_eq!(r["document"], q["document"]);
    assert_eq!(
        r["items"][0]["range"],
        json!({"start":{"line":1,"character":6},"end":{"line":1,"character":10}})
    );
    q["document"]["uri"] = json!("file:///fixture/%2E%2E/main.ts");
    assert!(p.query(&q, false)["items"].as_array().unwrap().is_empty());
}
#[test]
fn session_cursor_and_scope() {
    let mut p = project();
    p.bind("W1", 7);
    let mut q = request("workspaceSymbol");
    q["limit"] = json!(1);
    let old = p.query(&q, false);
    p.open("S1", "other.ts", 1, "export function alpha(){}");
    q["cursor"] = old["nextCursor"].clone();
    assert_eq!(p.query(&q, false)["status"], "stale");
    p.close("S1", "other.ts");
    p.put("src/user.ts", "export function changed(){}");
    assert_eq!(p.query(&q, false)["status"], "stale");
}
#[test]
fn tsconfig_comments_and_trailing_commas() {
    let mut p = project();
    p.put(
        "tsconfig.json",
        r#"{// comment
 "compilerOptions":{"paths":{"@/*":["src/*",],},},}"#,
    );
    assert_eq!(p.definition("main.ts", 0, 31)[0]["name"], "list");
}

#[test]
fn alias_specificity_precedes_candidate_existence() {
    let mut p = project();
    p.put("legacy/index.ts", "export const list = 1");
    for (paths, resolved) in [
        (json!({"@/*":["legacy/*"],"@/index":["src/index"]}), true),
        (json!({"@/*":["legacy/*"],"@/in*":["src/in*"]}), true),
        (json!({"@/*":["legacy/*"],"@/index":["missing"]}), false),
        (json!({"@/*":["legacy/*"],"@/*ex":["src/*ex"]}), false),
    ] {
        p.put(
            "tsconfig.json",
            &json!({"compilerOptions":{"paths":paths}}).to_string(),
        );
        let hits = p.definition("main.ts", 0, 31);
        if resolved {
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0]["uri"], "file:///fixture/src/user.ts");
        } else {
            assert!(hits.is_empty());
        }
    }
}

#[test]
fn one_surviving_export_does_not_prove_an_ambiguous_module() {
    for via in [
        "import {list} from '@/api'; list()",
        "import {list} from './barrel'; list()",
    ] {
        for barrel in ["export {list} from '@/api'", "export * from '@/api'"] {
            let mut p = Project::default();
            p.put(
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"@/api":["old","live"]}}}"#,
            );
            p.put("old.ts", "export const unrelated=1");
            p.put("live.ts", "export function list(): number {return 1}");
            p.put("barrel.ts", barrel);
            p.put("app.ts", via);
            let at_call = via.rfind("list").unwrap();
            let response = p.query(&at("definition", "app.ts", at_call), false);
            assert_eq!(response["status"], "partial", "{response}");
            assert_eq!(response["complete"], false);
            assert_eq!(response["items"][0]["confidence"], "inferred");
            assert_eq!(response["items"][0]["uri"], "file:///fixture/live.ts");
            for op in ["hover", "references"] {
                let mut q = at(op, "app.ts", at_call);
                if op == "references" {
                    q["includeDeclaration"] = json!(true);
                }
                let page = p.query(&q, false);
                assert_eq!(page["status"], "partial");
                assert_eq!(page["items"], json!([]));
            }
            p.put(
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"@/api":["live"]}}}"#,
            );
            let ok = p.query(&at("definition", "app.ts", at_call), false);
            assert_eq!(ok["items"][0]["confidence"], "exact");
            assert_eq!(ok["complete"], true);
        }
    }
}

#[test]
fn deep_definition_and_reverse_references_follow_the_same_export_chain() {
    let mut p = Project::default();
    let app = "import {load as get} from './layer0'; get()";
    p.put("app.ts", app);
    for i in 0..160 {
        p.put(
            &format!("layer{i}.ts"),
            &format!(
                "export {symbol} from './layer{}'",
                i + 1,
                symbol = if i % 2 == 0 { "{load}" } else { "*" }
            ),
        );
    }
    p.put("layer160.ts", "export function load() {}");
    p.put("unrelated.ts", "export function load() {}");
    let q = at("definition", "app.ts", app.rfind("get").unwrap());
    let hit = p.query(&q, false);
    assert_eq!(hit["status"], "ok", "{hit}");
    assert_eq!(hit["items"][0]["uri"], "file:///fixture/layer160.ts");
    assert_eq!(hit["items"][0]["confidence"], "exact");
    let mut refs = at("references", "layer160.ts", 17);
    refs["includeDeclaration"] = json!(false);
    let page = p.query(&refs, false);
    assert!(
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["uri"] == "file:///fixture/app.ts"
                && v["range"]["start"]["character"] == app.rfind("get").unwrap())
    );
    p.put("layer140.ts", "export * from './layer0'");
    let cycle = p.query(&q, false);
    assert_eq!(cycle["status"], "partial");
    assert_eq!(cycle["items"], json!([]));
    assert_eq!(p.query(&q, true)["status"], "cancelled");
}

#[test]
fn only_proven_http_methods_survive_dynamic_options_and_comments() {
    let mut p = Project::default();
    p.put(
        "api.ts",
        r#"
fetch(/* url */ '/a', /* options */ {method:'POST'});
fetch('/b', {method});
fetch('/c', {method:'GET', ...opts});
fetch('/d', {[key]:'post'});
request({url:'/e', method:'post', ...opts});
request({...opts, url:'/f', method:'patch'});
request({url:'/g', method:'delete', data});
fetch('/h', {/* explain */ method:'put'});
fetch('/i', {method:'POST', ['method']:runtime});
request({url, method:'post'});
"#,
    );
    let result = p.query(&request("routes"), false);
    assert_eq!(result["status"], "partial");
    assert_eq!(result["complete"], false);
    let facts = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| json!([v["path"], v["method"], v["confidence"]]))
        .collect::<Vec<_>>();
    assert_eq!(
        json!(facts),
        json!([
            ["/a", "POST", "exact"],
            ["/b", "ANY", "inferred"],
            ["/c", "ANY", "inferred"],
            ["/d", "ANY", "inferred"],
            ["/e", "ANY", "inferred"],
            ["/f", "PATCH", "inferred"],
            ["/g", "DELETE", "inferred"],
            ["/h", "PUT", "exact"],
            ["/i", "ANY", "inferred"],
            ["url", "POST", "inferred"]
        ])
    );
}

#[test]
fn route_literals_preserve_utf16_spans_and_never_use_numeric_token_spelling_as_a_url() {
    let mut p = Project::default();
    let text = r#"/*😀*/ fetch(`https://example.invalid/api/${0x2a}?x=1#tab`);
fetch('/api/' /* comment */ + ('users' + '/list'));
fetch(`/api/${1_024}`);
fetch(`/api/${9007199254740993}`);
fetch(`/api/${1+2}`);
fetch(`/api/${1e2}`);
fetch(`/api/${/*comment*/42}`);"#;
    p.put("a.ts", text);
    let result = p.query(&request("routes"), false);
    let rows = result["items"].as_array().unwrap();
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[0]["path"], "https://example.invalid/api/42?x=1#tab");
    assert_eq!(rows[0]["confidence"], "exact");
    let line = text.lines().next().unwrap();
    let first = line.find('`').unwrap() + 1;
    let last = line.rfind('`').unwrap();
    assert_eq!(
        rows[0]["range"]["start"]["character"],
        line[..first].encode_utf16().count()
    );
    assert_eq!(
        rows[0]["range"]["end"]["character"],
        line[..last].encode_utf16().count()
    );
    assert_eq!(rows[1]["path"], "/api/users/list");
    assert_eq!(rows[2]["path"], "/api/1024");
    for row in &rows[3..6] {
        assert_eq!(row["confidence"], "inferred");
    }
    assert_eq!(rows[6]["path"], "/api/42");
    assert_eq!(result["status"], "partial");
    let mut q = request("routes");
    q["query"] = json!("/api/42");
    let filtered = p.query(&q, false);
    assert_eq!(filtered["items"].as_array().unwrap().len(), 2);
    assert_eq!(filtered["complete"], true);
}

#[test]
fn corrupted_continuations_never_silently_skip_an_h1_page() {
    let mut p = Project::default();
    p.put(
        "api.ts",
        "function load(){} load(); load(); load(); fetch('/a');fetch('/b');fetch('/c')",
    );
    for mut query in [request("routes"), at("references", "api.ts", 10)] {
        if query["operation"] == "references" {
            query["includeDeclaration"] = json!(false);
        }
        query["limit"] = json!(1);
        let first = p.query(&query, false);
        let valid = first["nextCursor"].as_str().unwrap();
        let mut broken = valid.to_owned();
        let last = broken.pop().unwrap();
        broken.push(if last == '2' { '3' } else { '2' });
        query["cursor"] = json!(broken);
        let stale = p.query(&query, false);
        assert_eq!(stale["status"], "stale", "{stale}");
        assert!(stale["items"].as_array().unwrap().is_empty());
        query["cursor"] = json!(valid);
        query["requestId"] = json!("continue");
        let next = p.query(&query, false);
        assert_eq!(next["items"].as_array().unwrap().len(), 1);
        assert_ne!(first["items"], next["items"]);
        assert!(next["nextCursor"].is_string());
    }
}

#[test]
fn http_import_aliases_require_direct_unshadowed_clients() {
    let mut p = Project::default();
    p.put(
        "api.ts",
        r#"
import client from 'axios'
import {default as service} from '@/utils/request'
import type ghost from 'axios'
import fake from './axios'
export function list(params:any) {return service({url:'/users', method:'get',params:params})}
export function download(url:string) {return client({method:'post',url:url})}
function local(client:any) {return client.get('/parameter')}
function other(){return service({url:'/local',method:'get'});var service=log}
client.get('/status')
ghost.get('/ghost')
fake.post('/fake')
"#,
    );
    p.put(
        "more.ts",
        r#"
import axios from 'axios';
function run(axios:any){return axios.post('/shadow')}
axios.post('/valid');
function skip(fetch:any){fetch('/not-an-http-call')}
"#,
    );
    let r = p.query(&request("routes"), false);
    let rows = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| json!([v["method"], v["path"], v["confidence"]]))
        .collect::<Vec<_>>();
    assert_eq!(
        json!(rows),
        json!([
            ["GET", "/users", "exact"],
            ["POST", "url", "inferred"],
            ["GET", "/status", "exact"],
            ["POST", "/valid", "exact"]
        ])
    );
    assert_eq!(r["status"], "partial");
    let mut q = request("routes");
    q["query"] = json!("/");
    let paths = p.query(&q, false);
    assert_eq!(paths["items"].as_array().unwrap().len(), 3);
    assert_eq!(paths["complete"], true);
}

#[test]
fn unknown_request_origin_keeps_only_a_partial_candidate() {
    let mut p = Project::default();
    p.put(
        "api.ts",
        "import request from './external-wrapper'; request({url:'/existing',method:'POST'})",
    );
    let r = p.query(&request("routes"), false);
    assert_eq!(r["status"], "partial");
    assert_eq!(r["items"][0]["path"], "/existing");
    assert_eq!(r["items"][0]["confidence"], "inferred");
    assert_eq!(r["complete"], false);
}

#[test]
fn reference_pages_exclude_declaration_and_respect_shadowing() {
    let mut p = Project::default();
    p.put(
        "a.ts",
        "export const x=1; x;\nfunction f(){const x=2; x;}\n'😀'; x;",
    );
    p.put("b.ts", "import {x} from './a'; x; x;");
    let mut q = at("references", "a.ts", 13);
    q["includeDeclaration"] = json!(false);
    q["limit"] = json!(2);
    let mut hits = vec![];
    for n in [2, 2, 1] {
        let r = p.query(&q, false);
        assert_eq!(r["status"], "partial");
        let items = r["items"].as_array().unwrap();
        assert_eq!(items.len(), n);
        for item in items {
            hits.push(item["range"]["start"]["character"].as_u64().unwrap());
        }
        q["cursor"] = r["nextCursor"].clone();
    }
    assert_eq!(hits, [18, 6, 8, 23, 26]);
    assert!(q["cursor"].is_null());
}

#[test]
fn axios_alias_verbs_distinguish_config_from_request_body() {
    let mut p = Project::default();
    p.put(
        "api.ts",
        r#"import {default as client} from 'axios';
client.get('/users', /* endpoint */ {baseURL: host});
client.delete('/remove', options);
client.head('/header', { ...settings });
client.options('/preflight', { [key]: value });
client.post('/save', {baseURL: bodyField});
client.put('/write', data, {baseURL});
client.patch('/patch', /* body */ data, /* config */ {params: query});
function local(client: any) { client.get('/shadow', options) }"#,
    );
    let mut q = request("routes");
    q["query"] = json!("/users");
    let page = p.query(&q, false);
    assert_eq!(page["status"], "partial");
    assert_eq!(page["complete"], false);
    assert!(page["reason"].as_str().is_some_and(|s| !s.is_empty()));
    q["query"] = json!("/");
    let all = p.query(&q, false);
    let rows = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| json!([item["method"], item["path"], item["confidence"]]))
        .collect::<Vec<_>>();
    assert_eq!(
        json!(rows),
        json!([
            ["GET", "/users", "inferred"],
            ["DELETE", "/remove", "inferred"],
            ["HEAD", "/header", "inferred"],
            ["OPTIONS", "/preflight", "inferred"],
            ["POST", "/save", "exact"],
            ["PUT", "/write", "inferred"],
            ["PATCH", "/patch", "exact"]
        ])
    );
    q["query"] = json!("/save");
    let body = p.query(&q, false);
    assert_eq!(body["complete"], true);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
}
