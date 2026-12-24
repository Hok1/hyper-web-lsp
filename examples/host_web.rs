mod measurement;
use hyper_lsp_core::LanguageProvider;
fn main() {
    let rt = measurement::host();
    let web = hyper_web_lsp::WebAnalysis::install(&rt, "file:///sample/", 500_000).unwrap();
    let p = web.provider(rt.session("bench").unwrap()).unwrap();
    let handle = p.attach("W", serde_json::json!({}), 500_000).unwrap();
    measurement::probe(&handle, Some(&p));
    assert_eq!(web.parses(), 1);
    p.release(&handle, None, "finished");
}
