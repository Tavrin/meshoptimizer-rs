#!/usr/bin/env python3
"""Exercise the README as an external consumer, optionally comparing 0.2.1."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
# v0.2.1, pinned to avoid comparing to a moving ref.
BASELINE = "6c035c18635c97ffb232da466e9f28a7f70dd5c3"
WASM = "wasm32-unknown-unknown"


def run(cwd, *args):
    return subprocess.check_output(args, cwd=cwd)


def cargo(cwd, command, *args):
    return run(cwd, "cargo", command, "-j", "1", "--offline", "--quiet", *args)


def manifest(root):
    return tomllib.loads((root / "Cargo.toml").read_text())


def consumer(directory, package, dependency, requirement):
    src = directory / "src"
    src.mkdir(parents=True)
    (directory / "Cargo.toml").write_text(f"""
[package]
name = "{package}"
version = "0.0.0"
edition = "2021"
publish = false

[workspace]

[dependencies.meshoptimizer-rs]
path = {json.dumps(str(dependency))}
version = {json.dumps(requirement)}
default-features = false

[features]
default = ["meshoptimizer-rs/default"]

[profile.release]
opt-level = "s"
codegen-units = 1
lto = true
strip = "symbols"
panic = "abort"
""")
    return src


def check_readme(tmp, docs):
    readme = (ROOT / "README.md").read_text()
    snippet, = re.findall(r"```toml\n(.*?)```", readme, re.S)
    dependency = tomllib.loads(snippet)["dependencies"]["meshoptimizer-rs"]
    table = readme.split("## Features\n")[1].split("\n## ")[0]
    documented = dict(re.findall(r"^\| `([\w-]+)` \| (yes|no) \|", table, re.M))
    features = manifest(ROOT)["features"]
    expected = {
        f: "yes" if f in features["default"] else "no"
        for f in features if f not in {"default", "parity-internals"}
    }
    if expected != documented:
        raise ValueError(f"README feature table mismatch: expected {expected}")
    if docs is None:
        cargo(ROOT, "doc", "--locked", "--no-deps", "--all-features")
        docs = Path(os.environ["CARGO_TARGET_DIR"]) / "doc"
    guide = (docs / "meshoptimizer_rs/guide/index.html").read_text()
    anchors = set(re.findall(r'id="([^"]+)"', guide))
    links = readme + (ROOT / "docs/MIGRATING_FROM_MESHOPT.md").read_text()
    versions = re.findall(r"docs.rs/meshoptimizer-rs/([^/]+)/meshoptimizer_rs/guide/", links)
    if set(versions) != {"latest"}:
        raise ValueError("Missing or stale published guide links")
    fragments = set(re.findall(r"guide/index.html#([a-z0-9-]+)", links))
    if not fragments or fragments - anchors:
        raise ValueError(f"Unresolved guide links: {fragments - anchors}")
    print(f"Checked {len(fragments)} guide anchors and {len(expected)} features", flush=True)

    quickstart = readme.split("## Choose a starting point\n")[1].split("## More examples")[0]
    examples = re.findall(r"```rust\n(.*?)```", quickstart, re.S)
    if len(examples) != 3:
        raise ValueError("Expected the three consumer examples")
    directory = tmp / "readme"
    src = consumer(directory, "readme-check", ROOT, dependency)
    modules = [f"mod e{i} {{\n{code}\npub fn run() {{ main().unwrap(); }}\n}}" for i, code in enumerate(examples)]
    calls = "".join(f"e{i}::run();" for i in range(len(examples)))
    (src / "main.rs").write_text("\n".join(modules) + "\nfn main() {" + calls + "}\n")
    for args in [(), ("--no-default-features",)]:
        cargo(directory, "run", *args)
        print(f"3 external README examples passed ({'scalar' if args else 'default'})", flush=True)


def compare(tmp, wasm):
    old = tmp / "old"
    archive = run(ROOT, "git", "archive", "--format=zip", BASELINE, "Cargo.toml", "src")
    with zipfile.ZipFile(io.BytesIO(archive)) as z:
        z.extractall(old)
    if manifest(old)["package"]["version"] != "0.2.1":
        raise ValueError("Expected the v0.2.1 source")
    print(run(ROOT, "rustc", "-V").decode().strip(), run(ROOT, "cargo", "-V").decode().strip())
    expected = bytes(((i * 11) ^ (i >> 4)) & 255 for i in range(513 * 4))
    recipe = ROOT / "parity/consumer"
    sizes = []
    for label, dependency in [("baseline", old), ("candidate", ROOT)]:
        package = manifest(dependency)["package"]
        version = package["version"]
        identity = BASELINE if dependency == old else run(ROOT, "git", "rev-parse", "HEAD").decode().strip()
        print(f"{label} {version} {identity} MSRV {package['rust-version']}", flush=True)
        directory = tmp / label
        src = consumer(directory, "decode-" + label, dependency, "=" + version)
        if dependency == old:
            (src / "main.rs").write_bytes((recipe / "encode.rs").read_bytes())
            payload = cargo(directory, "run", "--no-default-features")
            print("Common EXT payload SHA-256", hashlib.sha256(payload).hexdigest(), flush=True)
        (src / "attributes.bin").write_bytes(payload)
        (src / "main.rs").write_bytes((recipe / "decode.rs").read_bytes())
        decoded = cargo(directory, "run", "--no-default-features")
        if decoded != expected:
            raise ValueError(f"{label} consumer returned incorrect bytes")
        print(f"{label} decoded {len(decoded)} bytes SHA-256 {hashlib.sha256(decoded).hexdigest()}", flush=True)
        if wasm:
            cargo(directory, "build", "--no-default-features", "--target", WASM, "--release")
            artifact = Path(os.environ["CARGO_TARGET_DIR"]) / WASM / "release" / f"decode-{label}.wasm"
            sizes.append(artifact.stat().st_size)
            print(f"{label} stripped wasm consumer {sizes[-1]} bytes", flush=True)
    if wasm:
        print(f"Stripped wasm consumer size delta {sizes[1] - sizes[0]:+} bytes")
    else:
        print("Skipped wasm size comparison (--native-only)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--doc-root", type=Path, help="Reuse cargo doc --all-features output")
    parser.add_argument("--compare-021", action="store_true", help="Also compare to local v0.2.1 Git objects")
    parser.add_argument("--native-only", action="store_true", help="Skip the optional wasm comparison")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="mesh-consumer-") as directory:
        tmp = Path(directory)
        target = Path(os.environ.get("CARGO_TARGET_DIR", tmp / "target")).resolve()
        os.environ["CARGO_TARGET_DIR"] = str(target)
        check_readme(tmp, args.doc_root)
        if args.compare_021:
            compare(tmp, not args.native_only)


if __name__ == "__main__":
    main()
