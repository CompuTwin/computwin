#!/usr/bin/env python3
"""Check application contracts and independent fixtures using local schemas only.

This is a Python contract oracle, not an editor, language parser, or native
hardware resolver. Runtime and Rust/TypeScript agreement are separate gates.
"""

import argparse
from decimal import Decimal
import hashlib
import json
import math
from pathlib import Path
import sys


ROOT = Path(__file__).resolve().parents[1]
BUNDLE = ROOT / "contracts/memdev/v1"
UPSTREAM = ROOT / "contracts/development/v1"
MACHINE_BASE = "https://computwin.invalid/contracts/development/v1/"
APPLICATION_BASE = "https://computwin.invalid/contracts/memdev/v1/"
CONTRACT_VERSION = 1


def application_identity(directory: Path):
    if directory.name == "v1":
        return APPLICATION_BASE, CONTRACT_VERSION
    raise ValueError(f"unsupported application bundle format: found {directory.name}, accepted v1")


DRAFT = "https://json-schema.org/draft/2020-12/schema"
SCHEMAS = (
    "common.schema.json", "manifest.schema.json", "intent.schema.json",
    "code-context.request.schema.json", "code-context.response.schema.json",
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate JSON key: {key}")
        result[key] = value
    return result


def reject_constant(value):
    raise ValueError(f"non-finite JSON number: {value}")


def exact_number(token):
    value = Decimal(token)
    require(math.isfinite(float(value)), f"floating-point overflow: {token}")
    return int(value) if value == value.to_integral_value() else value


def decode(text):
    return json.loads(text, object_pairs_hook=unique_object,
                      parse_constant=reject_constant, parse_float=exact_number)


def read(path):
    return decode(path.read_text(encoding="utf-8"))


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def file_hashes(directory, excluded=()):
    files = {}
    for path in sorted(directory.rglob("*")):
        require(not path.is_symlink(), f"bundle symlink: {path}")
        if path.is_file() and path.relative_to(directory).as_posix() not in excluded:
            files[path.relative_to(directory).as_posix()] = digest(path.read_bytes())
    return files


def fingerprint(files):
    return digest(json.dumps(files, sort_keys=True, separators=(",", ":")).encode())


def check_upstream(directory):
    manifest = read(directory / "bundle.manifest.json")
    require(
        manifest["bundle_version"] == 1 and manifest["contract_version"] == CONTRACT_VERSION,
        f"unsupported machine contract format: found {manifest['contract_version']}, accepted {CONTRACT_VERSION}",
    )
    files = file_hashes(directory, ("bundle.manifest.json",))
    require(manifest["files"] == files, "CompuTwin file inventory/hash drift")
    require(manifest["bundle_sha256"] == fingerprint(files), "CompuTwin fingerprint drift")
    return manifest["bundle_sha256"]


def references(value):
    if isinstance(value, dict):
        if "$ref" in value:
            yield value["$ref"]
        for child in value.values():
            yield from references(child)
    elif isinstance(value, list):
        for child in value:
            yield from references(child)


def check(directory, upstream, update_manifest=False):
    base, contract_version = application_identity(directory)
    for name in (*SCHEMAS, "fixtures/cases.json", "README.md", "semantics.md", "tools.json", "defaults.json"):
        require((directory / name).is_file(), f"missing contract artifact: {name}")

    from jsonschema import Draft202012Validator
    from referencing import Registry, Resource
    from memdev_contract_semantics import semantic_errors

    upstream_hash = check_upstream(upstream)
    require({p.name for p in directory.glob("*.schema.json")} == set(SCHEMAS), "unregistered application schema")
    schemas = {}
    for location, location_base in ((directory, base), (upstream, MACHINE_BASE)):
        for path in sorted(location.glob("*.schema.json")):
            schema = read(path)
            require(schema.get("$id") == location_base + path.name, f"wrong schema identity: {path}")
            require(schema.get("$schema") == DRAFT, f"wrong schema dialect: {path}")
            Draft202012Validator.check_schema(schema)
            schemas[schema["$id"]] = schema
    registry = Registry().with_resources((key, Resource.from_contents(value)) for key, value in schemas.items())
    validator = Draft202012Validator({}, registry=registry)
    for key, schema in schemas.items():
        for reference in references(schema):
            registry.resolver(key).lookup(reference)

    def errors(value, reference, context=None):
        failures = list(validator.evolve(schema={"$ref": base + reference}).iter_errors(value))
        if failures:
            return "schema", [failure.message for failure in failures]
        return "semantic", semantic_errors(value, reference, context or {})

    defaults = read(directory / "defaults.json")
    require(not errors(defaults, "common.schema.json#/$defs/Limits")[1], "invalid context limits")
    catalog = read(directory / "tools.json")
    require(catalog == {
        "contract_version": contract_version,
        "tools": [{
            "name": "memdev_get_code_context",
            "description": "Read current source intent and exact architecture bindings for an explicit file and profile.",
            "input_schema": "code-context.request.schema.json",
            "output_schema": "code-context.response.schema.json",
            "annotations": {"readOnlyHint": True, "destructiveHint": False, "idempotentHint": True, "openWorldHint": False},
        }],
    }, "editor tool catalog differs from contract")
    cases = read(directory / "fixtures/cases.json")
    require(isinstance(cases, list) and cases, "empty application fixture corpus")
    ids, outcomes = set(), set()
    for case in cases:
        name, reference = case["id"], case["schema"]
        require(name not in ids, f"duplicate fixture ID: {name}")
        ids.add(name)
        require(reference.split("#")[0] in SCHEMAS, f"unknown fixture schema: {reference}")
        require(type(case["valid"]) is bool and bool(case.get("reason")), f"missing verdict/rationale: {name}")
        require(("value" in case) != ("json" in case), f"case needs value or raw JSON: {name}")
        context = case.get("context", {})
        require(set(context) <= {"request", "limits"}, f"unknown fixture context: {name}")
        require("request" not in context or reference == "code-context.response.schema.json", f"request context requires a response case: {name}")
        for field, schema in (("request", "code-context.request.schema.json"), ("limits", "common.schema.json#/$defs/Limits")):
            if field in context:
                require(not errors(context[field], schema)[1], f"invalid fixture {field}: {name}")
        try:
            value = decode(case["json"]) if "json" in case else case["value"]
        except ValueError as exc:
            stage, failures = "decode", [str(exc)]
        else:
            stage, failures = errors(value, reference, context)
        valid = not failures
        require(valid == case["valid"], f"unexpected verdict: {name}; expected {case['valid']}, got {valid}: {failures[:3]}")
        if not valid:
            require(case.get("failure_stage") == stage, f"wrong/missing failure layer: {name} ({stage})")
        outcomes.add((reference.split("#")[0], valid))
    for name in SCHEMAS:
        require((name, True) in outcomes and (name, False) in outcomes, f"missing positive/negative coverage: {name}")

    files = file_hashes(directory, ("bundle.manifest.json",))
    expected = {"bundle_version": 1, "contract_version": contract_version, "stage": "partial",
                "upstream_bundle_sha256": upstream_hash, "files": files,
                "bundle_sha256": fingerprint(files)}
    path = directory / "bundle.manifest.json"
    if update_manifest:
        path.write_text(json.dumps(expected, indent=2) + "\n", encoding="utf-8")
    else:
        require(path.is_file(), "missing application bundle manifest; review then run --update-manifest")
        require(read(path) == expected, "application bundle drift; review then run --update-manifest")
    print(f"PASS: {len(SCHEMAS)} application schemas, {len(cases)} contract cases, local references, exact bundle fingerprints")
    print("Scope: partial F01 contract; native role resolution, editor freshness and language extraction remain pending.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, default=BUNDLE)
    parser.add_argument("--upstream", type=Path, default=UPSTREAM)
    parser.add_argument("--update-manifest", action="store_true")
    args = parser.parse_args()
    try:
        check(args.bundle, args.upstream, args.update_manifest)
    except ImportError as exc:
        print(f"FAIL: use a virtual environment with contracts/development/v1/requirements.txt: {exc}", file=sys.stderr)
        return 1
    except Exception as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
