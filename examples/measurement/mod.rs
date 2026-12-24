use hyper_lsp_core::{
    Budget, Cancellation, Change, Document, Handle,
    hosted::{Hosted, HostedProvider},
    shared::Runtime,
};
use std::sync::Arc;

pub fn probe(h: &Handle, p: Option<&dyn HostedProvider>) {
    let generation = || h.revision();
    let v = Hosted::new(h, "bench", &generation, p);
    let q = v.query(
        "structure",
        Document {
            uri: "file:///sample/main.ts".into(),
            version: 1,
        },
        None,
        20,
    );
    let count = v.structure(&q, &Cancellation::default()).items.len();
    let relations = v.relations(&q, &Cancellation::default()).items.len();
    println!("{count} {relations}");
}
pub fn host() -> Runtime {
    let rt = Runtime::new("W", "file:///sample/", Arc::new(Budget::new(2_000_000))).unwrap();
    rt.apply(&[Change::Saved {
        uri: "file:///sample/main.ts".into(),
        text: "interface I {} class C implements I {}".into(),
    }])
    .unwrap();
    rt
}
