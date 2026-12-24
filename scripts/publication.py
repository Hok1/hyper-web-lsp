"""Check the exact main push and assemble only its tested assets."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tomllib

from candidate import read, sha, smoke

TARGETS = ("x86_64-pc-windows-msvc",)


def validate(run, commit, repo, workflow):
    if (run["head_sha"] != commit or run["head_branch"] != "main"
            or run["repository"].get("full_name") != repo or run["event"] != "push"
            or run["path"] != f".github/workflows/{workflow}.yml"
            or run["conclusion"] != "success"):
        raise ValueError("Expected a successful main push at the release commit")


def main(tag, checks, candidates, selection):
    assert selection in ("default", "persistent", "both")
    variants = ["default", "persistent"] if selection == "both" else [selection]
    commit = read("git", "rev-parse", "HEAD")
    repo = os.environ["GITHUB_REPOSITORY"]
    assert commit == os.environ["GITHUB_SHA"]
    for workflow, run_id in (("web", checks), ("release", candidates)):
        assert run_id.isdecimal()
        run = json.loads(read("gh", "api", f"repos/{repo}/actions/runs/{run_id}"))
        validate(run, commit, repo, workflow)

    cargo = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf8"))
    version = cargo["package"]["version"]
    pin = cargo["dependencies"]["hyper-lsp-core"]["rev"]
    assert tag == f"v{version}"
    prefix = f"hyper-web-lsp-{version}"
    dist = Path("release")
    dist.mkdir()
    assets = []
    for variant in (*variants, "source"):
        target = "source" if variant == "source" else TARGETS[0]
        stem = prefix + ("-source" if variant == "source" else f"-{target}-{variant}")
        name = stem + ".tar.gz" if target == "source" else stem + ".tar.xz"
        file = Path("incoming", name)
        data = file.read_bytes()
        item = dict(name=name, target=target, bytes=len(data), sha256=sha(data))
        with tarfile.open(file) as archive:
            if target == "source":
                assert archive.pax_headers["comment"] == commit
                for path in ("Cargo.toml", "Cargo.lock", "docs/CORE_REVISION"):
                    source = archive.extractfile(prefix + "/" + path).read()
                    assert source.replace(b"\r\n", b"\n") == subprocess.check_output(["git", "show", "HEAD:" + path])
                manifest = tomllib.loads(archive.extractfile(prefix + "/Cargo.toml").read().decode())
                assert manifest["dependencies"]["hyper-lsp-core"]["rev"] == pin
            else:
                report = json.loads(Path("incoming", stem + ".json").read_text(encoding="utf8"))
                identity = json.load(archive.extractfile("build.json"))
                assert all(report[k] == v for k, v in identity.items())
                assert (report["commit"], report["version"], report["core"]) == (commit, version, pin)
                assert report["target"] == target and report["asset"] == name
                assert report["sha256"] == item["sha256"] and report["bytes"] == len(data)
                assert report["variant"] == variant
                assert report["features"] == ([] if variant == "default" else ["persistent"])
                raw = archive.extractfile("hyper-web-lsp.exe").read()
                assert sha(raw) == report["measurements"][report["selected"]]["cli_sha256"]
                assert len(raw) == report["measurements"][report["selected"]]["cli_bytes"]
                smoke(data, "hyper-web-lsp.exe", version, variant == "persistent")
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
