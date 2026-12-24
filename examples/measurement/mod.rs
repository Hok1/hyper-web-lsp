use hyper_lsp_core::{
    Cancellation, Document, Handle, MemoryHost,
    hosted::{Hosted, HostedProvider},
};
use std::sync::Arc;

pub fn probe(h: &Handle, p: Option<&dyn HostedProvider>) {
    let v = Hosted::new(h, "bench", &|| 1, p);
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
pub fn host() -> Arc<MemoryHost> {
    Arc::new(MemoryHost::new(
        "file:///sample/",
        1_000_000,
        1,
        [(
            "file:///sample/main.ts".into(),
            "interface I {} class C implements I {}".into(),
        )]
        .into(),
    ))
}
