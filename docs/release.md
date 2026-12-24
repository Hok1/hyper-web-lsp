# Web release

Use the Cargo version with a v prefix. Keep the exact Core Git revision in Cargo.toml, Cargo.lock and docs/CORE_REVISION. No registry upload. The Git source tar.gz preserves the Core pin that registry packaging would remove. Extract the source crate for local path use. Native tar.xz files contain the persistent CLI, build identity and notices.

On each native runner with stable Rust and Python 3.12 reproduce the candidate from a clean checkout.

```sh
export GITHUB_SHA=$(git rev-parse HEAD)
cargo fetch --locked
git archive --prefix=hyper-web-lsp-0.1.0/ --format=tar.gz -o hyper-web-lsp-0.1.0-source.tar.gz HEAD # Linux
python scripts/candidate.py "$(rustc -vV | sed -n 's/^host: //p')"
```

Both stripped builds must pass extracted CLI index/reuse, HTTP query, Vue stdio and minimal host probes. Compare thin LTO with size optimization z, fat LTO and one codegen unit. Ship the smaller verified persistent archive. The diagnostic build without persistence only estimates the impact of that feature with identical companion files. Hosted delta subtracts the Core control executable from the Web host with default features. Desktop integration size remains unmeasured. The archive goal is below 1,000,000 bytes.

After both main push runs succeed for the same commit and release approval is confirmed, dispatch once with an unused tag. Check the published assets on download.

```sh
gh workflow run publish.yml --ref main -f tag=v0.1.0 -f checks=CHECK_RUN_ID -f candidates=CANDIDATE_RUN_ID
gh release download v0.1.0 --dir verified
(cd verified && sha256sum -c SHA256SUMS)
```
