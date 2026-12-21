#!/usr/bin/env bash
# From the repository root on Apple silicon, with the pinned Rust toolchain.
set -euo pipefail
version="$1"
target=aarch64-apple-darwin
export COMPUTWIN_RELEASE_VERSION="$version" MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export COMPUTWIN_NATIVE_CACHE_DIR="$RUNNER_TEMP/computwin-native"
export COMPUTWIN_BUILD_JOBS=3
export PATH="$(brew --prefix bison)/bin:$(brew --prefix flex)/bin:$PATH"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/build/src"
export CFLAGS="-ffile-prefix-map=$HOME=/build -ffile-prefix-map=$PWD=/build/src"
export CXXFLAGS="$CFLAGS"
export PYTHONDONTWRITEBYTECODE=1
SOURCE_DATE_EPOCH=$(git show -s --format=%ct HEAD)
export SOURCE_DATE_EPOCH

cargo build --locked --release --target "$target" -p fabric-cli --bin computwin
python3 scripts/distribution/package.py "$version" "target/$target/release/computwin" dist

# Exercise a fresh extraction, including the bundled data, away from the source tree.
bundle="computwin-$version-$target"
scratch=$(mktemp -d)
(
    cd dist
    shasum -a 256 -c ./*.sha256
    unzip -tq "computwin-examples-$version.zip"
    tar -xzf "$bundle.tar.gz" -C "$scratch"
)
cli="$scratch/$bundle/bin/computwin"
codesign --verify --strict "$cli"
python3 crates/fabric-cli/tests/import_kit.py "$cli"
(
    cd "$scratch"
    unset COMPUTWIN_SHARE COMPUTWIN_BIN
    python3 "$bundle/share/computwin/examples/quickstart/run.py" board --json
    "$cli" init fabric
    "$cli" build fabric/design.v --require-checked -o fabric.graph
    "$cli" target brief fabric.graph
)
