"""Run from a clean native runner after cargo fetch --locked."""
import hashlib
import io
import json
import lzma
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib


def read(*cmd):
    return subprocess.check_output(cmd).decode().strip()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def pack(files, target):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as tar:
        for name, data in sorted(files.items()):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = 0o755 if name.startswith("hyper-web-lsp") else 0o644
            tar.addfile(info, io.BytesIO(data))
    filters = [{"id": lzma.FILTER_LZMA2, "preset": 9 | lzma.PRESET_EXTREME}]
    if target.startswith("x86_64"):
        filters.insert(0, {"id": lzma.FILTER_X86})
    return lzma.compress(buf.getvalue(), filters=filters)


def smoke(data, binary, version, persistent):
    with tempfile.TemporaryDirectory() as tmp:
        exe = Path(tmp) / binary
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:xz") as tar:
            exe.write_bytes(tar.extractfile(binary).read())
        exe.chmod(0o755)
        os.environ["HYPER_WEB_CACHE_DIR"] = str(Path(tmp) / "cache")
        assert read(exe, "--version") == version
        for reused in (0, 2 if persistent else 0):
            idx = json.loads(read(exe, "index", "--root", "examples/users", "--json"))
            assert idx["persistent"] == persistent and idx["reused"] == reused
            if persistent:
                assert idx["cacheHits"] == reused and idx["cacheWrites"] == 2 - reused
                if reused:
                    assert idx["parserCalls"] == 0
        reply = json.loads(read(exe, "query", "--root", "examples/users",
                                "--request", "examples/request.json", "--json"))
        assert reply["items"][0]["path"] == "/system/user/list"
        root = Path("examples/users").resolve().as_uri()
        messages = [
            {"id": 1, "method": "initialize", "params": {"rootUri": root}},
            {"method": "initialized", "params": {}},
            {"id": 2, "method": "textDocument/definition", "params": {
                "textDocument": {"uri": root + "/src/Users.vue"},
                "position": {"line": 0, "character": 27}}},
            {"id": 3, "method": "shutdown"}, {"method": "exit"}]
        wire = b""
        for msg in messages:
            body = json.dumps({"jsonrpc": "2.0", **msg}).encode()
            wire += f"Content-Length: {len(body)}\r\n\r\n".encode() + body
        out = subprocess.check_output([exe, "--stdio"], input=wire, timeout=30)
        frames = []
        while out:
            header, out = out.split(b"\r\n\r\n", 1)
            n = int(header.split(b":")[1])
            frames.append(json.loads(out[:n]))
            out = out[n:]
        assert [m["id"] for m in frames] == [1, 2, 3]
        assert frames[1]["result"][0]["uri"] == root + "/src/api/user.ts"
        assert frames[1]["result"][0]["range"]["start"] == {"line": 0, "character": 16}


def notices():
    meta = json.loads(read("cargo", "metadata", "--locked", "--offline",
                           "--all-features", "--format-version", "1"))
    lines = [Path("THIRD_PARTY.md").read_text(encoding="utf8")]
    for pkg in sorted(meta["packages"], key=lambda p: p["name"]):
        folder = Path(pkg["manifest_path"]).parent
        for path in sorted(folder.iterdir()):
            if path.is_file() and path.name.upper().startswith(("LICENSE", "COPYING", "NOTICE")):
                lines += [f'{pkg["name"]} {pkg["version"]} {path.name}', path.read_text(encoding="utf8", errors="replace")]
    return "\n\n".join(lines).encode()


def main(target, variant):
    assert target == "x86_64-pc-windows-msvc"
    persistent = variant == "persistent"
    flags = ["--features", "persistent"] if persistent else ["--no-default-features"]
    commit = read("git", "rev-parse", "HEAD")
    assert commit == os.environ["GITHUB_SHA"]
    assert f"host: {target}" in read("rustc", "-vV")
    cargo = tomllib.loads(Path("Cargo.toml").read_text())
    version = cargo["package"]["version"]
    core = cargo["dependencies"]["hyper-lsp-core"]["rev"]
    assert Path("docs/CORE_REVISION").read_text().strip() == core
    lock = subprocess.check_output(["git", "show", "HEAD:Cargo.lock"])
    assert ("#" + core).encode() in lock
    stem = f"hyper-web-lsp-{version}-{target}-{variant}"
    binary = "hyper-web-lsp" + (".exe" if os.name == "nt" else "")
    identity = dict(commit=commit, version=version, target=target, core=core,
                    cargo_lock_sha256=sha(lock), rustc=read("rustc", "-V"),
                    features=["persistent"] if persistent else [], variant=variant)
    common = {"LICENSE": Path("LICENSE").read_bytes(), "NOTICES.txt": notices(),
              "build.json": json.dumps(identity, indent=2).encode()}
    results = {}
    best = None
    for label, options in [
        ("baseline", {}), ("compact", {"OPT_LEVEL": "z", "LTO": "fat", "CODEGEN_UNITS": "1"})]:
        env = dict(os.environ, **{"CARGO_PROFILE_RELEASE_" + k: v for k, v in options.items()})
        build = ["cargo", "build", "--release", "--offline", "--locked"]
        subprocess.run(build + flags + ["--bin", "hyper-web-lsp"], env=env, check=True)
        raw = Path("target/release", binary).read_bytes()
        archive = pack({binary: raw, **common}, target)
        smoke(archive, binary, version, persistent)
        subprocess.run(build + flags + ["--example", "host_base",
                                "--example", "host_web"], env=env, check=True)
        sizes = []
        for name, expected in [("host_base", "0 0"), ("host_web", "2 2")]:
            exe = Path("target/release/examples", name + (".exe" if os.name == "nt" else ""))
            assert read(exe) == expected
            sizes.append(exe.stat().st_size)
        results[label] = dict(cli_bytes=len(raw), cli_sha256=sha(raw), archive_bytes=len(archive),
                              host_base=sizes[0], host_web=sizes[1], hosted_delta=sizes[1]-sizes[0])
        print(label, results[label], flush=True)
        if best is None or len(archive) < len(best[1]):
            best = (label, archive)
    out = Path("dist")
    out.mkdir(exist_ok=True)
    asset = stem + ".tar.xz"
    (out / asset).write_bytes(best[1])
    report = dict(**identity, measurements=results, selected=best[0], asset=asset,
                  bytes=len(best[1]), sha256=sha(best[1]), under_goal=len(best[1]) < 1000000)
    (out / (stem + ".json")).write_text(json.dumps(report, indent=2), encoding="utf8")
    print(json.dumps(report))


if __name__ == "__main__":
    for variant in ("default", "persistent"):
        main(sys.argv[1], variant)
