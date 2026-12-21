#!/usr/bin/env python3
"""Audit and model-check the supplementary structural HDL boundary contract.

This is an abstract bounded contract and mutation oracle, not implementation
refinement evidence or authority to mark a native model checked.
"""
import argparse
import json
import os
from pathlib import Path
import re
from check_allocation_contracts import run

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CATALOG = HERE / "StructuralHDL.requirements.json"
REQUIRED = {"RT-HDL-SOURCE-001", "RT-HDL-RELATION-001", "RT-HDL-CONSTRAINT-001",
            "RT-HDL-CHOICE-001"}


def audit():
    required_paths = [CATALOG, HERE / "StructuralHDL.tla", HERE / "StructuralHDL.cfg"]
    missing = [str(path.relative_to(ROOT)) for path in required_paths if not path.is_file()]
    if missing:
        raise SystemExit("Missing structural HDL contract artifacts: " + ", ".join(missing))
    catalog = json.loads(CATALOG.read_text())
    if catalog.get("schema_version") != 1 or catalog.get("implementation_coverage") != "partial":
        raise SystemExit("HDL catalog must declare version 1 and partial implementation coverage")
    if catalog.get("checked_refinement_authority") is not False:
        raise SystemExit("HDL model checking cannot grant checked implementation authority")
    entries = catalog.get("requirements", [])
    ids = [entry.get("id") for entry in entries]
    if len(ids) != len(set(ids)) or set(ids) != REQUIRED:
        raise SystemExit("HDL requirement inventory differs from the explicit boundary contract")
    source = (HERE / "StructuralHDL.tla").read_text()
    config = (HERE / "StructuralHDL.cfg").read_text()
    operators = set(re.findall(r"(?m)^([A-Za-z][A-Za-z0-9_]*)\s*==", source))
    configured = set(re.findall(r"(?m)^\s+([A-Za-z][A-Za-z0-9_]*)\s*$", config))
    for entry in entries:
        if not all(isinstance(entry.get(key), str) and entry[key].strip()
                   for key in ("id", "input_contract", "output_contract", "limitation")):
            raise SystemExit("HDL requirements need explicit input/output contracts and limits")
        invariants = entry.get("invariants", [])
        if not invariants or not set(invariants) <= operators & configured:
            raise SystemExit(f"{entry['id']}: invariant is absent or not configured")
        evidence = entry.get("rust_regressions", [])
        if not evidence:
            raise SystemExit(f"{entry['id']}: missing concrete Rust regression mapping")
        for item in evidence:
            path = ROOT / item["path"]
            function = re.escape(item["test"])
            if not path.is_file() or not re.search(r"#\[test\]\s*fn\s+" + function + r"\s*\(", path.read_text()):
                raise SystemExit(f"{entry['id']}: mapped Rust regression is absent: {item}")
    gate = (ROOT / "deploy/diag/run-tla-specs.sh").read_text()
    if '"StructuralHDL.tla StructuralHDL.cfg"' not in gate or '"$TLA_DIR/check_structural_hdl.py"' not in gate:
        raise SystemExit("Structural HDL safety and mutation checks are not both registered in the TLA gate")
    print(f"PASS structural HDL traceability: {len(entries)} partial requirements", flush=True)
    return source, config


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--audit-only", action="store_true")
    args = parser.parse_args()
    source, config = audit()
    if args.audit_only:
        return
    logs = Path(os.environ.get("TLC_META_ROOT", ROOT / "target/tlc-states"))
    logs.mkdir(parents=True, exist_ok=True)
    run("StructuralHDL", source, config, "hdl-positive-contract", logs)
    for invariant, name in [
        ("NoFeasibleAcceptance", "feasible-acceptance"),
        ("NoEndpointMutationRejection", "endpoint-mutation-rejection"),
        ("NoStaleSpecRejection", "stale-spec-rejection"),
        ("NoStaleTclRejection", "stale-tcl-rejection"),
        ("NoOutOfDomainChoiceRejection", "out-of-domain-choice-rejection"),
    ]:
        run("StructuralHDL", source, config + f"\nINVARIANT {invariant}\n",
            "hdl-witness-" + name, logs, invariant)
    mutations = [
        ("accept-all", "outcome' = Decision", "outcome' = \"accepted\"", "AcceptedRelationsExact"),
        ("reject-all", "outcome' = Decision", "outcome' = \"rejected\"", "ValidCandidateAccepted"),
        ("missing-source-binding", "IF ~SourceBound THEN", "IF FALSE THEN", "AcceptedSourcesExact"),
        ("count-only-connectivity", "candidateConnections = ExpectedConnections(capturedInputs[\"hdl\"])",
         "Cardinality(candidateConnections) = Cardinality(ExpectedConnections(capturedInputs[\"hdl\"]))", "AcceptedRelationsExact"),
        ("unchecked-choice", "/\\ candidateChoice \\in Permitted(parsedTcl)\n", "", "AcceptedChoicePermitted"),
        ("choice-from-any-revision", "candidateChoice \\in Permitted(parsedTcl)",
         "candidateChoice \\in Permitted(\"A\") \\cup Permitted(\"B\")", "AcceptedChoicePermitted"),
    ]
    for name, old, new, invariant in mutations:
        if source.count(old) != 1:
            raise SystemExit(f"Mutation {name} must apply exactly once")
        # Isolate each behavioral oracle, so a generic classification mismatch
        # cannot masquerade as acceptance of stale or wrongly wired candidates.
        mutated_config, count = re.subn(r"(?ms)^INVARIANTS\n.*?(?=^PROPERTIES)",
            f"INVARIANTS\n    TypeOK\n    {invariant}\n", config)
        if count != 1:
            raise SystemExit("Cannot isolate the mutation's configured invariant")
        run("StructuralHDL", source.replace(old, new), mutated_config,
            "hdl-mutation-" + name, logs, invariant)


if __name__ == "__main__":
    main()
