#!/usr/bin/env python3
"""Read-only check of a native patch bundle and its before/after file hashes."""

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
BUNDLE = ROOT / "patches/native-loading"


def check(repo, state, bundle=BUNDLE):
    manifest = json.loads((bundle / "manifest.json").read_text())
    if manifest["version"] != 1:
        raise ValueError("unsupported patch manifest version")
    patch_name = manifest.get("patch_file", "native-loading.patch")
    patch_path = PurePosixPath(patch_name)
    if patch_path.is_absolute() or len(patch_path.parts) != 1 or str(patch_path) != patch_name:
        raise ValueError("patch filename must be a single bundle-local name")
    patch_hash = hashlib.sha256((bundle / patch_name).read_bytes()).hexdigest()
    if patch_hash != manifest["patch_sha256"]:
        raise ValueError("patch bytes differ from the manifest")
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
    if head != manifest["base_commit"]:
        raise ValueError("checkout base differs; review and refresh the patch before integration")
    seen = set()
    if not manifest["files"]:
        raise ValueError("empty patch manifest")
    for entry in manifest["files"]:
        name = entry["path"]
        path = PurePosixPath(name)
        if path.is_absolute() or ".." in path.parts or str(path) != name or name in seen:
            raise ValueError(f"invalid or duplicate patch path: {name}")
        seen.add(name)
        target = repo / path
        if not target.resolve().is_relative_to(repo):
            raise ValueError(f"patch target escapes checkout: {name}")
        if target.is_symlink() or (target.exists() and not target.is_file()):
            raise ValueError(f"patch target is not a regular file: {name}")
        actual = hashlib.sha256(target.read_bytes()).hexdigest() if target.is_file() else None
        if actual != entry[f"{state}_sha256"]:
            raise ValueError(f"{state} hash mismatch: {name}")
    print(f"PASS: patch digest and {len(seen)} {state} file hashes match {repo}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo", type=Path)
    parser.add_argument("--state", choices=("before", "after"), default="before")
    parser.add_argument("--bundle", type=Path, default=BUNDLE,
                        help="bundle directory (defaults to patches/native-loading)")
    args = parser.parse_args()
    try:
        check(args.repo.resolve(), args.state, args.bundle.resolve())
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
