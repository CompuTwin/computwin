#!/usr/bin/env python3
"""Ensure the development query contract serves exactly the native enum vocabularies.

Each fabric-model enum that the query contract projects must serialize to the
same ordered values as its contract enum. A new native variant, a changed serde
spelling or a contract value the native model never produces fails here, so a
vocabulary change edits the contract and the native enum together (RT-ARCH-753).
"""
from pathlib import Path
import json
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
BUNDLE = ROOT / "contracts/development/v1"

# (Rust source, native enum, contract schema file, contract location)
VOCABULARIES = (
    ("crates/fabric-model/src/schema.rs", "NodeKind", "common.schema.json", "NodeKind"),
    ("crates/fabric-model/src/types.rs", "CableMedium", "common.schema.json", "CableMedium"),
    ("crates/fabric-model/src/internal_topology.rs", "ComponentKind", "common.schema.json", "ComponentKind"),
    ("crates/fabric-model/src/rack_equipment.rs", "RackEquipmentRole", "common.schema.json", "RackEquipmentRole"),
    ("crates/fabric-model/src/internal_topology.rs", "InternalPhysicalRealization", "relation.schema.json",
     "logical_internal_link.physical_realization"),
)


# Native variants the query contract deliberately does not carry, by enum, with the reason.
# An entry here is the only way a native value may be absent from the contract; the contract
# may still not carry a value the native enum lacks.
NOT_SERVED = {
    "RackEquipmentRole": {
        # RT-ARCH-814 step 4b.3g: a module tray is rack equipment in the model, but dev-context
        # serves it as node_kind=tray and writes no equipment_role for it
        # (crates/fabric-dev-context/src/projection.rs, EntityRecord::RackEquipment).
        "module_tray": "served as node_kind=tray; carries module_positions instead of equipment_role",
    },
}


def snake_case(name):
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def native_variants(source_root, path, name):
    source = (source_root / path).read_text()
    head, separator, rest = source.partition(f"pub enum {name} {{")
    if not separator:
        raise ValueError(f"{name} not found in {path}")
    attributes = head[head.rfind("\n\n"):]
    if '#[serde(rename_all = "snake_case")]' not in attributes:
        raise ValueError(f"{name} changed serialization: rename_all snake_case is missing")
    body = rest.split("}", 1)[0]
    body = re.sub(r"///[^\n]*", "", body)
    # Aliases widen what the native decoder accepts; they do not change output.
    body = re.sub(r"#\[serde\(alias\s*=\s*\"[^\"]+\"\)\]", "", body)
    variants = []
    for line in body.splitlines():
        if not line.strip():
            continue
        match = re.fullmatch(r"\s*([A-Za-z][A-Za-z0-9]*),\s*", line)
        if not match:
            raise ValueError(f"{name} changed serialization: {line.strip()}")
        variants.append(snake_case(match[1]))
    return variants


def contract_values(bundle, schema, location):
    document = json.loads((bundle / schema).read_text())
    if schema == "common.schema.json":
        return document["$defs"][location]["enum"]
    kind, field = location.split(".")
    branches = [branch for branch in document["oneOf"] if branch["properties"]["kind"].get("const") == kind]
    if len(branches) != 1:
        raise ValueError(f"{location}: expected one {kind} relation branch")
    value = branches[0]["properties"][field]
    return value["enum"] if "enum" in value else [value["const"]]


def check_native_vocabularies(bundle=BUNDLE, source_root=ROOT):
    bundle, source_root = Path(bundle), Path(source_root)
    definitions = json.loads((bundle / "common.schema.json").read_text())["$defs"]
    ancestry_kind = definitions["HierarchyAncestryProperty"]["oneOf"][0]["properties"]["value"]["items"]["properties"]["kind"]
    if ancestry_kind != {"$ref": "#/$defs/NodeKind"}:
        raise ValueError("hierarchy ancestry must use the canonical NodeKind contract")
    failures, counts = [], {}
    for path, name, schema, location in VOCABULARIES:
        native = [value for value in native_variants(source_root, path, name)
                  if value not in NOT_SERVED.get(name, {})]
        public = contract_values(bundle, schema, location)
        counts[name] = len(native)
        if native != public:
            missing = [value for value in native if value not in public]
            extra = [value for value in public if value not in native]
            failures.append(
                f"{name} differs from {bundle.name} {schema}#{location}: "
                f"missing={missing} (extra native values the contract cannot carry), "
                f"extra={extra} (contract values the native model never produces)"
                + ("" if missing or extra else f"; order differs: native={native} contract={public}")
            )
    if failures:
        raise ValueError("native vocabulary drift; edit the contract and the native enum together:\n" + "\n".join(failures))
    return counts


if __name__ == "__main__":
    try:
        counts = check_native_vocabularies(Path(sys.argv[1]) if len(sys.argv) > 1 else BUNDLE)
    except ValueError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        sys.exit(1)
    print("PASS: " + ", ".join(f"{name} {count}" for name, count in counts.items()) + " exact serialized values")
