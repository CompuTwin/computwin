# Build and check a source distribution. See docs/site/cli/docs/learning/setup.md.
COMPUTWIN_BIN ?= $(CURDIR)/target/debug/computwin
export COMPUTWIN_BIN
.PHONY: build test test-native test-riscv-life test-riscv-life-unit test-rtl test-clients guide

build:
	cargo build --locked -p fabric-cli --bin computwin

test: test-native test-clients

test-native:
	cargo test --locked --workspace

test-riscv-life-unit:
	python3 examples/workloads/riscv-life/check.py unit
	node tests/workloads/riscv_life/test_viewer.mjs
	node tests/workloads/riscv_life/test_capture_writer.mjs

test-riscv-life: build
	npm run build:core
	python3 -m unittest discover -s tests/workloads/riscv_life -p 'test_*.py' -v
	node tests/workloads/riscv_life/test_viewer.mjs
	node tests/workloads/riscv_life/test_capture_writer.mjs

test-rtl:
	python3 examples/workloads/riscv-life/check_rtl.py --output "$$(mktemp -d)/simulation"

test-clients:
	npm test

guide:
	python3 -m mkdocs build --strict -f docs/site/cli/mkdocs.yml -d /tmp/computwin-cli-guide
