#!/usr/bin/env bash
# Provide the web export used by the isolated extension-package tests on Linux CI.
set -euo pipefail
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
version=4.7.2
release="https://github.com/godotengine/godot-builds/releases/download/$version-stable"
fetch() {
    curl --fail --location --silent --show-error --retry 3 "$release/$1" -o "$scratch/$1"
    (cd "$scratch" && echo "$2  $1" | sha256sum --check)
}

godot=$(command -v godot || true)
if [[ -z "$godot" || $("$godot" --version) != "$version.stable."* ]]; then
    binary="Godot_v$version-stable_linux.x86_64"
    fetch "$binary.zip" cadd3204e728a35d3f13adb7fd0d7902636b79f6b95c40c265eb73b6c35329e4
    unzip -q "$scratch/$binary.zip" "$binary" -d "$scratch"
    godot="$scratch/$binary"
fi
templates="Godot_v$version-stable_export_templates.tpz"
fetch "$templates" f298490b8d44d934be425a5a65a51bf15f422428b229a06a6e11d9ffea248011
unzip -p "$scratch/$templates" templates/web_nothreads_release.zip >"$scratch/web.zip"
python3 scripts/desktop/export_web.py --godot "$godot" --template "$scratch/web.zip"
