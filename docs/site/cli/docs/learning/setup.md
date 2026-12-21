# Set up the CLI

**Already have a matching CLI and a saved model?**
[Query that target directly](coding-agent.md#use-your-own-target). Keep
`model.sqlite` and its trust files together.

## Install the Apple Silicon preview

On macOS 14 or later with [Homebrew](https://brew.sh/), install the
[prebuilt CLI](https://github.com/CompuTwin/computwin/releases/tag/v0.2.0-preview.2).
The preview includes the CLI, designs, libraries and specifications.
The [nine runnable examples](runnable-examples.md) use Python 3.9 or later
with its standard library. You can also use the CLI directly without Python.

```sh
brew install computwin/tap/computwin
export PATH="$(brew --prefix computwin)/bin:$PATH"
computwin --version
```

[Trace the first connection](https://computwin.org/#get-started) or
[follow the request and reply](coding-agent.md#trace-a-byte-on-a-circuit-board).

## Upgrade the preview

If you already installed the preview, update the tap and upgrade the formula.

```sh
brew update
brew upgrade computwin/tap/computwin
"$(brew --prefix computwin)/bin/computwin" --version
```

Expect `0.2.0-preview.2` or later for the example runner and JSON failure
reports. If a valid new model looks incomplete or the shell asks for
`system-model.json`, check for an older executable.

```sh
command -v computwin
computwin --version
"$(brew --prefix computwin)/bin/computwin" --version
```

Use the explicit path from the last line or put the Homebrew directory first
in this shell with `export PATH="$(brew --prefix computwin)/bin:$PATH"`.
Give your agent the same executable and the full graph path. No other
installation needs to be removed.

## Build the current CLI

Use the CLI and examples from one revision. These steps assume
a [CompuTwin checkout](https://github.com/CompuTwin/computwin) on Linux x86-64
or macOS arm64. Open a terminal at the repository root. Run the commands in
the same shell so the tools stay on `PATH`.

The checkout pins Rust in `rust-toolchain.toml`. Use rustup to select it.
The CLI embeds Yosys and Tcl. The first build needs network access to
download dependencies and verified sources, plus these local tools.

- A C++20 compiler, Make, Clang and libclang, Z3 development files and `curl`.
- CMake 3.28+, Ninja, bison 3.6+ and upstream flex 2.6+. On macOS put upstream
  flex and bison ahead of the system versions. See the
  [toolchain notes](https://github.com/CompuTwin/computwin/blob/main/tools/verilog/README.md)
  for tested versions.

The [first board trace](coding-agent.md#trace-a-byte-on-a-circuit-board)
uses only the CLI. For Python client examples and development tool setup,
use Python 3.12 or later as `python3` and the client from this checkout.

```sh
rustup show active-toolchain
cargo build --locked -p fabric-cli --bin computwin
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
command -v computwin
computwin target --help
```

Check that the printed path names the binary you just built. If you already
have a compatible saved model, you can now [query it with your coding agent](coding-agent.md#use-your-own-target).
You can leave the hardware design sources and authoring tools on the machine
that produced the model.

## Run the examples

The CLI can build the starter designs with its embedded tools. Leave
`COMPUTWIN_YOSYS` unset to use the embedded fallback for Verilog elaboration.

- [Write code with your agent](coding-agent.md) using the connections in a saved target.
- [Build and inspect a system](getting-started.md) starting with a small fabric.

## Run native development checks

The repository's HDL checks also require a separate pinned toolchain.
The installer downloads verified sources and compiles Yosys. Use a fresh
directory or point `PATH` at a matching installation and run only the check.

```sh
python3 --version
tools_dir=$(mktemp -d /tmp/computwin-tools.XXXXXX)
python3 tools/verilog/install.py --output "$tools_dir/hdl"
export PATH="$tools_dir/hdl/bin:$PATH"
python3 tools/verilog/check_toolchain.py
```

The check prints a JSON record with the selected platform, tool directory and
Yosys version. The temporary installation lasts until that directory is
removed. In a new terminal, restore both `PATH` entries. If an agent opens its
own shell, give it the absolute CLI path from `command -v computwin`.

## If the manifest is rejected

An `unsupported design manifest format` error often means the executable and
design come from different revisions. Check `command -v computwin` and rebuild
from this checkout. Keep format identifiers intact. For a historical
[prerelease](https://github.com/CompuTwin/computwin/blob/main/docs/install.md#development-prereleases-from-github-releases),
use the examples inside its own `share/computwin` directory. Older packages
can produce a different saved model format.
