use hyper_lsp_core::*;
use hyper_web_lsp::create_provider;
use serde_json::json;
use std::sync::Arc;

fn host() -> MemoryHost {
    MemoryHost::new(
        "file:///fixture/",
        2_000_000,
        7,
        [
            (
                "file:///fixture/tsconfig.json".into(),
                include_str!("../examples/users/tsconfig.json").into(),
            ),
            (
                "file:///fixture/src/Users.vue".into(),
                include_str!("../examples/users/src/Users.vue").into(),
            ),
            (
                "file:///fixture/src/api/user.ts".into(),
                include_str!("../examples/users/src/api/user.ts").into(),
            ),
        ]
        .into(),
    )
}
fn request() -> Request {
    serde_json::from_value(json!({"contract":"H1","workspaceId":"W1","revision":7,"sessionId":"S1","requestId":"1","operation":"definition","document":{"uri":"file:///fixture/src/Users.vue","version":1},"position":{"line":0,"character":27}})).unwrap()
}
#[test]
fn core_vue() {
    let p = create_provider(Arc::new(host()), json!({"rootUri":"file:///fixture/"}));
    let h = p.attach("W1", json!({}), 1_000_000).unwrap();
    let r = request();
    let page = collect(&p, &h, &r, &Cancellation::default());
    let item = page.direct(&r).unwrap();
    assert_eq!(item.uri, "file:///fixture/src/api/user.ts");
    assert_eq!(
        (item.range.start.character, item.range.end.character),
        (16, 20)
    );
}
struct StopDuringRead {
    inner: MemoryHost,
    token: Cancellation,
    reads: std::sync::atomic::AtomicUsize,
}
impl HostServices for StopDuringRead {
    fn read(&self, s: &str, u: &str) -> Result<Snapshot> {
        if self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            self.token.cancel()
        }
        self.inner.read(s, u)
    }
    fn list(&self) -> Vec<String> {
        self.inner.list()
    }
    fn reserve(&self, b: usize) -> Result<Lease> {
        self.inner.reserve(b)
    }
    fn subscribe(&self) -> Result<std::sync::mpsc::Receiver<Applied>> {
        self.inner.subscribe()
    }
    fn revision(&self) -> u64 {
        self.inner.revision()
    }
    fn apply(&self, c: &[Change]) -> Result<Applied> {
        self.inner.apply(c)
    }
    fn release(&self, s: Option<&str>) {
        self.inner.release(s)
    }
}
#[test]
fn running_cancel() {
    let token = Cancellation::default();
    let host = Arc::new(StopDuringRead {
        inner: host(),
        token: token.clone(),
        reads: Default::default(),
    });
    let p = create_provider(host.clone(), json!({"rootUri":"file:///fixture/"}));
    let h = p.attach("W1", json!({}), 1_000_000).unwrap();
    let mut r = request();
    r.document = None;
    r.operation = Operation::WorkspaceSymbol;
    r.query = Some(String::new());
    let mut pages = vec![];
    p.query(&h, &r, &token, &mut |page| pages.push(page));
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].status, Status::Cancelled);
    assert!(pages[0].items.is_empty());
    assert_eq!(host.reads.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(host.reserve(2_000_000).is_ok());
}
#[test]
fn typed_route() {
    let src: serde_json::Value =
        serde_json::from_str(include_str!("../docs/fixtures.json")).unwrap();
    let h = MemoryHost::new(
        "file:///fixture/",
        100_000,
        7,
        [(
            "file:///fixture/user.ts".into(),
            src["documents"]["user.ts"].as_str().unwrap().into(),
        )]
        .into(),
    );
    let p = create_provider(Arc::new(h), json!({"rootUri":"file:///fixture/"}));
    let handle = p.attach("W1", json!({}), 100_000).unwrap();
    let mut r = request();
    r.operation = Operation::Routes;
    r.document = None;
    r.position = None;
    r.query = Some(String::new());
    let facts = p.routes(&handle, &r, &Cancellation::default()).unwrap();
    let endpoint: Route = serde_json::from_value(src["routes"][0].clone()).unwrap();
    assert!(endpoint.compatible(&facts[0]));
    assert_eq!(serde_json::to_value(&facts[0]).unwrap(), src["routes"][1]);
}
#[test]
fn react_in_core_lease() {
    let host = MemoryHost::new(
        "file:///fixture/",
        50000,
        7,
        [
            (
                "file:///fixture/app.tsx".into(),
                "import Button from './button'; const a=<Button/>".into(),
            ),
            (
                "file:///fixture/button.tsx".into(),
                "export default function Button(){return <div/>}".into(),
            ),
            (
                "file:///fixture/unused.d.ts".into(),
                " ".repeat(10000).into(),
            ),
        ]
        .into(),
    );
    let p = create_provider(Arc::new(host), json!({"rootUri":"file:///fixture/"}));
    let h = p.attach("W1", json!({}), 12000).unwrap();
    let mut r = request();
    r.document.as_mut().unwrap().uri = "file:///fixture/app.tsx".into();
    r.position.as_mut().unwrap().character = 42;
    let token = Cancellation::default();
    let page = collect(&p, &h, &r, &token);
    assert_eq!(page.status, Status::Ok);
    assert_eq!(page.direct(&r).unwrap().uri, "file:///fixture/button.tsx");
    let doc = Document {
        uri: r.document.as_ref().unwrap().uri.clone(),
        version: 2,
    };
    let changed = p
        .apply(
            &h,
            &[Change::Edit {
                session: "S1".into(),
                document: doc.clone(),
                text: "const a=<Missing/>".into(),
            }],
        )
        .unwrap();
    r.revision = changed.revision;
    assert_eq!(collect(&p, &h, &r, &token).status, Status::Stale);
    r.session_id = "S2".into();
    assert!(collect(&p, &h, &r, &token).direct(&r).is_some());
    r.session_id = "S1".into();
    r.document = Some(doc);
    assert!(collect(&p, &h, &r, &token).items.is_empty());
}
#[test]
fn leased_snapshot_is_released() {
    let host = Arc::new(host());
    let p = create_provider(host.clone(), json!({"rootUri":"file:///fixture/"}));
    let h = p.attach("W1", json!({}), 1_000_000).unwrap();
    let r = request();
    let token = Cancellation::default();
    assert!(collect(&p, &h, &r, &token).direct(&r).is_some());
    // The caller can spend the remainder, but cannot overbook active analysis state.
    assert!(matches!(
        host.reserve(2_000_000),
        Err(Error::BudgetExceeded)
    ));
    let _other = host.reserve(1_000_000).unwrap();
    assert!(collect(&p, &h, &r, &token).direct(&r).is_some());
    p.apply(
        &h,
        &[Change::Saved {
            uri: "file:///fixture/src/api/user.ts".into(),
            text: "export function renamed() {}".into(),
        }],
    )
    .unwrap();
    let mut updated = r.clone();
    updated.revision = h.revision();
    assert!(collect(&p, &h, &updated, &token).items.is_empty());
    p.release(&h, Some("S1"), "closed");
    assert!(host.reserve(1_000_000).is_ok());
}
