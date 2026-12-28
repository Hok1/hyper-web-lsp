"""Windows CI adapter for the pinned Core tools, not a runtime dependency."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

sys.path.insert(0, str(Path(sys.argv[2]).resolve()))
import check_io
import check_rules
from gate import lint, require, run
from test_gate import control


def rejected(action, reason):
    try:
        action()
    except ValueError as error:
        require(reason in str(error), str(error))
    else:
        raise AssertionError("negative control passed: " + reason)


def policies(base):
    check_rules.check(base)
    # Isolated Git fixture. A registration means reviewed, not approved policy.
    with tempfile.TemporaryDirectory() as tmp, chdir(tmp):
        def git(*args):
            subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                            *args], check=True, stdout=subprocess.DEVNULL)
        git("init", "-q")
        git("commit", "--allow-empty", "-m", "base")
        Path("src").mkdir()
        Path("docs").mkdir()
        line = "if bytes > 33_333_333 { return; }"
        Path("src/lib.rs").write_text("fn check(bytes: usize) {\n" + line + "\n}\n")
        git("add", "src")
        git("commit", "-m", "synthetic threshold")
        record = dict(rule="fixture", scope="synthetic", unit="bytes", basis="negative test only",
                      effect="reject", boundary="33333333 allowed, next byte rejected")
        registry = Path("docs/product-rules.json")
        registry.write_text(json.dumps([record]))
        rejected(lambda: check_rules.check("HEAD^"), "33_333_333")
        registry.write_text(json.dumps([dict(record, path="src/lib.rs", statement=line)]))
        check_rules.check("HEAD^")
    print("Unregistered threshold rejected; registered synthetic diff recognized")


def synthetic():
    # Synthetic contract controls only. Never substitute these for Provider telemetry.
    small = dict(control(), language="web", inventory=102, case="small", pair="web-def")
    big = dict(small, inventory=10002, case="big")
    truth = {"small": small, "big": big}
    run(truth, [small, big])
    for change, reason in [
        (dict(candidates=["tail", "unrelated"]), "unrelated candidates"),
        (dict(visited=["unrelated"]), "unrelated visited"),
        (dict(reads=["origin"] * 10002), "work grew"),
        (dict(delivered_revision=2), "not a trusted"),
        (dict(trusted=False), "not a trusted"),
        (dict(cursor="more"), "unfinished pages"),
    ]:
        rejected(lambda: run(truth, [small, dict(big, **change)]), reason)
    print("Synthetic Web paired controls passed; stale, fake complete and excess work rejected")


def compiler():
    # Strictly scope the existing standalone adapter exception to its cache ancestor check.
    for flags in ([], ["--features", "persistent"]):
        messages = check_io.diagnostics(Path.cwd(), ["--locked", *flags])
        for item in messages:
            if item.get("reason") != "compiler-message":
                continue
            msg = item["message"]
            if (msg.get("code") or {}).get("code") != check_io.IO:
                continue
            for span in msg["spans"]:
                if span["is_primary"] and span["file_name"].replace(chr(92), "/") == "src/storage.rs":
                    require([t["text"].strip() for t in span["text"]] == [
                        "let ancestor = dir.ancestors().find(|p| p.exists())?.canonicalize().ok()?;"
                    ], "unexpected cache adapter I/O")
        lint(messages, {"src/storage.rs": [check_io.IO]})

    # Reuse the already fetched SQLite crate, without adding a Web dependency.
    packages = tomllib.loads(Path("Cargo.lock").read_text(encoding="utf8"))["package"]
    version, = [p["version"] for p in packages if p["name"] == "rusqlite"]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src").mkdir()
        shutil.copyfile("Cargo.lock", root / "Cargo.lock")
        (root / "Cargo.toml").write_text(
            '[package]\nname="web_injected"\nversion="0.0.0"\nedition="2024"\n'
            '[dependencies]\nrusqlite={version="=' + version + '", features=["bundled"]}\n')
        (root / "src/lib.rs").write_text(
            'use std::fs::read_to_string as source; use rusqlite::Connection as Store;\n'
            'pub fn bypass(_: &Store) { let _ = source("file"); }\n')
        os.environ["CARGO_TARGET_DIR"] = str(Path("target").resolve())
        messages = check_io.diagnostics(root, [])
        for code in (check_io.IO, check_io.DB):
            only = [m for m in messages if m.get("reason") == "compiler-message"
                    and (m["message"].get("code") or {}).get("code") == code]
            rejected(lambda: lint(only, {}), code)
            print("Clippy rejected injected alias:", code)


if __name__ == "__main__":
    from contextlib import chdir
    if sys.argv[1] == "rules":
        policies(sys.argv[3])
        synthetic()
    elif sys.argv[1] == "compiler":
        compiler()
    else:
        raise SystemExit("unknown check")
