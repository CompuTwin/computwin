SHELL := /bin/bash

REPO_ROOT := $(abspath ..)
CLI ?= cargo run --quiet -p fabric-cli --

.PHONY: all validate validate-native

all: validate-native

validate: validate-native

validate-native:
	@cd "$(REPO_ROOT)" && python3 scripts/validate_native_examples.py -- $(CLI)
