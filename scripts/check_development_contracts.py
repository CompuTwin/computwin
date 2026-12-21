#!/usr/bin/env python3
"""Validate the partial development contract and its byte-pinned fixture bundle.

Schema references resolve only through the local registry. This is a contract
check, not a native resolver, MCP integration test, or cross-language parity test.
"""

import argparse
from decimal import Decimal
import hashlib
import json
import math
from pathlib import Path
import sys

from development_contract_semantics import semantic_errors
from check_native_vocabularies import check_native_vocabularies


ROOT = Path(__file__).resolve().parents[1]
BUNDLE = ROOT / "contracts/development/v1"
TOOLS = {
    "computwin_capabilities": "capabilities",
    "computwin_resolve_machine": "resolve",
    "computwin_list_components": "list-components",
    "computwin_list_dependencies": "list-dependencies",
    "computwin_inspect_component": "inspect",
    "computwin_query_connections": "connections",
    "computwin_validate_machine": "validate",
    "computwin_release_machine": "release",
}
SCHEMAS = (
    "common.schema.json",
    "entity-ref.schema.json",
    "entity.schema.json",
    "relation.schema.json",
    "dependency.schema.json",
    # Target documents: describe, brief and the export/evidence receipts.
    "target-description.schema.json",
    "target-brief.schema.json",
    "target-export-receipt.schema.json",
    "target-evidence-receipt.schema.json",
) + tuple(f"{stem}.{direction}.schema.json" for stem in TOOLS.values() for direction in ("request", "response"))
FIXTURES = ("fixtures/cases.json", "fixtures/machine-tools.json")
CONTRACT_VERSION = 1
BASE_ID = "https://computwin.invalid/contracts/development/v1/"
DRAFT = "https://json-schema.org/draft/2020-12/schema"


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
    # Preserve fractions during schema validation, including values too small
    # for f64. JSON Schema treats exactly integral spellings like 1e2 as integers.
    return int(value) if value == value.to_integral_value() else value


def decode(text):
    return json.loads(
        text, object_pairs_hook=unique_object,
        parse_constant=reject_constant, parse_float=exact_number,
    )


def read(path):
    return decode(path.read_text())


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def manifest(directory):
    paths = sorted(
        path for path in directory.rglob("*")
        if path.is_file() and path != directory / "bundle.manifest.json"
    )
    files = {path.relative_to(directory).as_posix(): digest(path.read_bytes()) for path in paths}
    canonical = json.dumps(files, sort_keys=True, separators=(",", ":")).encode()
    return {
        "bundle_version": 1,
        "contract_version": read(directory / "tools.json")["contract_version"],
        "stage": "partial",
        "files": files,
        "bundle_sha256": digest(canonical),
    }


def check(directory, update_manifest=False):
    check_native_vocabularies(directory)
    for name in (*SCHEMAS, *FIXTURES, "tools.json", "defaults.json", "semantics.md", "requirements.txt", "README.md"):
        require((directory / name).is_file(), f"missing contract artifact: {name}")

    from jsonschema import Draft202012Validator
    from referencing import Registry, Resource

    require(
        {p.name for p in directory.glob("*.schema.json")} == set(SCHEMAS),
        "unregistered schema: update the checker when extending this partial bundle",
    )
    schemas = {name: read(directory / name) for name in SCHEMAS}
    resources = []
    for name, schema in schemas.items():
        require(schema.get("$schema") == DRAFT, f"wrong schema dialect: {name}")
        require(schema.get("$id") == BASE_ID + name, f"wrong schema identity: {name}")
        Draft202012Validator.check_schema(schema)
        resources.append((schema["$id"], Resource.from_contents(schema)))
    # A Registry without a retrieval callback never fetches remote schema URLs.
    registry = Registry().with_resources(resources)
    validator = Draft202012Validator({}, registry=registry)

    # Resolve every reference even when a particular fixture misses that branch.
    def references(value):
        if isinstance(value, dict):
            if "$ref" in value:
                yield value["$ref"]
            for child in value.values():
                yield from references(child)
        elif isinstance(value, list):
            for child in value:
                yield from references(child)

    for name, schema in schemas.items():
        for reference in references(schema):
            registry.resolver(BASE_ID + name).lookup(reference)

    catalog = read(directory / "tools.json")
    require(
        catalog["contract_version"] == CONTRACT_VERSION,
        f"unsupported tool catalog format: found {catalog['contract_version']}, accepted {CONTRACT_VERSION}",
    )
    require(len(catalog["tools"]) == len(TOOLS), "tool catalog is incomplete or duplicated")
    require({tool["name"] for tool in catalog["tools"]} == set(TOOLS), "tool catalog names differ from the contract")
    for tool in catalog["tools"]:
        stem = TOOLS[tool["name"]]
        require(tool["input_schema"] == f"{stem}.request.schema.json", "wrong tool input schema")
        require(tool["output_schema"] == f"{stem}.response.schema.json", "wrong tool output schema")
        require(bool(tool["description"].strip()), "tool description is empty")
        require(tool["annotations"] == {
            "readOnlyHint": True, "destructiveHint": False,
            "idempotentHint": stem != "resolve", "openWorldHint": False,
        }, "tool annotations differ from the contract semantics")
    defaults = read(directory / "defaults.json")
    require(validator.evolve(schema={"$ref": BASE_ID + "common.schema.json#/$defs/Limits"}).is_valid(defaults), "invalid operational defaults")
    require(not semantic_errors(defaults, "common.schema.json#/$defs/Limits"), "inconsistent operational defaults")

    cases = [case for fixture in FIXTURES for case in read(directory / fixture)]
    require(isinstance(cases, list) and cases, "empty contract fixture corpus")
    ids, outcomes = set(), set()
    for case in cases:
        require(case["id"] not in ids, f"duplicate contract case: {case['id']}")
        ids.add(case["id"])
        require(type(case["valid"]) is bool, f"expected a boolean verdict: {case['id']}")
        require(bool(case.get("reason")), f"case lacks rationale: {case['id']}")
        reference = case["schema"]
        require(reference.split("#")[0] in schemas, f"unknown fixture schema: {reference}")
        require(("value" in case) != ("json" in case), f"case needs value or raw JSON: {case['id']}")
        context = case.get("context", {})
        if "request" in context:
            request_schema = reference.replace(".response.schema.json", ".request.schema.json")
            require(request_schema != reference, f"request context requires a response case: {case['id']}")
            require(validator.evolve(schema={"$ref": BASE_ID + request_schema}).is_valid(context["request"]), f"fixture request context is malformed: {case['id']}")
        require(context.get("resource_policy", "enforced") in ("enforced", "report_only"), f"fixture resource policy is unknown: {case['id']}")
        if "limits" in context:
            require(validator.evolve(schema={"$ref": BASE_ID + "common.schema.json#/$defs/Limits"}).is_valid(context["limits"]), f"fixture limits are malformed: {case['id']}")
            require(not semantic_errors(context["limits"], "common.schema.json#/$defs/Limits"), f"fixture limits conflict: {case['id']}")
        try:
            instance = decode(case["json"]) if "json" in case else case["value"]
        except ValueError:
            valid, failure_stage = False, "decode"
        else:
            valid = validator.evolve(schema={"$ref": BASE_ID + reference}).is_valid(instance)
            failure_stage = "schema"
            if valid:
                valid = not semantic_errors(instance, reference, context)
                failure_stage = "semantic"
        require(valid == case["valid"], f"unexpected validation verdict: {case['id']} (expected {case['valid']}, got {valid})")
        if not valid and "failure_stage" in case:
            require(failure_stage == case["failure_stage"], f"case failed at the wrong layer: {case['id']} ({failure_stage})")
        outcomes.add((reference.split("#")[0], valid))
    for name in SCHEMAS:
        require((name, True) in outcomes and (name, False) in outcomes, f"missing positive/negative coverage: {name}")

    expected = manifest(directory)
    manifest_path = directory / "bundle.manifest.json"
    if update_manifest:
        manifest_path.write_text(json.dumps(expected, indent=2) + "\n")
    else:
        require(manifest_path.is_file(), "missing bundle manifest; run --update-manifest after reviewing changes")
        require(read(manifest_path) == expected, "contract bundle drift: review changes, then run --update-manifest")
    print(f"PASS: {len(TOOLS)} tool contracts, {len(SCHEMAS)} schemas, {len(cases)} contract cases, local references, exact bundle fingerprint")
    print("Scope: independent payload oracle; run the Rust/TypeScript decoder suites separately.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, default=BUNDLE)
    parser.add_argument("--update-manifest", action="store_true", help="record hashes only after schema and fixture validation passes")
    args = parser.parse_args()
    try:
        check(args.bundle, args.update_manifest)
    except ImportError as exc:
        print(f"FAIL: install contracts/development/v1/requirements.txt in a virtual environment: {exc}", file=sys.stderr)
        return 1
    except Exception as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
