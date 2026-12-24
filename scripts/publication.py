"""Check the exact main push and assemble only its tested assets."""
import json
import os
from pathlib import Path
import shutil
import sys
import tarfile
import tomllib

from candidate import read, sha

TARGETS = ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc",
           "x86_64-apple-darwin", "aarch64-apple-darwin")


def validate(run, commit, repo, workflow):
    if (run["head_sha"] != commit or run["head_branch"] != "main"
            or run["repository"].get("full_name") != repo or run["event"] != "push"
            or run["path"] != f".github/workflows/{workflow}.yml"
            or run["conclusion"] != "success"):
        raise ValueError("Expected a successful main push at the release commit")


def main(tag, checks, candidates):
    commit = read("git", "rev-parse", "HEAD")
    repo = os.environ["GITHUB_REPOSITORY"]
    assert commit == os.environ["GITHUB_SHA"]
    for workflow, run_id in (("web", checks), ("release", candidates)):
        assert run_id.isdecimal()
        run = json.loads(read("gh", "api", f"repos/{repo}/actions/runs/{run_id}"))
        validate(run, commit, repo, workflow)

    cargo = tomllib.loads(Path("Cargo.toml").read_text())
    version = cargo["package"]["version"]
    pin = cargo["dependencies"]["hyper-lsp-core"]["rev"]
    assert tag == f"v{version}"
    prefix = f"hyper-web-lsp-{version}"
    dist = Path("release")
    dist.mkdir()
    assets = []
    for target in (*TARGETS, "source"):
        stem = f"{prefix}-{target}"
        name = stem + ".tar.gz" if target == "source" else stem + ".tar.xz"
        file = Path("incoming", name)
        data = file.read_bytes()
        item = dict(name=name, target=target, bytes=len(data), sha256=sha(data))
        with tarfile.open(file) as archive:
            if target == "source":
                assert archive.pax_headers["comment"] == commit
                for path in ("Cargo.toml", "Cargo.lock", "docs/CORE_REVISION"):
                    assert archive.extractfile(prefix + "/" + path).read() == Path(path).read_bytes()
                manifest = tomllib.loads(archive.extractfile(prefix + "/Cargo.toml").read().decode())
                assert manifest["dependencies"]["hyper-lsp-core"]["rev"] == pin
            else:
                report = json.loads(Path("incoming", stem + ".json").read_text())
                identity = json.load(archive.extractfile("build.json"))
                assert all(report[k] == v for k, v in identity.items())
                assert (report["commit"], report["version"], report["core"]) == (commit, version, pin)
                assert report["target"] == target and report["asset"] == name
                assert report["sha256"] == item["sha256"] and report["bytes"] == len(data)
                item["report"] = report
        shutil.copyfile(file, dist / name)
        assets.append(item)
    meta = dict(crate="hyper-web-lsp", version=version, tag=tag, sdk_pin=pin,
                commit=commit, assets=assets, checks=checks, candidates=candidates)
    (dist / "manifest.json").write_text(json.dumps(meta, indent=2) + "\n")
    sums = "".join(f"{sha(p.read_bytes())}  {p.name}\n" for p in sorted(dist.iterdir()))
    (dist / "SHA256SUMS").write_text(sums)
    print(json.dumps(meta))


if __name__ == "__main__":
    main(*sys.argv[1:])
