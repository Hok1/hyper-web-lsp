# Windows x64 release

The only native target is x86_64-pc-windows-msvc. Use the Cargo version with a v prefix. Keep the Core Git revision in Cargo.toml, Cargo.lock and docs/CORE_REVISION. The source tar.gz preserves the Git dependency for local Cargo path use. No registry upload.

On a clean checkout in Windows Git Bash with stable Rust and Python 3.12 run the following.

```sh
export GITHUB_SHA=$(git rev-parse HEAD)
cargo fetch --locked
python scripts/candidate.py x86_64-pc-windows-msvc
git archive --prefix=hyper-web-lsp-0.1.1/ --format=tar.gz -o dist/hyper-web-lsp-0.1.1-source.tar.gz HEAD
```

CI verifies default in-memory indexing and optional persistent SQLite reuse independently. Both variants must pass extracted CLI index, HTTP query, Vue stdio and minimal host probes. Compare stripped thin LTO with size optimization z, fat LTO and one codegen unit. Select the smaller verified archive per variant. Hosted delta subtracts the control host with the same features. Both use the in-memory Runtime. Persistent disk activity is measured separately. Desktop integration size remains unmeasured. The archive goal is below 1,000,000 bytes.

After both Windows main push runs succeed at one commit, dispatch once with an unused tag and only the approved selection (default, persistent or both). Each archive has the same executable name. Extract to separate directories. SHA-256 verifies integrity. The workflow attests all five files for a dual release and verifies the downloaded bytes. No Authenticode signature is implied.

```sh
gh workflow run publish.yml --ref main -f tag=v0.1.1 -f checks=CHECK_RUN_ID -f candidates=CANDIDATE_RUN_ID -f selection=APPROVED_SELECTION
gh release download v0.1.1 --dir verified
(cd verified && sha256sum -c SHA256SUMS)
for f in verified/*; do gh attestation verify "$f" -R Hok1/hyper-web-lsp; done
```
