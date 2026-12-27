use hyper_lsp_core::{editor::*, *};
use hyper_web_lsp::create_provider;
use std::sync::Arc;
fn session(text: &str) -> impl Fn(Action) -> editor::Page {
    let root = "file:///fixture/";
    let uri = "file:///fixture/Test.vue";
    let host = MemoryHost::new(root, 4_000_000, 7, [(uri.into(), text.into())].into());
    let p = create_provider(Arc::new(host), serde_json::json!({"rootUri":root}));
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    move |action| {
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        let q = e.query(
            "q",
            Some(Document {
                uri: uri.into(),
                version: 1,
            }),
            action,
            20,
        );
        e.run(q, &Cancellation::default())
    }
}
fn run(text: &str, action: Action) -> editor::Page {
    session(text)(action)
}
const SRC: &str = "<script setup lang='ts'>\r\nfunction listUser(query: string): void {}\r\n/*😀*/ listUser('x')\r\n</script>";
#[test]
fn vue_completion() {
    let page = run(
        SRC,
        Action::Completion {
            position: Position {
                line: 2,
                character: 11,
            },
            trigger: None,
        },
    );
    assert!(
        matches!(&page.items[..],[Entry::Completion{label,replace,..}] if label=="listUser" && replace.expected=="listUser" && replace.range.start.character==7)
    );
}
#[test]
fn vue_call_info() {
    let page = run(
        SRC,
        Action::Hover(Position {
            line: 2,
            character: 10,
        }),
    );
    assert!(
        matches!(&page.items[..],[Entry::Hover{signature,source,..}] if signature=="listUser(query: string): void"&&source.range.start.line==1)
    );
    let page = run(
        SRC,
        Action::SignatureHelp(Position {
            line: 2,
            character: 16,
        }),
    );
    assert!(matches!(
        &page.items[..],
        [Entry::SignatureHelp {
            active_parameter: Some(0),
            ..
        }]
    ));
    assert!(
        run(
            &SRC.replace("listUser('x')", "obj.listUser('x')"),
            Action::Hover(Position {
                line: 2,
                character: 14
            })
        )
        .items
        .is_empty()
    );
}
#[test]
fn vue_safe_edits() {
    let text = "<template>;;</template>\r\n<script setup>\r\nconst x=';;';;\r\n</script>";
    let query = session(text);
    let d = query(Action::Diagnostics(Scope::File));
    let [Entry::Diagnostic { id, location, .. }] = &d.items[..] else {
        panic!("expected one redundant semicolon")
    };
    let fixes = query(Action::CodeActions {
        diagnostic_id: id.clone(),
        range: location.range,
    });
    let [Entry::CodeAction { edits, .. }] = &fixes.items[..] else {
        panic!()
    };
    assert_eq!(
        apply_edits(text, edits).unwrap(),
        text.replace(";;\r\n", ";\r\n")
    );
    let format = |line| {
        run(
            text,
            Action::Format {
                selection: Some(Range {
                    start: Position { line, character: 0 },
                    end: Position {
                        line,
                        character: 13,
                    },
                }),
                newline: "\r\n".into(),
                style: String::new(),
            },
        )
    };
    let page = format(2);
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!()
    };
    assert_eq!(
        apply_edits(text, edits).unwrap(),
        text.replace("x=", "x = ")
    );
    assert!(format(0).items.is_empty());
}
#[test]
fn vue_format_selection_does_not_indent_the_next_line() {
    let text = "<script setup lang='ts'>\r\nfunction listUser() {\r\nconst icon='😀'\r\nreturn icon\r\n}\r\n</script>";
    let ask = session(text);
    let start = position(text, text.find("const icon").unwrap()).unwrap();
    let end = position(text, text.find("return icon").unwrap()).unwrap();
    let format = |selection| {
        ask(Action::Format {
            selection,
            newline: "\n".into(),
            style: "default".into(),
        })
    };
    let page = format(Some(Range { start, end }));
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!("missing selection format {:?}", page.status)
    };
    let fixed = apply_edits(text, edits).unwrap();
    assert_eq!(
        fixed,
        text.replace("const icon='😀'\r\n", "  const icon = '😀'\n")
    );
    assert!(format(Some(Range { start, end: start })).items.is_empty());
    // Existing indentation on the next line must not suppress the
    // selected newline conversion or be rewritten.
    let indented = text.replace("return icon", "    return icon");
    let page = run(
        &indented,
        Action::Format {
            selection: Some(Range { start, end }),
            newline: "\n".into(),
            style: "default".into(),
        },
    );
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!("missing selection format")
    };
    assert_eq!(
        apply_edits(&indented, edits).unwrap(),
        fixed.replace("return icon", "    return icon")
    );
    let whole = format(None);
    let [Entry::Format { edits, .. }] = &whole.items[..] else {
        panic!("missing full format")
    };
    assert!(
        apply_edits(text, edits)
            .unwrap()
            .contains("{\n  const icon = '😀'\n  return icon\n}")
    );
}

#[test]
fn no_script_completion_in_template_or_string() {
    for text in [
        "<template>listU</template>\r\n<script setup>function listUser(){}</script>",
        "<script setup>'listU';function listUser(){}</script>",
    ] {
        let at = position(text, text.find("listU").unwrap() + 5).unwrap();
        assert!(
            run(
                text,
                Action::Completion {
                    position: at,
                    trigger: None
                }
            )
            .items
            .is_empty()
        );
    }
}

#[test]
fn ruoyi_shared_completion_revalidates_after_save() {
    use hyper_lsp_core::shared::Runtime;
    use hyper_web_lsp::WebAnalysis;
    let root = "file:///fixture/";
    let uri = "file:///fixture/user.js";
    let text = include_str!("fixtures/ruoyi/src/api/system/user.js");
    let budget = Arc::new(Budget::new(8_000_000));
    let rt = Runtime::new("W", root, budget.clone()).unwrap();
    let web = WebAnalysis::install(&rt, root, 2_000_000).unwrap();
    let save = |text: &str| {
        rt.apply(&[Change::Saved {
            uri: uri.into(),
            text: text.into(),
        }])
        .unwrap()
    };
    save(text);
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let generation = || h.revision();
    let e = Editor::new(&h, "S", &generation, Some(&p));
    let ticket = || {
        e.query(
            "prefix",
            Some(Document {
                uri: uri.into(),
                version: h.read("S", uri).unwrap().version,
            }),
            Action::Completion {
                position: Position {
                    line: 4,
                    character: 21,
                },
                trigger: None,
            },
            20,
        )
    };
    let c = Cancellation::default();
    let page = e.run(ticket(), &c);
    assert_eq!(page.status, Status::Partial);
    assert!(page.items.iter().any(|x|matches!(x,Entry::Completion{label,replace,..} if label=="listUser"&&replace.range.start.character==16&&replace.range.end.character==24)));
    let old = ticket();
    save(&text.replace("listUser", "loadUser"));
    assert_eq!(e.run(old, &c).status, Status::Stale);
    assert!(
        e.run(ticket(), &c)
            .items
            .iter()
            .any(|x| matches!(x,Entry::Completion{label,..} if label=="loadUser"))
    );
    assert_eq!(web.parses(), 2);
    c.cancel();
    assert_eq!(e.run(ticket(), &c).status, Status::Cancelled);
}

#[test]
fn imported_call_uses_one_authorized_origin() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/Test.vue";
    let body = "<script setup lang='ts'>\r\nimport {users as load} from '@/index';\r\n/*😀*/ load('a', 1)\r\n</script>";
    for (barrel, ok) in [
        ("export {listUser as users} from './api'", true),
        ("export type {listUser as users} from './api'", false),
        ("export {listUser as users} from './missing'", false),
        ("export * from './index'", false),
        (
            "export {listUser as users} from './api'; export {users} from './other'",
            false,
        ),
    ] {
        let files = [
            ("Test.vue", body),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
            ),
            ("src/index.ts", barrel),
            (
                "src/api.ts",
                "export function listUser(key: string, n: number): boolean {return true}",
            ),
            ("src/other.ts", "export function users(): void {}"),
        ]
        .into_iter()
        .map(|(k, v)| (format!("{root}{k}"), v.into()))
        .collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        let ask = |action| {
            e.run(
                e.query(
                    "q",
                    Some(Document {
                        uri: uri.into(),
                        version: 1,
                    }),
                    action,
                    10,
                ),
                &Cancellation::default(),
            )
        };
        let hover = ask(Action::Hover(Position {
            line: 2,
            character: 9,
        }));
        assert_eq!(hover.items.len(), usize::from(ok), "{barrel}");
        if ok {
            assert!(
                matches!(&hover.items[0],Entry::Hover{declaration,source,signature,..} if declaration.start.character==7&&source.document.uri.ends_with("/api.ts")&&source.range.start.character==16&&signature.ends_with(": boolean"))
            );
            assert!(matches!(
                &ask(Action::SignatureHelp(Position {
                    line: 2,
                    character: 17
                }))
                .items[..],
                [Entry::SignatureHelp {
                    active_parameter: Some(1),
                    ..
                }]
            ));
        }
    }
}

#[test]
fn ruoyi_handlers_resolve_imported_call_info_without_shadowing() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/src/User.vue";
    let api = include_str!("fixtures/ruoyi/src/api/system/user.js");
    let real = include_str!("fixtures/ruoyi/src/views/system/user/index.vue");
    let shadows = r#"<script setup>
import { getUser as load } from '@/api/system/user'
function ok(id) { return load(id).then(x=>x) }
function param(load){ load(1) }
function destructure({load}) { load(2) }
function hoisted() { load(3); var load = other }
function nestedVar() { load(4); if (ready) {var load=other} }
function local() { load(5); function load(){} }
function inner(){ items.map(load => load(6)) }
function late() { load(7); const {get:load}=other }
function loop() { load(8); for (var load of rows) {} }
</script>"#;
    for text in [real, shadows] {
        let files = [
            ("src/User.vue", text),
            ("src/api/system/user.js", api),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
            ),
        ]
        .into_iter()
        .map(|(k, v)| (format!("{root}{k}"), v.into()))
        .collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 12_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 2_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        let ask = |action| {
            e.run(
                e.query(
                    "handler",
                    Some(Document {
                        uri: uri.into(),
                        version: 1,
                    }),
                    action,
                    10,
                ),
                &Cancellation::default(),
            )
        };
        let check = |needle: &str, decl: &str| {
            let start = text.find(needle).unwrap();
            let name = needle.split_once('(').unwrap().0;
            let completion = ask(Action::Completion {
                position: position(text, start + 3).unwrap(),
                trigger: None,
            });
            assert_eq!(completion.status, Status::Partial);
            let matches = completion
                .items
                .iter()
                .filter(|item| {
                    matches!(item, Entry::Completion {label, replace, imports, ..}
                    if label == name && replace.expected == name
                        && replace.insert == name && imports.is_empty())
                })
                .count();
            assert_eq!(matches, usize::from(!decl.is_empty()), "{needle}");
            let hover = ask(Action::Hover(position(text, start + 1).unwrap()));
            let help = ask(Action::SignatureHelp(
                position(text, start + needle.find('(').unwrap() + 1).unwrap(),
            ));
            assert_eq!(hover.status, Status::Partial);
            if decl.is_empty() {
                assert!(hover.items.is_empty() && help.items.is_empty(), "{needle}");
                return;
            }
            let [
                Entry::Hover {
                    source, signature, ..
                },
            ] = &hover.items[..]
            else {
                panic!("missing {needle} {:?}", hover.items)
            };
            assert_eq!(signature, decl);
            assert_eq!(source.document.uri, format!("{root}src/api/system/user.js"));
            assert_eq!(
                source.range.start,
                position(api, api.find(decl).unwrap()).unwrap()
            );
            assert!(matches!(
                &help.items[..],
                [Entry::SignatureHelp {
                    active_parameter: Some(0),
                    ..
                }]
            ));
        };
        if text == real {
            check("listUser(proxy.", "listUser(query)");
            check("getUser(userId).then", "getUser(userId)");
        } else {
            check("load(id).then", "getUser(userId)");
            for i in 1..=8 {
                check(&format!("load({i})"), "");
            }
        }
    }
}

#[test]
fn handler_parameter_members_follow_their_own_declared_interface() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/User.vue";
    let real = include_str!("fixtures/ruoyi/src/views/system/user/index.vue");
    let line = real
        .lines()
        .find(|line| line.contains("const userId = row.userId || ids.value"))
        .unwrap();
    let body = format!(
        r#"<template>😀</template>
<script setup lang='ts'>
import type {{ User as Row }} from '@/index'
interface Other {{userName:string}}
const row:Other=globalRow
function handleUpdate(row:Row) {{
  /*😀*/ {line}
}}
function local(row:Other) {{ return row.us }}
function dynamic(row) {{ return row.us }}
function union(row:Other|Row) {{ return row.us }}
function generic<Row>(row:Row) {{ return row.us }}
function callback(row:Row) {{ items.map(row=>row.us) }}
function shadow(row:Row) {{ {{ const row:Other=x; row.us }} }}
function collision(row:Row) {{ row.us; var row=other }}
function destructured({{row}}:Row) {{ return row.us }}
function empty(row:Row) {{ row.us }}
function alias(row:Row) {{ const selected = row; return selected.us }}
function chained(row:Row) {{ const a = row; const selected = a; return selected.us }}
function field(row:Row) {{ const selected = row.profile; return selected.us }}
function projected(row:Row) {{ const a = row.profile; const selected = a; return selected.us }}
function before(row:Row) {{ selected.us; const selected = row }}
function mutable(row:Row) {{ let selected = row; selected.us }}
function computed(row:Row) {{ const selected = row[key]; return selected.us }}
function primitive(row:Row) {{ const selected = row.userId; selected.us }}
function missing(row:Row) {{ const selected = row.absent; selected.us }}
function opaque(row:Row) {{ const selected = get(row); selected.us }}
function shadowAlias(row:Row) {{ const selected = row; items.map(selected=>selected.us) }}
function duplicates(row:Row) {{ const selected = row; selected.us; var selected=other }}
function conditional(row:Row) {{ const selected = row || other; selected.us }}
function optional(row:Row) {{ const selected = row.maybe; selected.us }}
function ambiguous(row:Row) {{ const selected = row.uncertain; selected.us }}
</script>"#
    )
    .replace('\n', "\r\n");
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(12_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 1_000_000).unwrap();
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let save = |name: &str, text: &str| Change::Saved {
        uri: format!("{root}{name}"),
        text: text.into(),
    };
    rt.apply(&[
        save("User.vue", &body),
        save(
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
        ),
        save(
            "src/index.ts",
            "export { UserRecord as User } from './model'",
        ),
        save(
            "src/model.ts",
             "import type {Details as Other} from './profile'; export interface UserRecord {userId:number; profile:Other; maybe?:Other; uncertain:Other|string}",
        ),
        save("src/profile.ts","export interface Details {userEmail:string}",
        ),
    ])
    .unwrap();
    let ticket = |at| {
        e.query(
            "members",
            Some(Document {
                uri: uri.into(),
                version: h.read("S", uri).unwrap().version,
            }),
            Action::Completion {
                position: position(&body, at).unwrap(),
                trigger: None,
            },
            10,
        )
    };
    let c = Cancellation::default();
    let expected = [
        Some(("userId", "number")),
        Some(("userName", "string")),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(("userId", "number")),
    ];
    let starts = body
        .split_once("function alias")
        .unwrap()
        .0
        .match_indices("row.us")
        .map(|(i, _)| i + 6)
        .collect::<Vec<_>>();
    assert_eq!(starts.len(), expected.len());
    for (&at, want) in starts.iter().zip(expected) {
        let page = e.run(ticket(at), &c);
        assert_eq!(page.status, Status::Partial);
        if let Some((name, ty)) = want {
            let [
                Entry::Completion {
                    label,
                    type_name,
                    replace,
                    ..
                },
            ] = &page.items[..]
            else {
                panic!("missing {name} at {at}: {:?}", page.items)
            };
            assert_eq!(label, name);
            assert_eq!(type_name.as_deref(), Some(ty));
            assert_eq!(replace.range.start, position(&body, at - 2).unwrap());
            assert_eq!(
                replace.expected,
                if at == starts[0] { "userId" } else { "us" }
            );
        } else {
            assert!(page.items.is_empty(), "{at} {:?}", page.items);
        }
    }
    let aliases = body
        .match_indices("selected.us")
        .map(|(a, _)| a + 11)
        .collect::<Vec<_>>();
    assert_eq!(aliases.len(), 15);
    for (idx, &at) in aliases.iter().enumerate() {
        let page = e.run(ticket(at), &c);
        assert_eq!(page.status, Status::Partial);
        match idx {
            0 | 1 => assert!(
                matches!(&page.items[..],[Entry::Completion{label,..}] if label=="userId"),
                "{idx} {:?}",
                page.items
            ),
            2 | 3 => assert!(
                matches!(&page.items[..],[Entry::Completion{label,type_name:Some(ty),..}] if label=="userEmail" && ty=="string"),
                "{idx} {:?}",
                page.items
            ),
            _ => assert!(page.items.is_empty(), "{idx} {:?}", page.items),
        }
    }
    rt.apply(&[save(
        "src/profile.ts",
        "export interface Renamed {userWrong:number}",
    )])
    .unwrap();
    assert!(e.run(ticket(aliases[2]), &c).items.is_empty());
    let stale = ticket(starts[0]);
    rt.apply(&[save(
        "src/index.ts",
        "export { UserRecord as User } from './missing'",
    )])
    .unwrap();
    assert_eq!(e.run(stale, &c).status, Status::Stale);
    assert!(e.run(ticket(starts[0]), &c).items.is_empty());
}

#[test]
fn argument_diagnostics_require_one_live_import_and_plain_signature() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/User.vue";
    let body = "<script setup lang='ts'>\r\nimport { users as load } from '@/index';\r\n/*😀*/ load('ok', 'bad');\r\nload('ok', 1);\r\nfunction nested(load:any){load('ok','shadow')}\r\n{ const load=other; load('ok','block') }\r\nload('ok', unknown());\r\n// @ts-expect-error\r\nload('ok','ignored');\r\n</script>";
    let barrel = "export { listUser as users } from './api'";
    let api = "export function listUser(name:string, page:number):void {}";
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(12_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 1_000_000).unwrap();
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let save = |name: &str, text: &str| Change::Saved {
        uri: format!("{root}{name}"),
        text: text.into(),
    };
    rt.apply(&[
        save("User.vue", body),
        save(
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
        ),
        save("src/index.ts", barrel),
        save("src/api.ts", api),
        save(
            "src/other.ts",
            "export function users(name:string,page:boolean){}",
        ),
    ])
    .unwrap();
    let ticket = || {
        e.query(
            "arguments",
            Some(Document {
                uri: uri.into(),
                version: h.read("S", uri).unwrap().version,
            }),
            Action::Diagnostics(Scope::File),
            10,
        )
    };
    let c = Cancellation::default();
    let ask = || e.run(ticket(), &c);
    let page = ask();
    assert_eq!(page.status, Status::Partial);
    let [
        Entry::Diagnostic {
            rule,
            location,
            fix_ids,
            message,
            ..
        },
    ] = &page.items[..]
    else {
        panic!("expected one argument error {:?}", page.items)
    };
    assert_eq!(rule, "web.incompatible-argument");
    assert!(message.contains("number") && message.contains("string") && message.contains('2'));
    assert!(fix_ids.is_empty());
    let a = body.find("'bad'").unwrap();
    assert_eq!(location.range.start, position(body, a).unwrap());
    assert_eq!(location.range.end, position(body, a + 5).unwrap());
    let old = ticket();
    // Only the dependency changes. The previously valid second call now
    // fails while the first must lose its obsolete diagnostic.
    rt.apply(&[save(
        "src/api.ts",
        "export function listUser(name:string,page:string){}",
    )])
    .unwrap();
    let moved = ask();
    let [Entry::Diagnostic { rule, location, .. }] = &moved.items[..] else {
        panic!("expected relocated error {:?}", moved.items)
    };
    assert_eq!(rule, "web.incompatible-argument");
    assert_eq!(
        location.range.start,
        position(body, body.find("1);").unwrap()).unwrap()
    );
    for (index, def) in [
        (
            barrel,
            "export function listUser(name:string,page:number):void; export function listUser(name:string,page:any){}",
        ),
        (
            barrel,
            "export function listUser(name:string,page:string|number){}",
        ),
        ("export type {listUser as users} from './api'", api),
        ("export {listUser as users} from './missing'", api),
        (
            "export {listUser as users} from './api'; export {users} from './other'",
            api,
        ),
        ("export * from './index'", api),
    ] {
        rt.apply(&[save("src/index.ts", index), save("src/api.ts", def)])
            .unwrap();
        let result = ask();
        assert_eq!(result.status, Status::Partial);
        assert!(result.items.is_empty(), "{index} {def}: {:?}", result.items);
    }
    let conflict = body.replace("/*😀*/", "const load=other; /*😀*/");
    rt.apply(&[
        save("User.vue", &conflict),
        save("src/index.ts", barrel),
        save("src/api.ts", api),
    ])
    .unwrap();
    assert!(ask().items.is_empty());
    let two = body.replace("load('ok', 'bad')", "load(true, 'bad')");
    rt.apply(&[save("User.vue", &two)]).unwrap();
    let mut next = Some(e.query("project", None, Action::Diagnostics(Scope::Project), 1));
    let mut starts = Vec::new();
    while let Some(t) = next {
        let page = e.run(t, &c);
        assert_eq!(page.status, Status::Partial);
        let [Entry::Diagnostic { rule, location, .. }] = &page.items[..] else {
            panic!("unexpected page {:?}", page.items)
        };
        assert_eq!(rule, "web.incompatible-argument");
        starts.push(location.range.start);
        assert!(starts.len() <= 2);
        next = page.next;
    }
    assert_eq!(
        starts,
        ["true", "'bad'"].map(|word| position(&two, two.find(word).unwrap()).unwrap())
    );
    assert_eq!(e.run(old, &c).status, Status::Stale);
}

#[test]
fn handler_signature_and_argument_checks_follow_the_same_live_import() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/User.vue";
    let text = concat!(
        "<script setup lang='ts'>\r\n",
        "import {fetch as load} from './api'\r\n",
        "function update() { /*😀*/ return load('bad').then(render) }\r\n",
        "async function remove() { await load(false) }\r\n",
        "function good() { load(3) }\r\n",
        "function local(load:any) { load('shadow') }\r\n",
        "function after() { load('late'); var load = other }\r\n",
        "function loop() { load('loop'); for(var load of rows){} }\r\n",
        "function nested() { items.map(load=>load('nested')) }\r\n",
        "function dynamic() { load(value) }\r\n",
        "function ignored() {\r\n// @ts-ignore\r\nload('quiet') }\r\n",
        "</script>"
    );
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(12_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 1_000_000).unwrap();
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let save = |name: &str, text: &str| Change::Saved {
        uri: format!("{root}{name}"),
        text: text.into(),
    };
    rt.apply(&[
        save("User.vue", text),
        save("api.ts", "export {getUser as fetch} from './users'"),
        save(
            "users.ts",
            "export function getUser(id:number):Promise<User> {return request(id)}",
        ),
    ])
    .unwrap();
    let ticket = |action| {
        e.query(
            "same",
            Some(Document {
                uri: uri.into(),
                version: h.read("S", uri).unwrap().version,
            }),
            action,
            10,
        )
    };
    let c = Cancellation::default();
    let ask = |action| e.run(ticket(action), &c);
    let diagnostics = || ask(Action::Diagnostics(Scope::File));
    let at = |needle: &str| position(text, text.find(needle).unwrap()).unwrap();
    let hover = || ask(Action::Hover(at("load('bad'")));
    let help = || ask(Action::SignatureHelp(at("'bad'")));
    assert!(
        matches!(&hover().items[..],[Entry::Hover{signature,source,..}] if signature.contains("id:number")&&source.document.uri.ends_with("/users.ts"))
    );
    assert!(
        matches!(&help().items[..],[Entry::SignatureHelp{signatures,..}] if signatures[0].contains("id:number"))
    );
    let page = diagnostics();
    assert_eq!(page.status, Status::Partial);
    assert_eq!(page.items.len(), 2, "{:?}", page.items);
    for (entry, literal) in page.items.iter().zip(["'bad'", "false"]) {
        assert!(
            matches!(entry,Entry::Diagnostic{location,rule,..} if rule=="web.incompatible-argument" && location.range.start==at(literal))
        );
    }
    let old = ticket(Action::Diagnostics(Scope::File));
    let parses = web.parses();
    rt.apply(&[save(
        "users.ts",
        "export function getUser(id:string):Promise<User> {return request(id)}",
    )])
    .unwrap();
    assert_eq!(e.run(old, &c).status, Status::Stale);
    assert!(
        matches!(&hover().items[..],[Entry::Hover{signature,..}] if signature.contains("id:string"))
    );
    assert!(
        matches!(&help().items[..],[Entry::SignatureHelp{signatures,..}] if signatures[0].contains("id:string"))
    );
    assert!(
        matches!(&diagnostics().items[..],[Entry::Diagnostic{location:first,..},Entry::Diagnostic{location:second,..}] if first.range.start==at("false") && second.range.start==at("3)"))
    );
    assert_eq!(web.parses(), parses + 1);
    rt.apply(&[save("api.ts", "export {getUser as fetch} from './missing'")])
        .unwrap();
    assert!(hover().items.is_empty() && help().items.is_empty() && diagnostics().items.is_empty());
}

#[test]
fn project_diagnostics_page_and_repair() {
    let root = "file:///fixture/";
    let files = ["a.ts", "b.js", "c.vue"]
        .into_iter()
        .map(|name| {
            let text = if name == "c.vue" {
                "<script setup>const c=1;;</script>"
            } else {
                "const x=1;;"
            };
            (format!("{root}{name}"), Arc::from(text))
        })
        .collect();
    let p = create_provider(
        Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
        serde_json::json!({"rootUri":root}),
    );
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let e = Editor::new(&h, "S", &|| 1, Some(&p));
    let c = Cancellation::default();
    let mut next = Some(e.query("all", None, Action::Diagnostics(Scope::Project), 1));
    let mut seen = vec![];
    while let Some(ticket) = next {
        let page = e.run(ticket, &c);
        assert_eq!(page.status, Status::Partial);
        let [Entry::Diagnostic { id, location, .. }] = &page.items[..] else {
            panic!()
        };
        seen.push(location.document.uri.clone());
        let fix = e.run(
            e.query(
                "fix",
                Some(location.document.clone()),
                Action::CodeActions {
                    diagnostic_id: id.clone(),
                    range: location.range,
                },
                1,
            ),
            &c,
        );
        assert!(matches!(&fix.items[..], [Entry::CodeAction { .. }]));
        next = page.next;
        assert!(seen.len() <= 3);
    }
    assert_eq!(
        seen,
        ["a.ts", "b.js", "c.vue"].map(|n| format!("{root}{n}"))
    );
    let doc = Document {
        uri: seen[2].clone(),
        version: 1,
    };
    let affected = e.run(
        e.query(
            "changed",
            None,
            Action::Diagnostics(Scope::Affected(vec![doc.clone()])),
            2,
        ),
        &c,
    );
    assert!(
        matches!(&affected.items[..],[Entry::Diagnostic{location,..}] if location.document==doc)
    );
}

#[test]
fn syntax_error_in_sfc_keeps_original_position() {
    let text = "<template>hello</template>\r\n<script setup lang='ts'>\r\n/*😀*/ const broken = ;\r\n</script>";
    let d = run(text, Action::Diagnostics(Scope::File));
    assert!(d.items.iter().any(|entry|matches!(entry,Entry::Diagnostic{location,rule,fix_ids,..} if rule=="web.syntax"&&location.range.start.line==2&&location.range.start.character>=7&&fix_ids.is_empty())));
}

#[test]
fn old_project_fix_does_not_apply_after_save() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/a.ts";
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 2_000_000).unwrap();
    let save = |text: &str| {
        rt.apply(&[Change::Saved {
            uri: uri.into(),
            text: text.into(),
        }])
        .unwrap()
    };
    save("const x=1;;");
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let epoch = || h.revision();
    let e = Editor::new(&h, "S", &epoch, Some(&p));
    let c = Cancellation::default();
    let page = e.run(
        e.query("all", None, Action::Diagnostics(Scope::Project), 1),
        &c,
    );
    let [Entry::Diagnostic { id, location, .. }] = &page.items[..] else {
        panic!()
    };
    save("const y=2;;");
    assert_eq!(e.revalidate(&page, &c), Err(Status::Stale));
    let fix = e.run(
        e.query(
            "fix",
            Some(Document {
                uri: uri.into(),
                version: h.read("S", uri).unwrap().version,
            }),
            Action::CodeActions {
                diagnostic_id: id.clone(),
                range: location.range,
            },
            1,
        ),
        &c,
    );
    assert!(fix.items.is_empty());
    assert_eq!(web.parses(), 2);
}

#[test]
fn vue_member_completion_from_imported_type_or_factory() {
    for binding in [
        "const user: User = model",
        "const user = getUser()",
        "const user = dynamic()",
        "const user = fromApi()",
        "const user = ambiguous()",
        "const user = generic()",
    ] {
        let root = "file:///fixture/";
        let uri = "file:///fixture/Profile.vue";
        let text = format!(
            "<template>😀 {{{{ user.na }}}}</template>\r\n<script setup lang='ts'>\r\nimport {{User,getUser,fromApi,ambiguous,generic}} from './index';\r\n{binding};\r\nuser.na\r\n</script>"
        );
        let files=[("Profile.vue",text.as_str()),("index.ts","export {User,getUser} from './model';export {load as fromApi,ambiguous,generic} from './api/client'"),
        ("api/client.ts","import type {Person as ResultRow} from '../types'; import type {User} from '../collision'; export function load(): ResultRow {throw 1} export function ambiguous(): User {throw 1} export function generic<ResultRow>(): ResultRow {throw 1}"),
        ("types.ts","export {User as Person} from './model'"),
        ("collision.ts","export * from './model'; export * from './other'"),("model.ts","export interface User { name: string; native: boolean } export function getUser(): User { throw 1 }"),("other.ts","export interface User { nasty: number }")].into_iter().map(|(k,v)|(format!("{root}{k}"),v.into())).collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        for (offset, _) in text.match_indices("user.na") {
            let at = position(&text, offset + 7).unwrap();
            let first = e.run(
                e.query(
                    "mem",
                    Some(Document {
                        uri: uri.into(),
                        version: 1,
                    }),
                    Action::Completion {
                        position: at,
                        trigger: None,
                    },
                    1,
                ),
                &Cancellation::default(),
            );
            if binding.contains("dynamic")
                || binding.contains("ambiguous")
                || binding.contains("generic")
            {
                assert_eq!(first.status, Status::Partial);
                assert!(first.items.is_empty());
                continue;
            }
            assert!(
                matches!(&first.items[..],[Entry::Completion{label,type_name:Some(t),replace,..}] if label=="name"&&t=="string"&&replace.expected=="na"&&replace.range.end==at),
                "{binding}"
            );
            let second = e.run(first.next.unwrap(), &Cancellation::default());
            assert!(matches!(&second.items[..],[Entry::Completion{label,..}] if label=="native"));
            assert!(second.next.is_none());
        }
    }
}

#[test]
fn member_trigger_after_dot() {
    let text = "<script setup lang='ts'>\r\ninterface User { name:string }\r\nconst user:User=model;\r\nuser.\r\n</script>";
    let page = run(
        text,
        Action::Completion {
            position: Position {
                line: 3,
                character: 5,
            },
            trigger: Some('.'),
        },
    );
    assert!(
        matches!(&page.items[..],[Entry::Completion{label,replace,..}] if label=="name"&&replace.expected.is_empty())
    );
}

#[test]
fn project_format_preserves_multiline_literals_and_uses_nearest_data_config() {
    let root = "file:///fixture/";
    let format = |text: &str, config: &str| {
        let path = if text.starts_with("<template>") {
            "src/test.vue"
        } else {
            "src/test.ts"
        };
        let uri = format!("{root}{path}");
        let files = [
            (path, text),
            (".prettierrc.json", r#"{"tabWidth":2}"#),
            ("src/.prettierrc", config),
        ]
        .into_iter()
        .map(|(k, v)| (format!("{root}{k}"), v.into()))
        .collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        e.run(
            e.query(
                "fmt",
                Some(Document { uri, version: 1 }),
                Action::Format {
                    selection: None,
                    newline: "\r\n".into(),
                    style: "default".into(),
                },
                1,
            ),
            &Cancellation::default(),
        )
    };
    let cfg = r#"{"printWidth":80,"trailingComma":"all","endOfLine":"lf"}"#;
    let line = include_str!("fixtures/ruoyi/src/views/system/user/index.vue")
        .lines()
        .find(|line| line.starts_with("import { changeUserStatus"))
        .unwrap();
    let compact = r#"{"bracketSpacing":false}"#;
    let spaced = r#"{"bracketSpacing":true}"#;
    let source = format!(
        "<template>😀 {{{{ x }}}}</template>\r\n<script setup lang='ts'>\r\n{line}\r\nconst {{ queryParams, form }} = toRefs(data)\r\nconst opts = {{ params: {{ queryParams }} }}\r\nexport {{ form }}\r\n</script>"
    );
    let expected = source
        .replace("{ ", "{")
        .replace(" }", "}")
        .replace("{{x}}", "{{ x }}");
    for (input, config, want) in [(&source, compact, &expected), (&expected, spaced, &source)] {
        let page = format(input, config);
        let [Entry::Format { edits, .. }] = &page.items[..] else {
            panic!("missing bracket spacing {:?}", page.status)
        };
        let output = apply_edits(input, edits).unwrap();
        assert_eq!(&output, want);
        assert!(format(&output, config).items.is_empty());
    }
    for untouched in [
        "const literal = '{ x }'; const empty = {}; function run() { return literal }",
        "const meta = { /* keep */ x };",
        "const message = `{ x }`;",
        "const config = {\r\n  x\r\n};",
    ] {
        assert!(format(untouched, compact).items.is_empty(), "{untouched}");
    }
    let trailing = "const obj = { item,};";
    for (config, want) in [
        ("{}", "const obj = { item, };"),
        (compact, "const obj = {item,};"),
    ] {
        let page = format(trailing, config);
        let [Entry::Format { edits, .. }] = &page.items[..] else {
            panic!("missing trailing delimiter adjustment")
        };
        assert_eq!(apply_edits(trailing, edits).unwrap(), want);
        assert!(format(want, config).items.is_empty());
    }
    // The program and a standalone top-level block both see the CRLF.
    let block = "init();\r\n  {\r\nconsume();\r\n}";
    let tabs = r#"{"useTabs":true,"endOfLine":"lf"}"#;
    let page = format(block, tabs);
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!("missing bare block edits: {:?}", page.status)
    };
    let fixed = apply_edits(block, edits).unwrap();
    assert_eq!(fixed, "init();\n{\n\tconsume();\n}");
    assert!(format(&fixed, tabs).items.is_empty());
    let tight = "import {one, two} from 'pkg';";
    let boundary = r#"{"bracketSpacing":true,"printWidth":29,"endOfLine":"lf"}"#;
    let page = format(tight, boundary);
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!("missing import wrap")
    };
    let output = apply_edits(tight, edits).unwrap();
    assert_eq!(output, "import {\n  one,\n  two\n} from 'pkg';");
    assert!(format(&output, boundary).items.is_empty());
    assert!(format(&source, "{}").items.is_empty());
    for list in [
        line,
        "import { useLayout, type ComponentProperties as Props, type LongEventName, useOtherHook } from 'ui';",
    ] {
        let src =
            format!("<template>😀</template>\r\n<script setup lang='ts'>\r\n{list}\r\n</script>");
        let result = format(&src, cfg);
        let [Entry::Format { edits, .. }] = &result.items[..] else {
            panic!("missing import wrap {list} {:?}", result.status)
        };
        let fixed = apply_edits(&src, edits).unwrap();
        let (head, tail) = list.split_once("{ ").unwrap();
        let (names, end) = tail.split_once(" }").unwrap();
        let expected = format!("{head}{{\n  {},\n}}{end}", names.replace(", ", ",\n  "));
        assert!(fixed.contains(&expected), "{fixed}");
        assert!(format(&fixed, cfg).items.is_empty());
    }
    for list in [
        "import { Short, Names } from 'ui';",
        "import { type First, /* keep */ SecondVeryLongComponentName, ThirdName } from 'ui';",
        "import { 'quoted,name' as LongName, YetAnotherLongComponentName, Other } from 'ui';",
    ] {
        assert!(format(list, cfg).items.is_empty());
    }
    let wide = "const output = resolveUser(firstName, lastName, emailAddress);";
    let narrow = r#"{"printWidth":40,"tabWidth":2,"endOfLine":"lf","trailingComma":"all"}"#;
    let page = format(wide, narrow);
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!("missing wrap")
    };
    let wrapped = apply_edits(wide, edits).unwrap();
    assert_eq!(
        wrapped,
        "const output = resolveUser(\n  firstName,\n  lastName,\n  emailAddress,\n);"
    );
    assert!(format(&wrapped, narrow).items.is_empty());
    let nested = "function demo() {\nresolveUser(firstName,lastName,emailAddress);\n}";
    let page = format(nested, narrow);
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!()
    };
    let fixed = apply_edits(nested, edits).unwrap();
    assert_eq!(
        fixed,
        "function demo() {\n  resolveUser(\n    firstName,\n    lastName,\n    emailAddress,\n  );\n}"
    );
    assert!(format(&fixed, narrow).items.is_empty());
    assert!(format(wide, r#"{"printWidth":80}"#).items.is_empty());
    assert!(
        format(
            "const t = 'user(firstName, lastName, emailAddress)';",
            narrow
        )
        .items
        .is_empty()
    );
    assert!(
        format(
            "resolveUser(firstName, /* preserve */ lastName, emailAddress);",
            narrow
        )
        .items
        .is_empty()
    );
    let text = "function demo(){\r\nconst name= 'hello';\r\nconst body=\x60a\r\nb\x60;\r\n}";
    let cfg = r#"{"tabWidth":4,"singleQuote":false}"#;
    let page = format(text, cfg);
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!()
    };
    let fixed = apply_edits(text, edits).unwrap();
    assert_eq!(
        fixed,
        "function demo() {\r\n    const name = \"hello\";\r\n    const body = \x60a\r\nb\x60;\r\n}"
    );
    assert!(format(&fixed, cfg).items.is_empty());
    assert!(format(text, r#"{"tabWidth":-2}"#).items.is_empty());
}

#[test]
fn aaw_style_safe_statement_boundaries() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/demo.ts";
    let text = "const f=x=>x\r\nconst obj={\r\nname:'ok'\r\n}\r\n";
    let files=[("demo.ts",text),(".prettierrc.json",r#"{"semi":true,"singleQuote":false,"trailingComma":"all","printWidth":80,"tabWidth":2,"arrowParens":"always","endOfLine":"lf"}"#)].into_iter().map(|(k,v)|(format!("{root}{k}"),v.into())).collect();
    let p = create_provider(
        Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
        serde_json::json!({"rootUri":root}),
    );
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let e = Editor::new(&h, "S", &|| 1, Some(&p));
    let page = e.run(
        e.query(
            "fmt",
            Some(Document {
                uri: uri.into(),
                version: 1,
            }),
            Action::Format {
                selection: None,
                newline: "\r\n".into(),
                style: "default".into(),
            },
            1,
        ),
        &Cancellation::default(),
    );
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!()
    };
    assert_eq!(
        apply_edits(text, edits).unwrap(),
        "const f = (x) => x;\nconst obj = {\n  name: \"ok\",\n};\n"
    );
}

#[test]
fn workspace_interface_completion_tracks_package_exports() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/src/app.ts";
    let text = "import type {User} from '@app/ui'; const user:User=data;user.na";
    for (manifest, extra, found) in [
        (
            r#"{"name":"@app/ui","exports":{".":{"types":"./api.ts"}}}"#,
            false,
            true,
        ),
        (
            r#"{"name":"@app/ui","exports":{"./private":"./api.ts"},"types":"api.ts"}"#,
            false,
            false,
        ),
        (r#"{"name":"@app/ui","types":"api.ts"}"#, true, false),
        (
            r#"{"name":"@app/ui","types":"../private/api.ts"}"#,
            false,
            false,
        ),
    ] {
        let files = [
            ("src/app.ts", text),
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            ("packages/ui/package.json", manifest),
            ("packages/ui/api.ts", "export {User} from './user'"),
            ("packages/ui/user.ts", "export interface User {name:string}"),
            (
                "packages/private/api.ts",
                "export interface User {nasty:number}",
            ),
            (
                "packages/other/package.json",
                if extra {
                    r#"{"name":"@app/ui","types":"missing.ts"}"#
                } else {
                    "{}"
                },
            ),
        ]
        .into_iter()
        .map(|(path, s)| (format!("{root}{path}"), s.into()))
        .collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        let page = e.run(
            e.query(
                "package",
                Some(Document {
                    uri: uri.into(),
                    version: 1,
                }),
                Action::Completion {
                    position: position(text, text.len()).unwrap(),
                    trigger: None,
                },
                10,
            ),
            &Cancellation::default(),
        );
        assert_eq!(page.status, Status::Partial);
        if found {
            assert!(matches!(&page.items[..],[Entry::Completion{label,..}] if label=="name"));
        } else {
            assert!(page.items.is_empty());
        }
    }
}

#[test]
fn vue_loop_and_slot_shadow_only_their_subtree() {
    let text = concat!(
        "<template>😀 {{ user.na }}\r\n",
        "<el-option v-for=\"dict in options\" :label=\"user.na\" />",
        "<section v-for=\"(user, i) in rows\"><b>{{ user.na }}</b></section>",
        "<template #default=\"user\"><span :title=\"user.na\" /></template>",
        "<template v-slot:row=\"{user}\">{{ user.na }}</template>",
        "<template #default=\"{ node, data }\"><b :title=\"user.na\"/></template>",
        "<template #default=\"{ node: user, data }\">{{ user.na }}</template>",
        "<template #default=\"{ user: item }\">{{ user.na }}</template>",
        "<template #default=\"{ node: { user } }\">{{ user.na }}</template>",
        "<template #default=\"{ node, ...rest }\">{{ user.na }}</template>",
        "<template #default=\"{ data = other }\">{{ user.na }}</template>",
        "<section v-for=\"user in rows\"><template #default=\"{ node, data }\">{{ user.na }}</template></section>",
        "<!-- {{ user.na }} --><p v-pre>{{ user.na }}</p>",
        "<img alt=ok><template #default><b v-if=\"n > 1\">{{ user.na }}</b></template></template>\r\n",
        "<script setup lang='ts'>interface User {name:string}\r\nconst user:User=model;</script>"
    );
    let ask = session(text);
    let mut actual = Vec::new();
    for (start, _) in text.match_indices("user.na") {
        let at = position(text, start + 7).unwrap();
        let page = ask(Action::Completion {
            position: at,
            trigger: None,
        });
        assert_eq!(page.status, Status::Partial);
        if !page.items.is_empty() {
            assert!(
                matches!(&page.items[..],[Entry::Completion{label,replace,..}] if label=="name"&&replace.expected=="na"&&replace.range.end==at)
            );
        }
        actual.push(!page.items.is_empty());
    }
    assert_eq!(
        actual,
        [
            true, true, false, false, false, true, false, true, false, false, false, false, false,
            false, true
        ]
    );
}

#[test]
fn vue_loop_collection_uses_the_enclosing_scope() {
    let text = concat!(
        "<template>😀 <section v-for=\"(column, index) in info.co \"></section>\r\n",
        "<div v-for=\"info of info.co\">{{ info.co }}</div>",
        "<div v-for=\"info in rows\"><i v-for=\"child in info.co\"/></div>",
        "<template #default=\"{ info }\"><i v-for=\"child in info.co\"/></template>",
        "<i v-for=\"column in info.co\" v-pre/>",
        "<i v-for=\"row in info.co()\"/><i v-for=\"row in info.co\"/>",
        "</template><script setup lang='ts'>interface Info {columns:string[]}\r\nconst info:Info=model;</script>"
    );
    let ask = session(text);
    let mut found = Vec::new();
    for (start, token) in text.match_indices("info.co") {
        let at = position(text, start + token.len()).unwrap();
        let page = ask(Action::Completion {
            position: at,
            trigger: None,
        });
        assert_eq!(page.status, Status::Partial);
        if !page.items.is_empty() {
            assert!(
                matches!(&page.items[..],[Entry::Completion{label,replace,..}] if label=="columns" && replace.expected=="co" && replace.range.end==at)
            );
        }
        found.push(!page.items.is_empty());
    }
    assert_eq!(found, [true, true, false, false, false, false, false, true]);
}

#[test]
fn explicit_generic_return_uses_call_site_package_and_parameter_index() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/Page.vue";
    for (args, hit) in [
        ("<Other,Person>", true),
        ("<Person,Other>", false),
        ("<Person>", false),
        ("<Other,Missing>", false),
        ("", false),
        ("<Other,Person | Other>", false),
    ] {
        let text = format!(
            "<template>😀 {{{{ user.na }}}}</template>\r\n<script setup lang='ts'>import type {{User as Person}} from '@app/ui';import {{load}} from './index'; interface Other {{id:number}} const user=load{args}();</script>"
        );
        let files = [
            ("Page.vue", text.as_str()),
            ("index.ts", "export {create as load} from './factory'"),
            (
                "factory.ts",
                "interface Person {nasty:string} export function create<K,V>(): V {throw 1}",
            ),
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            (
                "packages/ui/package.json",
                r#"{"name":"@app/ui","types":"./api.ts"}"#,
            ),
            ("packages/ui/api.ts", "export interface User {name:string}"),
        ]
        .into_iter()
        .map(|(k, v)| (format!("{root}{k}"), v.into()))
        .collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        let at = position(&text, text.find("user.na").unwrap() + 7).unwrap();
        let page = e.run(
            e.query(
                "generic",
                Some(Document {
                    uri: uri.into(),
                    version: 1,
                }),
                Action::Completion {
                    position: at,
                    trigger: None,
                },
                10,
            ),
            &Cancellation::default(),
        );
        assert_eq!(page.status, Status::Partial);
        if hit {
            assert!(
                matches!(&page.items[..],[Entry::Completion{label,replace,..}] if label=="name"&&replace.range.end==at),
                "{args}"
            );
        } else {
            assert!(page.items.is_empty(), "{args}");
        }
    }
}

#[test]
fn typed_returns_follow_the_nearest_function_and_literal_span() {
    let text = concat!(
        "<template>😀</template>\r\n<script setup lang='ts'>\r\n",
        "function getUserId(): number { if (ready) { return '😀' } return 1 }\r\n",
        "const isAdmin = ():boolean => 42;\r\n",
        "class User { name():string { return false } }\r\n",
        "function outer():number { function local() {return 'ok'} return local() }\r\n",
        "const ok = ():number|string => 'valid';\r\n",
        "function quiet():number {\r\n// @ts-ignore\r\nreturn 'ignored' }\r\n",
        "function unknown():any { return 0 }\r\n",
        "function valid():boolean {return true}\r\n",
        "function asserted():number { return 'string' as any }\r\n",
        "</script>"
    );
    let page = run(text, Action::Diagnostics(Scope::File));
    assert_eq!(page.status, Status::Partial);
    assert_eq!(page.items.len(), 3, "{:?}", page.items);
    for (item, bad) in page.items.iter().zip(["'😀'", "42", "false"]) {
        let Entry::Diagnostic {
            rule,
            location,
            fix_ids,
            severity,
            ..
        } = item
        else {
            panic!()
        };
        assert_eq!(rule, "web.incompatible-return");
        assert!(matches!(severity, Severity::Error));
        assert!(fix_ids.is_empty());
        let at = text.find(bad).unwrap();
        assert_eq!(location.range.start, position(text, at).unwrap());
        assert_eq!(location.range.end, position(text, at + bad.len()).unwrap());
    }
    for source in [
        text.replace("lang='ts'", ""),
        text.replace("lang='ts'>", "lang='ts'>\r\n// @ts-nocheck"),
    ] {
        assert!(
            !run(&source, Action::Diagnostics(Scope::File))
                .items
                .iter()
                .any(|e| matches!(e,Entry::Diagnostic{rule,..} if rule=="web.incompatible-return"))
        );
    }
}

#[test]
fn vue_primitive_type_errors_are_anchored_to_initializers() {
    let text = concat!(
        "<template>😀</template>\r\n<script setup lang='ts'>\r\n",
        "const a:number='😀', b:boolean=1, c:string=false;\r\n",
        "const d:number=1, e:number|string='ok', f:string=unknown(), g:any=true;\r\n",
        "// @ts-expect-error intentional\r\nconst h:number='ignored';\r\n</script>"
    );
    let page = run(text, Action::Diagnostics(Scope::File));
    assert_eq!(page.status, Status::Partial);
    assert_eq!(page.items.len(), 3);
    for (item, bad) in page.items.iter().zip(["'😀'", "1", "false"]) {
        let at = text.find(bad).unwrap();
        let Entry::Diagnostic {
            rule,
            location,
            fix_ids,
            severity,
            ..
        } = item
        else {
            panic!()
        };
        assert_eq!(rule, "web.incompatible-initializer");
        assert!(matches!(severity, Severity::Error));
        assert_eq!(location.range.start, position(text, at).unwrap());
        assert_eq!(location.range.end, position(text, at + bad.len()).unwrap());
        assert!(fix_ids.is_empty());
    }
    let quoted = "<script lang = 'ts'>const s='@ts-nocheck';const a:string=1;</script>";
    assert_eq!(run(quoted, Action::Diagnostics(Scope::File)).items.len(), 1);
    for js in [
        "<script setup>const n:number='bad';</script>",
        "<script lang='ts'>// @ts-nocheck\nconst n:number='bad';</script>",
    ] {
        assert!(run(js, Action::Diagnostics(Scope::File)).items.is_empty());
    }
}

#[test]
fn vue_template_unwraps_only_verified_workspace_refs() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/App.vue";
    for (imports, pattern, package, expected) in [
        (
            "import {reactive as make,toRefs as refs} from 'vue';",
            "queryParams:q",
            true,
            true,
        ),
        (
            "import {reactive as make,toRefs as refs} from 'vue';",
            "queryParams:q",
            false,
            false,
        ),
        (
            "import {reactive as make,toRefs as refs} from 'vue';",
            "queryParams:q = fallback",
            true,
            false,
        ),
        (
            "import {reactive as make,toRefs as refs} from 'vue';function refs(x:any){return x}",
            "queryParams:q",
            true,
            false,
        ),
        (
            "import type {reactive as make,toRefs as refs} from 'vue';",
            "queryParams:q",
            true,
            false,
        ),
        (
            "import {reactive as make,toRefs as refs} from 'vue';</script><script setup lang='ts'>",
            "queryParams:q",
            true,
            false,
        ),
        ("", "queryParams:q", true, false),
    ] {
        let text = format!(
            "<template>😀 <input v-model=\"q.us\"/></template>\r\n<script setup lang='ts'>{imports} interface UserQuery {{userName:string}} interface State {{queryParams:UserQuery}} const data=make<State>(initial);const {{{pattern}}}=refs(data);q.us</script>"
        );
        let files=[("App.vue",text.as_str()),("package.json",r#"{"workspaces":["packages/*"]}"#),
        ("packages/v/package.json",if package{r#"{"name":"vue","types":"./index.d.ts"}"#}else{"{}"}),
        ("packages/v/index.d.ts","export declare function reactive<T>(value:T):T;export declare function toRefs<T>(value:T):ToRefs<T>;")].into_iter().map(|(k,v)|(format!("{root}{k}"),v.into())).collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        for (offset, _) in text.match_indices("q.us") {
            let at = position(&text, offset + 4).unwrap();
            let page = e.run(
                e.query(
                    "refs",
                    Some(Document {
                        uri: uri.into(),
                        version: 1,
                    }),
                    Action::Completion {
                        position: at,
                        trigger: None,
                    },
                    10,
                ),
                &Cancellation::default(),
            );
            assert_eq!(page.status, Status::Partial);
            if expected && at.line == 0 {
                assert!(
                    matches!(&page.items[..],[Entry::Completion{label,replace,..}] if label=="userName"&&replace.range.end==at)
                );
            } else {
                assert!(page.items.is_empty());
            }
        }
    }
}

#[test]
fn vue_auto_import_proof_is_snapshot_local() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/App.vue";
    let meta = "file:///fixture/auto-imports.d.ts";
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(8_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 1_000_000).unwrap();
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let src = "<template>😀 {{ q.us }}</template>\r\n<script setup lang='ts'>interface Query {userName:string} interface State {q:Query} const data=make<State>(initial);const {q}=refs(data);</script>";
    let proof = "export {}\ndeclare global {\nconst make: typeof import('vue')['reactive']\nconst refs: typeof import('vue')['toRefs']\n}";
    let save = |uri: &str, text: &str| Change::Saved {
        uri: uri.into(),
        text: text.into(),
    };
    rt.apply(&[save(uri,src),save("file:///fixture/package.json",r#"{"workspaces":["packages/*"]}"#),save("file:///fixture/packages/v/package.json",r#"{"name":"vue","types":"index.d.ts"}"#),save("file:///fixture/packages/v/index.d.ts","export declare function reactive<T>(value:T):T;export declare function toRefs<T>(value:T):ToRefs<T>;")]).unwrap();
    let ticket = || {
        e.query(
            "auto",
            Some(Document {
                uri: uri.into(),
                version: h.read("S", uri).unwrap().version,
            }),
            Action::Completion {
                position: position(src, src.find("q.us").unwrap() + 4).unwrap(),
                trigger: None,
            },
            10,
        )
    };
    let c = Cancellation::default();
    let ask = || e.run(ticket(), &c);
    assert!(ask().items.is_empty());
    rt.apply(&[save(meta, proof)]).unwrap();
    assert!(matches!(&ask().items[..],[Entry::Completion{label,..}] if label=="userName"));
    // Resolve the state field in the declaring module, preserving its alias.
    let external = src.replace(
        "interface Query {userName:string}",
        "import type {Filters as Query} from './api';",
    );
    let barrel = "file:///fixture/api.ts";
    rt.apply(&[
        save(uri, &external),
        save(barrel, "export {Search as Filters} from './query'"),
        save(
            "file:///fixture/query.ts",
            "export interface Search {userId:number}",
        ),
        save(
            "file:///fixture/other.ts",
            "export interface Filters {userWrong:boolean}",
        ),
    ])
    .unwrap();
    assert!(
        matches!(&ask().items[..],[Entry::Completion{label,type_name:Some(ty),..}] if label=="userId"&&ty=="number")
    );
    let stale = ticket();
    rt.apply(&[
        save(barrel, "export * from './left';export * from './other'"),
        save(
            "file:///fixture/left.ts",
            "export interface Filters {userId:number}",
        ),
    ])
    .unwrap();
    assert_eq!(e.run(stale, &c).status, Status::Stale);
    assert!(ask().items.is_empty());
    rt.apply(&[save(barrel, "export {Search as Filters} from './missing'")])
        .unwrap();
    assert!(ask().items.is_empty());
    let imported = src.replace(
        "interface State {q:Query}",
        "import type {Form as State} from './api';",
    );
    let model = "file:///fixture/models/state.ts";
    rt.apply(&[
        save(uri, &imported),
        save(barrel, "export {Data as Form} from './models/state'"),
        save(
            model,
            "import type {Search as Query} from './filters'; export interface Data {q:Query}",
        ),
        save(
            "file:///fixture/models/filters.ts",
            "export interface Search {userExternal:boolean}",
        ),
    ])
    .unwrap();
    assert!(
        matches!(&ask().items[..],[Entry::Completion{label,type_name:Some(ty),..}] if label=="userExternal"&&ty=="boolean")
    );
    let old_state = ticket();
    for bad in [
        "export interface Data {q:Query}",
        "import type {Search as Query} from './filters'; export interface Data<Query> {q:Query}",
        "import type {Search as Query} from './filters'; export interface Other {q:Query}",
    ] {
        rt.apply(&[save(model, bad)]).unwrap();
        assert!(ask().items.is_empty());
    }
    assert_eq!(e.run(old_state, &c).status, Status::Stale);
    rt.apply(&[save(uri, src)]).unwrap();
    let old = ticket();
    rt.apply(&[Change::Deleted { uri: meta.into() }]).unwrap();
    assert_eq!(e.run(old, &c).status, Status::Stale);
    assert!(ask().items.is_empty());
    for bad in [
        proof.replace("'vue'", "'unknown'"),
        format!("/*{proof}*/"),
        proof.replace("declare global", "declare namespace Fake"),
        proof.replace(
            "const refs",
            "const refs: typeof import('vue')['reactive'];\nconst refs",
        ),
    ] {
        rt.apply(&[save(meta, &bad)]).unwrap();
        assert!(ask().items.is_empty());
    }
    for local in ["function refs(a:any){return a}", "</script><script setup>"] {
        rt.apply(&[
            save(meta, proof),
            save(
                uri,
                &src.replace("interface Query", &format!("{local} interface Query")),
            ),
        ])
        .unwrap();
        assert!(ask().items.is_empty());
    }
}

#[test]
fn vue_member_and_argument_checks_use_the_same_most_specific_mapping() {
    let root = "file:///fixture/";
    let body = "<template>😀 {{ user.na }}</template>\r\n<script setup lang='ts'>\r\nimport {User, load} from '@/api/users';\r\nconst user:User=model;\r\nload('bad');\r\n</script>";
    for (key, target, found) in [
        ("@/api/*", "services/*", true),
        ("@/api/users", "services/users", true),
        ("@/api/*", "missing/*", false),
        ("@/api/users", "missing/users", false),
    ] {
        let cfg =
            serde_json::json!({"compilerOptions":{"paths":{"@/*":["legacy/*"],(key):[target]}}})
                .to_string();
        let files = [
            ("app/tsconfig.json", cfg.as_str()),
            ("app/Profile.vue", body),
            (
                "app/legacy/api/users.ts",
                "export interface User { nasty:boolean } export function load(n:string):void{}",
            ),
            (
                "app/services/users.ts",
                "export interface User { name:string } export function load(n:number):void{}",
            ),
        ]
        .into_iter()
        .map(|(k, v)| (format!("{root}{k}"), v.into()))
        .collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 4_000_000, 7, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        let ask = |action| {
            e.run(
                e.query(
                    "map",
                    Some(Document {
                        uri: format!("{root}app/Profile.vue"),
                        version: 1,
                    }),
                    action,
                    10,
                ),
                &Cancellation::default(),
            )
        };
        let at = position(body, body.find("user.na").unwrap() + 7).unwrap();
        let completion = ask(Action::Completion {
            position: at,
            trigger: None,
        });
        let diagnostics = ask(Action::Diagnostics(Scope::File));
        assert_eq!(diagnostics.status, Status::Partial);
        if found {
            assert!(
                matches!(&completion.items[..],[Entry::Completion{label,replace,..}] if label=="name"&&replace.range.end==at),
                "{key}: {:?}",
                completion.items
            );
            assert!(
                matches!(&diagnostics.items[..],[Entry::Diagnostic{rule,location,..}] if rule=="web.incompatible-argument"&&location.range.start==position(body,body.find("'bad'").unwrap()).unwrap())
            );
        } else {
            assert_eq!(completion.status, Status::Partial);
            assert!(completion.items.is_empty() && diagnostics.items.is_empty());
        }
    }
}

#[test]
fn vue_quickfix_belongs_to_the_diagnosed_session_and_generation() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/Fix.vue";
    let doc = Document {
        uri: uri.into(),
        version: 2,
    };
    let a =
        "<template>;;</template>\r\n<script setup>\r\n/* ;; */ const a='😀;;';; // ;;\r\n</script>";
    let b = a.replace("const a", "const b");
    let host = Arc::new(MemoryHost::new(
        root,
        4_000_000,
        7,
        [(uri.into(), a.into())].into(),
    ));
    let p = create_provider(host, serde_json::json!({"rootUri":root}));
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    h.apply(
        &[("A", a), ("B", b.as_str())].map(|(session, text)| Change::Edit {
            session: session.into(),
            document: doc.clone(),
            text: text.into(),
        }),
    )
    .unwrap();
    let c = Cancellation::default();
    let query = |session: &str, generation: u64, action: Action| {
        let epoch = || generation;
        let e = Editor::new(&h, session, &epoch, Some(&p));
        e.run(e.query("request", Some(doc.clone()), action, 20), &c)
    };
    let page = query("A", 1, Action::Diagnostics(Scope::File));
    let [Entry::Diagnostic { id, location, .. }] = &page.items[..] else {
        panic!("expected only the extra semicolon: {:?}", page.status)
    };
    let fix = || Action::CodeActions {
        diagnostic_id: id.clone(),
        range: location.range,
    };
    let own = query("A", 1, fix());
    let [Entry::CodeAction { edits, .. }] = &own.items[..] else {
        panic!("missing own repair")
    };
    assert_eq!(apply_edits(a, edits).unwrap(), a.replace("';; //", "'; //"));
    assert!(
        query("B", 1, fix()).items.is_empty(),
        "another session accepted A's fix"
    );
    assert!(
        query("A", 2, fix()).items.is_empty(),
        "new generation accepted an old fix"
    );
}

#[test]
fn vue_format_aligns_standalone_braces_once_without_touching_literal_lines() {
    let text = concat!(
        "<template>😀 {{ value }}</template>\r\n<script setup lang='ts'>\r\n",
        "function show()\r\n    {\r\n{\r\n",
        "const value = `😀\r\n{ keep }\r\n`;\r\n",
        "/* {\r\n} keep */\r\nreturn value;\r\n}\r\n}\r\n",
        "</script>\r\n<style>.x { color: red }</style>"
    );
    let expected = text
        .replace("    {\r\n{\r\nconst", "{\r\n  {\r\n    const")
        .replace("/* {", "    /* {")
        .replace("return value;\r\n}", "    return value;\r\n  }");
    let format = |src: &str, selection| {
        run(
            src,
            Action::Format {
                selection,
                newline: "\r\n".into(),
                style: "default".into(),
            },
        )
    };
    let page = format(text, None);
    assert_eq!(page.status, Status::Partial);
    let [Entry::Format { edits, .. }] = &page.items[..] else {
        panic!("missing edits")
    };
    let output = apply_edits(text, edits).unwrap();
    assert_eq!(output, expected);
    assert!(format(&output, None).items.is_empty());
    let start = position(text, text.find("\r\n{\r\nconst").unwrap() + 2).unwrap();
    let end = position(text, text.find("const value").unwrap()).unwrap();
    let selected = format(text, Some(Range { start, end }));
    let [Entry::Format { edits, .. }] = &selected.items[..] else {
        panic!("missing selected edits")
    };
    assert_eq!(
        apply_edits(text, edits).unwrap(),
        text.replace("\r\n{\r\nconst", "\r\n  {\r\nconst")
    );
}

#[test]
fn vue_runtime_calls_distinguish_type_modifiers_from_exported_names() {
    let root = "file:///fixture/";
    let uri = "file:///fixture/User.vue";
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(12_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 1_000_000).unwrap();
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 1_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let save = |name: &str, text: &str| Change::Saved {
        uri: format!("{root}{name}"),
        text: text.into(),
    };
    rt.apply(&[
        save(
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
        ),
        save("src/api.ts", "export interface User { name:string } export function listUser(id:number):User { throw 0 }"),
        save("other.ts", "export function load(id:string):void {}"),
    ])
    .unwrap();
    let value = "export {listUser as users} from './api'";
    let named = "import {users as load}";
    for (import, barrel, allowed) in [
        (named, value, true),
        (
            "import load",
            "export {listUser as default} from './api'",
            true,
        ),
        (
            "import /* only */ type load",
            "export {listUser as default} from './api'",
            false,
        ),
        (
            "import {users as load}",
            "export {type /* only */ listUser as users} from './api'",
            false,
        ),
        ("import type\r\n{users as load}", value, false),
        ("import {type/* only */ users as load}", value, false),
        (
            named,
            "export /* only */ type {listUser as users} from './api'",
            false,
        ),
        (
            "import {type as load}",
            "export {listUser as type} from './api'",
            true,
        ),
    ] {
        let text = format!(
            "<script setup lang='ts'>\r\n{import} from '@/index';\r\n/*😀*/ load('bad');\r\nconst user = load(1);\r\nuser.na;\r\n</script>"
        );
        rt.apply(&[save("User.vue", &text), save("src/index.ts", barrel)])
            .unwrap();
        let ask = |action| {
            e.run(
                e.query(
                    "q",
                    Some(Document {
                        uri: uri.into(),
                        version: h.read("S", uri).unwrap().version,
                    }),
                    action,
                    10,
                ),
                &Cancellation::default(),
            )
        };
        let pos = |s: &str| position(&text, text.find(s).unwrap()).unwrap();
        let hover = ask(Action::Hover(pos("load(")));
        let help = ask(Action::SignatureHelp(pos("'bad'")));
        let diagnostics = ask(Action::Diagnostics(Scope::File));
        let completion = ask(Action::Completion {
            position: pos(";\r\n</script>"),
            trigger: None,
        });
        let imported = ask(Action::Completion {
            position: pos("ad('bad'"),
            trigger: None,
        });
        for page in [&hover, &help, &diagnostics, &completion, &imported] {
            assert_eq!(page.status, Status::Partial);
            assert_eq!(
                page.items.len(),
                usize::from(allowed),
                "{import} / {barrel}: {:?}",
                page.items
            );
        }
        if allowed {
            assert!(
                matches!(&imported.items[0],Entry::Completion{label,replace,..} if label=="load" && replace.range.start.character==7 && replace.expected=="load")
            );
            assert!(
                matches!(&completion.items[0],Entry::Completion{label,replace,..} if label=="name" && replace.expected=="na")
            );
            assert!(
                matches!(&hover.items[0],Entry::Hover{declaration,source,..} if declaration.start.character==7 && source.document.uri.ends_with("/src/api.ts"))
            );
            assert!(
                matches!(&help.items[0],Entry::SignatureHelp{active_parameter:Some(0),signatures,..} if signatures[0].contains("id:number"))
            );
            assert!(
                matches!(&diagnostics.items[0],Entry::Diagnostic{rule,location,..} if rule=="web.incompatible-argument" && location.range.start==pos("'bad'"))
            );
        }
    }
}

#[test]
fn imported_callee_follows_local_pages_and_rechecks_the_barrel() {
    let root = "file:///fixture/";
    let body = "import {fetchRow as load} from './index';\nfunction loadA(){}\nfunction loadB(){}\nfunction run(){load(1)}";
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(12_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 1_000_000).unwrap();
    let save = |path: &str, source: &str| Change::Saved {
        uri: format!("{root}{path}"),
        text: source.into(),
    };
    rt.apply(&[
        save("app.ts", body),
        save("index.ts", "export * from './a'"),
        save("a.ts", "export function fetchRow(n:number){}"),
        save("b.ts", "export function fetchRow(s:string){}"),
    ])
    .unwrap();
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 2_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let c = Cancellation::default();
    let first = || {
        e.query(
            "page",
            Some(Document {
                uri: format!("{root}app.ts"),
                version: 1,
            }),
            Action::Completion {
                position: position(body, body.find("load(1)").unwrap() + 3).unwrap(),
                trigger: None,
            },
            1,
        )
    };
    let check = |expected: &[&str]| {
        let mut next = Some(first());
        for &name in expected {
            let page = e.run(next.take().unwrap(), &c);
            assert_eq!(page.status, Status::Partial);
            assert!(
                matches!(&page.items[..],[Entry::Completion{label,..}] if label==name),
                "{:?}",
                page.items
            );
            next = page.next;
        }
        assert!(next.is_none());
    };
    check(&["loadA", "loadB", "load"]);
    let old = e.run(first(), &c).next.unwrap();
    rt.apply(&[save("index.ts", "export * from './a';export * from './b'")])
        .unwrap();
    assert_eq!(e.run(old, &c).status, Status::Stale);
    check(&["loadA", "loadB"]);
}

#[test]
fn auto_import_proves_the_value_and_returns_reversible_edits() {
    let root = "file:///fixture/";
    let rt = shared::Runtime::new("W", root, Arc::new(Budget::new(12_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, root, 1_000_000).unwrap();
    let p = web.provider(rt.session("S").unwrap()).unwrap();
    let h = p.attach("W", serde_json::json!({}), 2_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let save = |path: &str, text: &str| Change::Saved {
        uri: format!("{root}{path}"),
        text: text.into(),
    };
    let api = "export function fetchUser(id:number) {}";
    let index = "export {fetchUser as listUsers} from './api'";
    let body =
        "<template>😀</template>\r\n<script setup lang='ts'>\r\n/*😀*/ listUs(1)\r\n</script>";
    rt.apply(&[
        save(
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
        ),
        save("src/api.ts", api),
        save("src/index.ts", index),
        save("User.vue", body),
    ])
    .unwrap();
    let query = |src: &str| {
        let uri = format!("{root}User.vue");
        let version = h.read("S", &uri).unwrap().version;
        let at = src.find("listUs(").unwrap() + 6;
        e.query(
            "c",
            Some(Document { uri, version }),
            Action::Completion {
                position: position(src, at).unwrap(),
                trigger: None,
            },
            10,
        )
    };
    let c = Cancellation::default();
    let old = query(body);
    let page = e.run(query(body), &c);
    assert_eq!(page.status, Status::Partial);
    let [
        Entry::Completion {
            label,
            replace,
            imports,
            ..
        },
    ] = &page.items[..]
    else {
        panic!("missing authorized export {:?}", page.items)
    };
    assert_eq!(label, "listUsers");
    assert_eq!(replace.expected, "listUs");
    assert_eq!(imports.len(), 1);
    let edited = apply_edits(body, &[replace.clone(), imports[0].clone()]).unwrap();
    let line = "import { listUsers } from '@/index';\r\n";
    assert_eq!(
        edited,
        body.replace("/*😀*/", &format!("{line}/*😀*/"))
            .replace("listUs(", "listUsers(")
    );
    assert_eq!(
        edited
            .replacen(line, "", 1)
            .replace("listUsers(", "listUs("),
        body
    );
    rt.apply(&[save("src/b.ts", "export function listUsers(){}")])
        .unwrap();
    assert_eq!(e.run(old, &c).status, Status::Stale);
    assert!(e.run(query(body), &c).items.is_empty());
    rt.apply(&[Change::Deleted {
        uri: format!("{root}src/b.ts"),
    }])
    .unwrap();
    for src in [
        body.replace("/*😀*/", "const listUsers = 1;"),
        body.replace("/*😀*/", "//"),
        body.replace("listUs(1)", "'listUs(1)'"),
    ] {
        rt.apply(&[save("User.vue", &src)]).unwrap();
        assert!(
            e.run(query(&src), &c)
                .items
                .iter()
                .all(|i| matches!(i,Entry::Completion{imports,..} if imports.is_empty()))
        );
    }
    rt.apply(&[
        save("User.vue", body),
        save(
            "src/index.ts",
            "export type {fetchUser as listUsers} from './api'",
        ),
    ])
    .unwrap();
    assert!(e.run(query(body), &c).items.is_empty());
    let stop = Cancellation::default();
    stop.cancel();
    assert_eq!(e.run(query(body), &stop).status, Status::Cancelled);
}

#[test]
fn ruoyi_unbound_call_and_typed_import_have_source_aligned_edits() {
    let root = "file:///fixture/";
    let src = include_str!("fixtures/ruoyi/src/views/system/user/index.vue")
        .replace("listUser, resetUserPwd", "resetUserPwd")
        .replace("listUser(proxy.", "listUs(proxy.");
    let ask = |path: &str, body: &str, prefix: &str| {
        let files = [
            (path, body),
            (
                "src/api/system/user.js",
                include_str!("fixtures/ruoyi/src/api/system/user.js"),
            ),
            ("src/models.ts", "export interface UserModel {}"),
            (
                "src/bad.ts",
                "export {listUser as delete} from './api/system/user'",
            ),
            ("other/package.json", "{}"),
            ("other/mock.ts", "export function listUser(){}"),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
            ),
        ]
        .into_iter()
        .map(|(path, body)| (format!("{root}{path}"), Arc::from(body)))
        .collect();
        let p = create_provider(
            Arc::new(MemoryHost::new(root, 16_000_000, 1, files)),
            serde_json::json!({"rootUri":root}),
        );
        let h = p.attach("W", serde_json::json!({}), 4_000_000).unwrap();
        let e = Editor::new(&h, "S", &|| 1, Some(&p));
        let pos = position(
            body,
            body.rfind(prefix).unwrap() + prefix.split('(').next().unwrap().len(),
        )
        .unwrap();
        let page = e.run(
            e.query(
                "c",
                Some(Document {
                    uri: format!("{root}{path}"),
                    version: 1,
                }),
                Action::Completion {
                    position: pos,
                    trigger: None,
                },
                20,
            ),
            &Cancellation::default(),
        );
        assert_eq!(page.status, Status::Partial);
        page.items
            .into_iter()
            .filter_map(|item| {
                let Entry::Completion {
                    replace, imports, ..
                } = item
                else {
                    return None;
                };
                let edits = std::iter::once(replace).chain(imports).collect::<Vec<_>>();
                let applied = apply_edits(body, &edits).unwrap();
                (applied != body && edits.iter().any(|e| e.insert.starts_with("import ")))
                    .then_some(applied)
            })
            .collect::<Vec<_>>()
    };
    // Keep the original UTF-16 positions and all trivia in both edit paths.
    for mention in [
        "// 😀 listUs",
        "/* listUser */",
        "const tip = 'listUs listUser'",
        "const tip = `listUs listUser`",
    ] {
        let body = src.replace(
            "  listUs(proxy.",
            &format!("  {mention}\r\n  listUs(proxy."),
        );
        assert_ne!(body, src);
        let hits = ask("src/User.vue", &body, "listUs");
        assert_eq!(hits.len(), 1, "{mention}");
        assert!(hits[0].contains(&format!("{mention}\r\n  listUser(proxy.")));
    }
    let typed = "// UserMo\r\nconst tip = \"UserModel 😀\";\r\nlet user: UserMo;";
    assert_eq!(
        ask("src/app.ts", typed, "UserMo"),
        [format!(
            "import type {{ UserModel }} from '@/models';\r\n{}",
            typed.replace(": UserMo;", ": UserModel;")
        )]
    );
    for body in [
        "// listUs(1)",
        "const log = 'listUs(1)'",
        "const text = `listUs(1)`",
        "/*\nlet user: UserMo;\n*/",
        "const log = `\nlet user: UserMo;\n`",
        "const text = `${listUser}`;\nlistUs(1)",
        "/* listUser */ function run(listUser){\nlistUs(1)\n}",
    ] {
        let prefix = if body.contains("UserMo") {
            "UserMo"
        } else {
            "listUs"
        };
        assert!(ask("src/app.ts", body, prefix).is_empty(), "{body}");
    }
    // The export filename is a real interpolated template in the user view.
    let stamp = "`user_${new Date().getTime()}.xlsx`";
    for filename in [
        "`listUs ${new Date().getTime()} listUser.xlsx`",
        r#"`\${listUser} ${new Date().getTime()} listUs`"#,
        "`${format({name: '}'})} listUser ${`listUs ${stamp}`}`",
    ] {
        let body = src.replace(stamp, filename);
        assert_ne!(body, src);
        let hits = ask("src/User.vue", &body, "listUs(proxy.");
        assert_eq!(hits.len(), 1, "{filename}");
        assert!(hits[0].contains(filename));
    }
    for text in [
        "const info=`listUs(1) ${other}`",
        "const info=`${other} listUs(1)`",
        r#"const info=`\${listUs(1)}`"#,
        "const info=`${/}/.test(x) && listUser}`;\nlistUs(1)",
        "const info=`${/* } */ listUser}`;\nlistUs(1)",
        "const info=`${listUser}`;\nlistUs(1)",
        "const info=`${`${listUser}`}`;\nlistUs(1)",
        "const info=`${({x:1}).x + listUser}`;\nlistUs(1)",
        "const info=`${'listUs(1)'}`",
    ] {
        assert!(ask("src/app.ts", text, "listUs").is_empty(), "{text}");
    }
    let call = "const info=`😀 listUser ${listUs(1)}`";
    assert_eq!(
        ask("src/app.ts", call, "listUs"),
        ["import { listUser } from '@/api/system/user';\nconst info=`😀 listUser ${listUser(1)}`"]
    );
    // A sibling handler in the actual user view can own the same local
    // spelling. Importing here must not capture another free reference.
    for sibling in [
        "const listUser = () => 1; listUser()",
        "let listUs = 1; log(listUs)",
        "{ const listUser = 1; log(listUser) }",
    ] {
        let body = src.replace(
            "function handleStatusChange(row) {",
            &format!("function handleStatusChange(row) {{\r\n  {sibling}"),
        );
        assert_ne!(body, src);
        let hits = ask("src/User.vue", &body, "listUs(proxy.");
        assert_eq!(hits.len(), 1, "{sibling}");
        assert!(hits[0].contains(sibling));
    }
    for text in [
        "function sibling(listUser){return listUser()}\nlistUs(1)",
        "function sibling(listUs: string){log(listUs)}\nlistUs(1)",
        "function outer(){\n { const listUser = 1; log(listUser) }\n listUs(1)\n}",
        "function other(){const listUser=1;log(listUser)}\nlistUs(1)",
    ] {
        assert_eq!(ask("src/app.ts", text, "listUs(").len(), 1, "{text}");
    }
    for text in [
        "function sibling(){return listUser()}\nlistUs(1)",
        "function sibling(){const listUser=1}\nlistUser(2);\nlistUs(1)",
        "function run(){\n listUs(1)\n const listUser=1\n}",
        "function run(){ { var listUser=1 }\n listUs(1)\n}",
        "function run(){ const listUser=1;\n listUs(1)\n}",
        "function sibling(){const listUser=1}\nfunction run(listUser){\n listUs(1)\n}",
        "function sibling(listUser) {return listUser()}\nconst listUser=1;\nlistUs(1)",
    ] {
        assert!(ask("src/app.ts", text, "listUs(").is_empty(), "{text}");
    }
    for text in [
        "function sibling(UserModel: UserModel) {}\nlet user: UserMo;",
        "function sibling(){let UserModel=1;let value: UserModel;}\nlet user: UserMo;",
    ] {
        assert!(ask("src/app.ts", text, "UserMo").is_empty(), "{text}");
    }
    let combining = "function sibling(){const listUser\u{301}=1;return listUser()}\nlistUs(1)";
    assert!(ask("src/app.ts", combining, "listUs(").is_empty());
    let hits = ask("src/User.vue", &src, "listUs");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].contains("import { listUser } from '@/api/system/user';"));
    assert!(hits[0].contains("listUser(proxy."));
    let ts = "let user: UserMo;";
    assert_eq!(
        ask("src/app.ts", ts, "UserMo"),
        ["import type { UserModel } from '@/models';\nlet user: UserModel;"]
    );
    for body in [
        "/* license */\n'use client';\nlistUs(1)",
        "/// <reference path='x' />\nlistUs(1)",
        "function f(listUser){\nlistUs(1)\n}",
        "function f(listUs){\nlistUs(1)\n}",
        "// license\r'use client';\nlistUs(1)",
        "// license\u{2028}'use client';\nlistUs(1)",
        "// license\u{2029}'use client';\nlistUs(1)",
    ] {
        assert!(ask("src/app.ts", body, "listUs").is_empty());
    }
    // delUser from the real API is valid, the export alias delete is not.
    assert_eq!(
        ask("src/app.ts", "del()", "del"),
        ["import { delUser } from '@/api/system/user';\ndelUser()"]
    );
}

#[test]
fn auto_import_rejects_incomplete_authorized_inventories() {
    const APP: &str = "file:///fixture/app.ts";
    struct Files;
    impl shared::WorkspaceFiles for Files {
        fn visit(&self, _: &Cancellation, f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
            f("file:///fixture/api.ts")?;
            f(APP)?;
            f("file:///fixture/z.ts")
        }
        fn read(&self, uri: &str) -> Result<Arc<str>> {
            match uri {
                APP => Ok("listUs(1)".into()),
                "file:///fixture/api.ts" => Ok("export function listUsers(){}".into()),
                _ => Err(Error::Denied),
            }
        }
    }
    let rt =
        shared::Runtime::new("W", "file:///fixture/", Arc::new(Budget::new(12_000_000))).unwrap();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, "file:///fixture/", 1_000_000).unwrap();
    let p = web
        .provider_with_files(rt.session("S").unwrap(), Arc::new(Files))
        .unwrap();
    let h = p.attach("W", serde_json::json!({}), 2_000_000).unwrap();
    let g = || h.revision();
    let e = Editor::new(&h, "S", &g, Some(&p));
    let page = e.run(
        e.query(
            "query",
            Some(Document {
                uri: APP.into(),
                version: 1,
            }),
            Action::Completion {
                position: Position {
                    line: 0,
                    character: 6,
                },
                trigger: None,
            },
            10,
        ),
        &Cancellation::default(),
    );
    assert_eq!(page.status, Status::Stale);
    assert!(page.items.is_empty());
}
