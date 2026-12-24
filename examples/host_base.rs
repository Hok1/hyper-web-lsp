mod measurement;
fn main() {
    let rt = measurement::host();
    let session = rt.session("bench").unwrap();
    measurement::probe(&session.handle(), None);
}
