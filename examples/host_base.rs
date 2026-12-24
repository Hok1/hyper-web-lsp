mod measurement;
fn main() {
    let handle = hyper_lsp_core::Handle {
        workspace: "W".into(),
        host: measurement::host(),
    };
    measurement::probe(&handle, None);
}
