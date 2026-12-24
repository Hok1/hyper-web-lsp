mod measurement;
use hyper_lsp_core::LanguageProvider;
fn main() {
    let p = hyper_web_lsp::create_provider(
        measurement::host(),
        serde_json::json!({"rootUri":"file:///sample/"}),
    );
    let handle = p.attach("W", serde_json::json!({}), 500_000).unwrap();
    measurement::probe(&handle, Some(&p));
    p.release(&handle, None, "finished");
}
