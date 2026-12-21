#!/usr/bin/env python3
"""Validate the CompuTwin formal PRD's closed-loop traceability catalog.

The ordinary mode validates the oracle itself: every formal requirement must
have a construction contract, a requirement-specific TLA+ obligation, and
concrete repository evidence. ``--run-mapped-tests`` executes the exact test
commands attached to implemented requirements and separate native successors.
``--require-conformance`` also
fails while any requirement is explicitly marked partial/gap.

The checker intentionally uses only the Python standard library.  It is part
of the TLA gate, so relying on a project-specific Python environment would
make the oracle weaker than the repository it is meant to check.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import re
import shlex
import subprocess
import sys
import time
import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Any


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE))

import generate_requirements as generator  # noqa: E402
TLA = HERE / "CompuTwinPRD.tla"
CFG = HERE / "CompuTwinPRD.cfg"
CATALOG = HERE / "requirements.json"
FINDINGS = HERE / "findings.md"
PRD_DOC = HERE / "PRD.md"

REQUIREMENT_ID_PATTERN = r"RT-PRD-[A-Z]+-[0-9]{3}"
REQUIREMENT_RE = re.compile(rf'"({REQUIREMENT_ID_PATTERN})"')
FINDING_REQUIREMENT_RE = re.compile(rf"\b({REQUIREMENT_ID_PATTERN})\b")
OPERATOR_RE = re.compile(r"(?m)^([A-Za-z][A-Za-z0-9_]*)(?:\([^)\n]*\))?\s*==")
# Top-level module units that also terminate the preceding operator body.
UNIT_BOUNDARY_RE = re.compile(
    r"(?m)^(?:[A-Za-z][A-Za-z0-9_]*(?:\([^)\n]*\))?\s*==|ASSUME\b|RECURSIVE\b|"
    r"VARIABLES?\b|CONSTANTS?\b|={4,})"
)
IDENTIFIER_RE = re.compile(r"^[A-Za-z][A-Za-z0-9_]*$")
TEST_MARKER_RE = re.compile(
    r"#\s*\[(?:(?:[A-Za-z_][A-Za-z0-9_]*::)?test)(?:\([^]]*\))?\]"
    r"|\bproptest!\s*\{"
    r"|(?:^|[^A-Za-z0-9_])(?:it|test|describe)\s*\(",
    re.MULTILINE,
)

CFG_SECTIONS = {
    "SPECIFICATION",
    "INIT",
    "NEXT",
    "CONSTANT",
    "CONSTANTS",
    "INVARIANT",
    "INVARIANTS",
    "PROPERTY",
    "PROPERTIES",
    "CONSTRAINT",
    "CONSTRAINTS",
    "ACTION_CONSTRAINT",
    "ACTION_CONSTRAINTS",
    "SYMMETRY",
    "VIEW",
    "CHECK_DEADLOCK",
    "POSTCONDITION",
    "ALIAS",
}
GENERIC_FORMAL_OPERATORS = {
    "TypeOK",
    "CandidateValidationSeparation",
    "ConstructibleOracle",
    "OperationalOutputsAreValidatedAndBound",
}
TOP_LEVEL_FIELDS = {"schema_version", "validation_commands", "requirements", "native_successors"}
REQUIRED_REQUIREMENT_FIELDS = {
    "id",
    "title",
    "input_contract",
    "transition",
    "output_contract",
    "rejection",
    "status",
    "formal_invariants",
    "source_evidence",
    "validation_evidence",
}
ALLOWED_REQUIREMENT_FIELDS = REQUIRED_REQUIREMENT_FIELDS | {"finding"}
EVIDENCE_FIELDS = {"path", "contains"}
UNRESOLVED_FINDINGS_END = "## Resolved during this audit"
INVENTORY_START = "<!-- REQUIREMENT-INVENTORY:START -->"
INVENTORY_END = "<!-- REQUIREMENT-INVENTORY:END -->"


@dataclass(frozen=True)
class CargoTestCommand:
    command: str
    package: str
    target: str | None
    name_filter: str | None
    include_ignored: bool = False


def fail(messages: list[str], message: str) -> None:
    messages.append(message)


def reject_duplicate_json_keys(pairs: list[tuple[str, object]]) -> dict[str, object]:
    result: dict[str, object] = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def parse_cfg_sections(body: str) -> dict[str, set[str]]:
    """Return configured invariant/property symbols without section bleed.

    TLC config sections continue until the next top-level keyword.  In
    particular, PROPERTIES must end INVARIANTS; treating the rest of the file
    as invariants makes a liveness property look like a safety check.
    """

    result = {"invariants": set(), "properties": set()}
    active: str | None = None
    for line_number, raw_line in enumerate(body.splitlines(), start=1):
        line = raw_line.split("\\*", 1)[0].strip()
        if not line:
            continue
        first, _, remainder = line.partition(" ")
        keyword = first.upper()
        if keyword in CFG_SECTIONS:
            if keyword in {"INVARIANT", "INVARIANTS"}:
                active = "invariants"
            elif keyword in {"PROPERTY", "PROPERTIES"}:
                active = "properties"
            else:
                active = None
            line = remainder.strip()
            if not line:
                continue
        if active is None:
            continue
        # This oracle intentionally permits one configured operator per line.
        # It prevents silently accepting expressions or accidental CFG syntax.
        if not IDENTIFIER_RE.fullmatch(line):
            raise ValueError(
                f"CompuTwinPRD.cfg:{line_number}: {active} entry must be one operator name"
            )
        result[active].add(line)
    return result


def tla_operator_bodies(body: str) -> dict[str, str]:
    """Return each top-level operator's body, ending at the next module unit."""

    boundaries = [match.start() for match in UNIT_BOUNDARY_RE.finditer(body)]
    result: dict[str, str] = {}
    for match in OPERATOR_RE.finditer(body):
        end = next((start for start in boundaries if start > match.start()), len(body))
        result[match.group(1)] = body[match.end() : end]
    return result


def normalized_operator_body(body: str) -> str:
    """Strip TLA comments and whitespace so equal meanings compare equal."""

    without_block = re.sub(r"\(\*.*?\*\)", " ", body, flags=re.DOTALL)
    without_line = re.sub(r"\\\*[^\n]*", " ", without_block)
    return " ".join(without_line.split())


def parse_requirement_obligation(tla_body: str) -> dict[str, set[str]]:
    """Parse the executable ``RequirementObligation`` dispatch.

    Each arm must be a plain conjunction of operator names. The result is
    compared with the advertised ``RequirementInvariantMap`` so a changed
    executable arm cannot hide behind matching string names.
    """

    body = tla_operator_bodies(tla_body).get("RequirementObligation")
    if body is None:
        return {}
    text = normalized_operator_body(body)
    arms = re.split(r"\s*(?:CASE|\[\])\s+", text)
    result: dict[str, set[str]] = {}
    for arm in arms:
        if not arm:
            continue
        match = re.fullmatch(rf'id\s*=\s*"({REQUIREMENT_ID_PATTERN})"\s*->\s*(.+)', arm)
        if match is None:
            raise ValueError(f"RequirementObligation arm is not an exact id dispatch: {arm!r}")
        requirement_id, expression = match.groups()
        conjuncts = [item.strip() for item in expression.split("/\\")]
        if any(not IDENTIFIER_RE.fullmatch(item) for item in conjuncts):
            raise ValueError(
                f"RequirementObligation arm for {requirement_id} is not a conjunction of operator names"
            )
        if requirement_id in result:
            raise ValueError(f"duplicate RequirementObligation arm for {requirement_id}")
        result[requirement_id] = set(conjuncts)
    return result


def parse_requirement_invariant_map(tla_body: str) -> dict[str, set[str]]:
    """Parse the explicit requirement-to-operator map from the TLA module.

    CompuTwinPRD.tla keeps this mapping in a deliberately regular CASE table:
    each arm begins with ``id = "RT-PRD-..."`` and returns a set of quoted
    operator names.  The names are checked against real configured operators
    below.  ConstructibleOracle must consume this table in the TLA model; this
    parser alone is not treated as semantic evidence.
    """

    bodies = tla_operator_bodies(tla_body)
    body = bodies.get("RequirementInvariantMap")
    if body is None:
        return {}
    result: dict[str, set[str]] = {}
    arm_re = re.compile(
        rf'id\s*=\s*"({REQUIREMENT_ID_PATTERN})"\s*->\s*\{{([^}}]*)\}}',
        re.DOTALL,
    )
    for match in arm_re.finditer(body):
        requirement_id = match.group(1)
        operators = set(re.findall(r'"([A-Za-z][A-Za-z0-9_]*)"', match.group(2)))
        if requirement_id in result:
            raise ValueError(f"duplicate RequirementInvariantMap arm for {requirement_id}")
        result[requirement_id] = operators
    return result


def parse_normative_requirement_inventory(prd_body: str) -> list[str]:
    if prd_body.count(INVENTORY_START) != 1 or prd_body.count(INVENTORY_END) != 1:
        raise ValueError("PRD.md must contain exactly one normative requirement inventory")
    before_end, separator, _ = prd_body.partition(INVENTORY_END)
    before_start, start_separator, inventory = before_end.partition(INVENTORY_START)
    del before_start
    if not separator or not start_separator:
        raise ValueError("PRD.md requirement inventory markers are missing or reversed")
    ids = FINDING_REQUIREMENT_RE.findall(inventory)
    if not ids:
        raise ValueError("PRD.md normative requirement inventory is empty")
    duplicates = sorted({requirement_id for requirement_id in ids if ids.count(requirement_id) > 1})
    if duplicates:
        raise ValueError(f"PRD.md normative requirement inventory has duplicates: {duplicates}")
    return ids


def repository_path(path_text: str) -> Path | None:
    if not path_text:
        return None
    candidate = Path(path_text)
    if candidate.is_absolute() or ".." in candidate.parts:
        return None
    resolved = (ROOT / candidate).resolve()
    try:
        resolved.relative_to(ROOT.resolve())
    except ValueError:
        return None
    return resolved


def validate_evidence(
    item: Any,
    errors: list[str],
    context: str,
    *,
    require_test_semantics: bool,
) -> tuple[str, str, str] | None:
    if not isinstance(item, dict):
        fail(errors, f"{context}: evidence must be an object")
        return None
    unknown = set(item) - EVIDENCE_FIELDS
    if unknown:
        fail(errors, f"{context}: unknown evidence fields: {sorted(unknown)}")
    path_text = item.get("path", "")
    needle = item.get("contains", "")
    if not isinstance(path_text, str) or not isinstance(needle, str):
        fail(errors, f"{context}: path and contains must be strings")
        return None
    if not path_text.strip() or not needle.strip():
        fail(errors, f"{context}: evidence needs non-empty path and contains")
        return None
    path = repository_path(path_text)
    if path is None:
        fail(errors, f"{context}: evidence path must stay inside the repository: {path_text!r}")
        return None
    if not path.is_file():
        fail(errors, f"{context}: missing evidence file {path_text}")
        return None
    try:
        body = path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        fail(errors, f"{context}: evidence is not UTF-8 text: {path_text}")
        return None
    if needle not in body:
        fail(errors, f"{context}: {needle!r} not found in {path_text}")
    if require_test_semantics and not TEST_MARKER_RE.search(body):
        fail(errors, f"{context}: validation evidence file has no executable test marker: {path_text}")
    return path_text, needle, body


def cargo_packages(root: Path) -> dict[str, Path]:
    packages: dict[str, Path] = {}
    root_document = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    workspace = root_document.get("workspace", {})
    members = workspace.get("members", []) if isinstance(workspace, dict) else []
    manifests: list[Path] = []
    for member in members:
        if not isinstance(member, str):
            continue
        member_paths = root.glob(member) if any(char in member for char in "*?[") else [root / member]
        manifests.extend(path / "Cargo.toml" for path in member_paths)
    for manifest in manifests:
        try:
            document = tomllib.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, tomllib.TOMLDecodeError):
            continue
        package = document.get("package")
        if isinstance(package, dict) and isinstance(package.get("name"), str):
            packages[package["name"]] = manifest.parent
    return packages


def parse_cargo_test_command(command: str) -> CargoTestCommand:
    try:
        argv = shlex.split(command)
    except ValueError as error:
        raise ValueError(f"invalid shell quoting: {error}") from error
    if argv[:2] != ["cargo", "test"]:
        raise ValueError("only cargo test commands are supported")

    include_ignored = argv[-2:] == ["--", "--include-ignored"]
    if include_ignored:
        argv = argv[:-2]
    package: str | None = None
    target: str | None = None
    name_filter: str | None = None
    index = 2
    while index < len(argv):
        token = argv[index]
        if token in {"-p", "--package"}:
            if package is not None or index + 1 >= len(argv):
                raise ValueError("exactly one cargo package is required")
            package = argv[index + 1]
            index += 2
            continue
        if token == "--test":
            if target is not None or index + 1 >= len(argv):
                raise ValueError("at most one integration-test target is allowed")
            target = argv[index + 1]
            index += 2
            continue
        if token.startswith("-"):
            raise ValueError(f"unsupported cargo test flag {token!r}")
        if name_filter is not None:
            raise ValueError("at most one exact test-name filter is allowed")
        name_filter = token
        index += 1
    if package is None:
        raise ValueError("cargo test command must select one package with -p")
    if not IDENTIFIER_RE.fullmatch(target or "Target"):
        raise ValueError(f"invalid integration-test target {target!r}")
    if name_filter is not None and not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_:]*", name_filter):
        raise ValueError(f"test-name filter must be an exact Rust test identifier: {name_filter!r}")
    if include_ignored and (target is None or name_filter is None):
        raise ValueError("include-ignored requires one target and exact test-name filter")
    return CargoTestCommand(command, package, target, name_filter, include_ignored)


def command_covers_evidence(
    parsed: CargoTestCommand,
    package_dir: Path,
    evidence: tuple[str, str, str],
) -> bool:
    evidence_path, needle, body = evidence
    # A real test function can still be skipped by the mapped command.
    for match in re.finditer(r"(#\[test\]\s*(?:#\[[^\]]*\]\s*)*)fn\s+([A-Za-z_][A-Za-z0-9_]*)", body):
        if match.group(2) in needle and re.search(r"#\[ignore(?:\s|=|\])", match.group(1)):
            if not parsed.include_ignored:
                return False
    if parsed.include_ignored:
        functions = re.findall(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(", body)
        if parsed.name_filter not in functions or parsed.name_filter not in needle:
            return False
    path = ROOT / evidence_path
    if parsed.target is not None:
        manifest = tomllib.loads((package_dir / "Cargo.toml").read_text())
        declared = next((entry for entry in manifest.get("test", [])
                         if entry.get("name") == parsed.target), None)
        if declared is None and not manifest.get("package", {}).get("autotests", True):
            return False
        expected = package_dir / (declared.get("path", f"tests/{parsed.target}.rs")
                                  if declared else f"tests/{parsed.target}.rs")
        if not expected.is_file():
            return False
        # Grouped integration targets declare sibling test modules explicitly.
        # A similarly named .rs file is not a Cargo target with autotests=false.
        included = path.resolve() == expected.resolve() or (
            path.parent.resolve() == expected.parent.resolve()
            and re.search(rf"(?m)^mod {re.escape(path.stem)};", expected.read_text()) is not None
        )
        selected = parsed.name_filter is None or parsed.name_filter in needle or parsed.name_filter == path.stem
        return included and selected
    if parsed.name_filter is not None:
        return path.resolve().is_relative_to(package_dir.resolve()) and parsed.name_filter in needle
    return path.resolve().is_relative_to(package_dir.resolve())


# RT-ARCH-077: the IntentExpansion count-minimality theorem is scoped to
# unconstrained Auto CLOS. A requirement that claims production-wide count
# minimality/optimality must also map to the production composition theorem.
MINIMALITY_CLAIM_RE = re.compile(
    r"\b(?:minimal|minimality|minimum|minimise|minimize|optimal|optimality|optimum)\b",
    re.IGNORECASE,
)
RETIRED_UNCONDITIONAL_RE = re.compile(r"(?<![A-Za-z])CountMinimal\b")
SCOPED_MINIMALITY_PATH = "formal/tla/IntentExpansion.tla"
SCOPED_MINIMALITY_THEOREM = "UnconstrainedCountMinimal"
PRODUCTION_SELECTION_PATH = "formal/tla/TierSelection.tla"
PRODUCTION_SELECTION_THEOREM = "SelectedLexicographicallyOptimal"
# Native Verilog resolution enumerates finite authored choices; it has no tier
# solver and proves only rank-least selection over the complete candidate set.
NATIVE_RESOLUTION_PATHS = (
    "crates/fabric-engine/src/verilog_resolution.rs",
    "crates/fabric-engine/tests/verilog_resolution.rs",
)
NATIVE_RESOLUTION_CLAIM = "rank-least"


def validate_minimality_scope(requirement: Any, errors: list[str], context: str) -> None:
    claim = " ".join(
        str(requirement.get(field, ""))
        for field in ("title", "transition", "output_contract")
    )
    evidence = [
        item
        for key in ("source_evidence", "validation_evidence")
        for item in (requirement.get(key) or [])
        if isinstance(item, dict)
    ]
    formal = [item for item in (requirement.get("formal_invariants") or []) if isinstance(item, str)]
    mentions = [str(item.get("contains", "")) for item in evidence] + formal
    if any(RETIRED_UNCONDITIONAL_RE.search(text) for text in mentions):
        fail(
            errors,
            f"{context}: maps to the retired unconditional CountMinimal theorem; use "
            "CapacityLowerBound or the scoped UnconstrainedCountMinimal",
        )
    scoped = SCOPED_MINIMALITY_THEOREM in formal or any(
        item.get("path") == SCOPED_MINIMALITY_PATH
        and SCOPED_MINIMALITY_THEOREM in str(item.get("contains", ""))
        for item in evidence
    )
    composed = any(
        item.get("path") == PRODUCTION_SELECTION_PATH
        and PRODUCTION_SELECTION_THEOREM in str(item.get("contains", ""))
        for item in evidence
    )
    if scoped and MINIMALITY_CLAIM_RE.search(claim) and not composed:
        fail(
            errors,
            f"{context}: claims production-wide minimality but maps only to the scoped "
            "unconstrained-Auto-CLOS arithmetic theorem; add the TierSelection "
            f"{PRODUCTION_SELECTION_THEOREM} composition evidence or scope the claim",
        )
    native = any(item.get("path") in NATIVE_RESOLUTION_PATHS for item in evidence)
    if (
        native
        and MINIMALITY_CLAIM_RE.search(claim)
        and NATIVE_RESOLUTION_CLAIM not in claim.lower()
    ):
        fail(
            errors,
            f"{context}: native Verilog resolution makes no count-minimality claim; it "
            "proves only rank-least selection over the complete finite candidate set, "
            "so state that guarantee or map the claim to the TierSelection composition",
        )


NATIVE_SUCCESSOR_OBLIGATIONS = {
    "RT-PRD-ENTRY-001": {"NativeAdmission", "NativeCapturedSource"},
    "RT-PRD-EXP-001": {"NativeRankLeastComplete", "NativeCapturedSource"},
    "RT-PRD-EXP-002": {"NativePreviewCannotPublish"},
    "RT-PRD-EXP-003": {"NativeCapturedSource", "NativeAttachmentBijection"},
    "RT-PRD-PAIR-001": {"NativeAttachmentBijection"},
    "RT-PRD-WEB-001": {"NativeAdmission", "NativePreviewCannotPublish"},
}


def validate_native_successors(catalog, errors):
    """Keep native evidence separately executable; never promote historical claims."""
    successors = catalog.get("native_successors")
    if not isinstance(successors, dict) or set(successors) != set(NATIVE_SUCCESSOR_OBLIGATIONS):
        fail(errors, "native successor coverage must name every retired boundary exactly once")
        return {}
    model = (HERE.parent / "NativePipeline.tla").read_text()
    config = (HERE.parent / "NativePipeline.cfg").read_text()
    operators = tla_operator_bodies(model)
    configured = parse_cfg_sections(config)["invariants"]
    packages = cargo_packages(ROOT)
    result = {}
    fields = {"input_contract", "transition", "output_contract", "rejection",
              "formal_invariants", "source_evidence", "validation_evidence", "validation_commands"}
    for rid, successor in successors.items():
        context = f"{rid} native successor"
        if not isinstance(successor, dict) or set(successor) != fields:
            fail(errors, f"{context}: exact native successor fields required")
            continue
        for field in ("input_contract", "transition", "output_contract", "rejection"):
            if not isinstance(successor[field], str) or not successor[field].strip():
                fail(errors, f"{context}: {field} must be non-empty")
        formal = successor["formal_invariants"]
        if not isinstance(formal, list) or not all(isinstance(x, str) for x in formal):
            fail(errors, f"{context}: native formal obligations must be an array of names")
        elif set(formal) != NATIVE_SUCCESSOR_OBLIGATIONS[rid] or len(formal) != len(set(formal)):
            fail(errors, f"{context}: native formal obligations changed or omitted")
        elif not set(formal) <= configured & set(operators):
            fail(errors, f"{context}: native formal obligations are not configured")
        validations = []
        for field in ("source_evidence", "validation_evidence"):
            evidence = successor[field]
            if not isinstance(evidence, list) or not evidence:
                fail(errors, f"{context}: {field} must be non-empty")
                continue
            for item in evidence:
                value = validate_evidence(item, errors, context,
                    require_test_semantics=field == "validation_evidence")
                if value and field == "validation_evidence":
                    validations.append(value)
        commands = successor["validation_commands"]
        parsed = []
        if not isinstance(commands, list) or not commands:
            fail(errors, f"{context}: validation_commands must be non-empty")
            continue
        for command in commands:
            try:
                entry = parse_cargo_test_command(command)
                package = packages.get(entry.package)
                if package is None:
                    raise ValueError("unknown package")
                parsed.append((entry, package))
            except (ValueError, TypeError) as error:
                fail(errors, f"{context}: invalid mapped command: {error}")
        for evidence in validations:
            if not any(command_covers_evidence(cmd, package, evidence) for cmd, package in parsed):
                fail(errors, f"{context}: evidence is not executed by native mapped commands: {evidence[0]}")
        for cmd, package in parsed:
            if not any(command_covers_evidence(cmd, package, evidence) for evidence in validations):
                fail(errors, f"{context}: native command covers no declared evidence: {cmd.command}")
        result[rid + " native successor"] = [cmd.command for cmd, _ in parsed]
    return result


def validate_catalog(
    *,
    tla_body: str,
    cfg_body: str,
    findings_body: str,
    prd_body: str,
    catalog: Any,
) -> tuple[list[str], dict[str, int], dict[str, list[str]]]:
    errors: list[str] = []
    counts = {"implemented": 0, "partial": 0, "gap": 0}
    if not isinstance(catalog, dict):
        return ["requirements.json must contain an object"], counts, {}
    unknown_top_level = set(catalog) - TOP_LEVEL_FIELDS
    missing_top_level = TOP_LEVEL_FIELDS - set(catalog)
    if unknown_top_level:
        fail(errors, f"requirements.json unknown top-level fields: {sorted(unknown_top_level)}")
    if missing_top_level:
        fail(errors, f"requirements.json missing top-level fields: {sorted(missing_top_level)}")
    if catalog.get("schema_version") != 1:
        fail(
            errors,
            f"unsupported requirements catalog format: found {catalog.get('schema_version')}, accepted 1",
        )

    requirements = catalog.get("requirements")
    if not isinstance(requirements, list):
        fail(errors, "requirements.json requirements must be an array")
        requirements = []

    try:
        cfg_sections = parse_cfg_sections(cfg_body)
    except ValueError as error:
        fail(errors, str(error))
        cfg_sections = {"invariants": set(), "properties": set()}
    cfg_invariants = cfg_sections["invariants"]
    cfg_properties = cfg_sections["properties"]
    tla_bodies = tla_operator_bodies(tla_body)
    tla_operators = set(tla_bodies)

    for operator in sorted(cfg_invariants | cfg_properties):
        if operator not in tla_operators:
            fail(errors, f"CompuTwinPRD.cfg checks missing TLA operator {operator!r}")
    overlap = cfg_invariants & cfg_properties
    if overlap:
        fail(errors, f"operators cannot be both INVARIANTS and PROPERTIES: {sorted(overlap)}")
    if "CandidateEventuallyDecided" not in cfg_properties:
        fail(errors, "CompuTwinPRD.cfg must check CandidateEventuallyDecided as a PROPERTY")
    if "CandidateEventuallyDecided" in cfg_invariants:
        fail(errors, "CandidateEventuallyDecided is a temporal PROPERTY, not an INVARIANT")

    ids: list[str] = []
    titles: list[str] = []
    requirements_by_id: dict[str, dict[str, Any]] = {}
    validated_evidence_by_id: dict[str, list[tuple[str, str, str]]] = {}
    for index, value in enumerate(requirements):
        if not isinstance(value, dict):
            fail(errors, f"requirements[{index}] must be an object")
            continue
        requirement = value
        context_value = requirement.get("id")
        context = context_value if isinstance(context_value, str) else f"requirements[{index}]"
        missing = REQUIRED_REQUIREMENT_FIELDS - set(requirement)
        unknown = set(requirement) - ALLOWED_REQUIREMENT_FIELDS
        if missing:
            fail(errors, f"{context}: missing fields {sorted(missing)}")
        if unknown:
            fail(errors, f"{context}: unknown fields {sorted(unknown)}")

        requirement_id = requirement.get("id")
        if not isinstance(requirement_id, str) or not re.fullmatch(REQUIREMENT_ID_PATTERN, requirement_id):
            fail(errors, f"{context}: id must match {REQUIREMENT_ID_PATTERN}")
        else:
            ids.append(requirement_id)
            requirements_by_id[requirement_id] = requirement

        for field in ("title", "input_contract", "transition", "output_contract", "rejection"):
            field_value = requirement.get(field)
            if not isinstance(field_value, str) or not field_value.strip():
                fail(errors, f"{context}: {field} must be a non-empty string")
        if isinstance(requirement.get("title"), str):
            titles.append(requirement["title"].strip())

        status = requirement.get("status")
        if status not in counts:
            fail(errors, f"{context}: status must be implemented, partial, or gap")
        else:
            counts[status] += 1
        finding = requirement.get("finding")
        if status != "implemented" and (not isinstance(finding, str) or not finding.strip()):
            fail(errors, f"{context}: partial/gap requirements need a finding")
        if status == "implemented" and finding is not None:
            fail(errors, f"{context}: implemented requirements must not retain a finding")

        formal = requirement.get("formal_invariants")
        if not isinstance(formal, list) or not formal:
            fail(errors, f"{context}: formal_invariants must be a non-empty array")
        elif any(not isinstance(operator, str) for operator in formal):
            fail(errors, f"{context}: formal_invariants entries must be strings")
        else:
            if len(formal) != len(set(formal)):
                fail(errors, f"{context}: duplicate formal_invariants")
            for operator in formal:
                if operator not in tla_operators:
                    fail(errors, f"{context}: TLA operator {operator!r} does not exist")
                if operator not in cfg_invariants:
                    fail(errors, f"{context}: {operator!r} is not checked as an INVARIANT")
            if set(formal) <= GENERIC_FORMAL_OPERATORS:
                fail(errors, f"{context}: generic oracle/counting operators are not requirement-specific")

        sources = requirement.get("source_evidence")
        if not isinstance(sources, list) or not sources:
            fail(errors, f"{context}: source_evidence must be a non-empty array")
        else:
            for evidence_index, item in enumerate(sources):
                validate_evidence(
                    item,
                    errors,
                    f"{context}.source_evidence[{evidence_index}]",
                    require_test_semantics=False,
                )

        validations = requirement.get("validation_evidence")
        validated_evidence: list[tuple[str, str, str]] = []
        if not isinstance(validations, list) or not validations:
            fail(errors, f"{context}: validation_evidence must be a non-empty array")
        else:
            for evidence_index, item in enumerate(validations):
                evidence = validate_evidence(
                    item,
                    errors,
                    f"{context}.validation_evidence[{evidence_index}]",
                    require_test_semantics=True,
                )
                if evidence is not None:
                    validated_evidence.append(evidence)
        if isinstance(requirement_id, str):
            validated_evidence_by_id[requirement_id] = validated_evidence
        validate_minimality_scope(requirement, errors, context)

    duplicate_ids = sorted({item for item in ids if ids.count(item) > 1})
    if duplicate_ids:
        fail(errors, f"duplicate requirement IDs: {duplicate_ids}")
    duplicate_titles = sorted({item for item in titles if item and titles.count(item) > 1})
    if duplicate_titles:
        fail(errors, f"duplicate requirement titles: {duplicate_titles}")

    catalog_ids = set(ids)
    try:
        inventory_ids = set(parse_normative_requirement_inventory(prd_body))
    except ValueError as error:
        fail(errors, str(error))
        inventory_ids = set()
    if inventory_ids != catalog_ids:
        fail(
            errors,
            "normative PRD inventory/catalog mismatch: "
            f"missing from catalog={sorted(inventory_ids - catalog_ids)}, "
            f"missing from inventory={sorted(catalog_ids - inventory_ids)}",
        )
    requirement_ids_body = tla_bodies.get("RequirementIds")
    if requirement_ids_body is None:
        fail(errors, "CompuTwinPRD.tla must define RequirementIds")
        tla_ids: set[str] = set()
    else:
        tla_ids = set(REQUIREMENT_RE.findall(requirement_ids_body))
    if tla_ids != catalog_ids:
        fail(
            errors,
            "TLA/catalog requirement mismatch: "
            f"missing from catalog={sorted(tla_ids - catalog_ids)}, "
            f"missing from TLA={sorted(catalog_ids - tla_ids)}",
        )

    try:
        formal_map = parse_requirement_invariant_map(tla_body)
    except ValueError as error:
        fail(errors, str(error))
        formal_map = {}
    if set(formal_map) != catalog_ids:
        fail(
            errors,
            "RequirementInvariantMap/catalog mismatch: "
            f"missing from map={sorted(catalog_ids - set(formal_map))}, "
            f"unexpected in map={sorted(set(formal_map) - catalog_ids)}",
        )
    constructible_body = tla_bodies.get("ConstructibleOracle", "")
    if "RequirementInvariantMap" not in constructible_body:
        fail(errors, "ConstructibleOracle must consume RequirementInvariantMap")
    for requirement_id, requirement in requirements_by_id.items():
        formal = requirement.get("formal_invariants")
        if isinstance(formal, list) and all(isinstance(item, str) for item in formal):
            expected = set(formal)
            actual = formal_map.get(requirement_id, set())
            if actual != expected:
                fail(
                    errors,
                    f"{requirement_id}: RequirementInvariantMap mismatch "
                    f"catalog={sorted(expected)}, TLA={sorted(actual)}",
                )

    # RT-ARCH-070: the executable dispatch must equal the advertised mapping.
    try:
        obligation_map = parse_requirement_obligation(tla_body)
    except ValueError as error:
        fail(errors, str(error))
        obligation_map = {}
    for requirement_id in sorted(catalog_ids | set(obligation_map) | set(formal_map)):
        advertised = formal_map.get(requirement_id)
        executable = obligation_map.get(requirement_id)
        if advertised != executable:
            fail(
                errors,
                f"{requirement_id}: RequirementObligation/RequirementInvariantMap divergence "
                f"advertised={sorted(advertised or [])}, executable={sorted(executable or [])}",
            )

    # RT-ARCH-070: generated representations must be current, never rewritten here.
    try:
        stale = generator.stale_targets(tla_body, prd_body, catalog)
    except ValueError as error:
        fail(errors, f"cannot derive generated requirement tables: {error}")
        stale = []
    for target in stale:
        fail(errors, f"stale generated {target}; run formal/tla/prd/generate_requirements.py")

    # RT-ARCH-070: semantically distinct requirement meanings.
    property_sets: dict[frozenset[str], list[str]] = {}
    operator_owners: dict[str, set[str]] = {}
    for requirement_id, requirement in requirements_by_id.items():
        formal = requirement.get("formal_invariants")
        if not isinstance(formal, list) or not all(isinstance(item, str) for item in formal):
            continue
        property_sets.setdefault(frozenset(formal), []).append(requirement_id)
        for operator in formal:
            operator_owners.setdefault(operator, set()).add(requirement_id)
    for operators, owners in sorted(property_sets.items(), key=lambda item: sorted(item[1])):
        if len(owners) > 1:
            fail(
                errors,
                f"requirements {sorted(owners)} have identical complete formal property sets "
                f"{sorted(operators)}",
            )
    for requirement_id, requirement in requirements_by_id.items():
        formal = requirement.get("formal_invariants")
        if not isinstance(formal, list) or not all(isinstance(item, str) for item in formal):
            continue
        specific = [
            operator
            for operator in formal
            if operator_owners.get(operator) == {requirement_id}
            and operator not in GENERIC_FORMAL_OPERATORS
        ]
        if not specific:
            fail(
                errors,
                f"{requirement_id}: no requirement-specific predicate; every mapped operator "
                "is shared with another requirement",
            )
    normalized_bodies: dict[str, list[str]] = {}
    for operator in sorted(operator_owners):
        body = tla_bodies.get(operator)
        if body is None:
            continue
        normalized = normalized_operator_body(body)
        if IDENTIFIER_RE.fullmatch(normalized):
            fail(errors, f"{operator!r} is an alias-only operator for {normalized!r}")
        normalized_bodies.setdefault(normalized, []).append(operator)
    for normalized, operators in sorted(normalized_bodies.items()):
        if len(operators) > 1:
            fail(errors, f"mapped operators {operators} have identical definitions")
    for operator in sorted(cfg_invariants - set(operator_owners) - GENERIC_FORMAL_OPERATORS):
        fail(errors, f"orphan configured invariant {operator!r} is mapped by no requirement")

    unresolved_body = findings_body.partition(UNRESOLVED_FINDINGS_END)[0]
    unresolved_ids = set(FINDING_REQUIREMENT_RE.findall(unresolved_body))
    all_finding_ids = set(FINDING_REQUIREMENT_RE.findall(findings_body))
    nonconformant_ids = {
        requirement_id
        for requirement_id, requirement in requirements_by_id.items()
        if requirement.get("status") in {"partial", "gap"}
    }
    if unresolved_ids != nonconformant_ids:
        fail(
            errors,
            "findings/catalog status mismatch: "
            f"missing unresolved findings={sorted(nonconformant_ids - unresolved_ids)}, "
            f"implemented/resolved listed unresolved={sorted(unresolved_ids - nonconformant_ids)}",
        )
    unknown_finding_ids = all_finding_ids - catalog_ids
    if unknown_finding_ids:
        fail(errors, f"findings.md references unknown requirements: {sorted(unknown_finding_ids)}")

    implemented_ids = {
        requirement_id
        for requirement_id, requirement in requirements_by_id.items()
        if requirement.get("status") == "implemented"
    }
    validation_commands = catalog.get("validation_commands")
    if not isinstance(validation_commands, dict):
        fail(errors, "requirements.json validation_commands must be an object")
        validation_commands = {}
    command_ids = set(validation_commands)
    if command_ids != implemented_ids:
        fail(
            errors,
            "validation command mapping mismatch: "
            f"missing={sorted(implemented_ids - command_ids)}, "
            f"unexpected={sorted(command_ids - implemented_ids)}",
        )

    packages = cargo_packages(ROOT)
    normalized_commands: dict[str, list[str]] = {}
    for requirement_id, commands in validation_commands.items():
        if not isinstance(requirement_id, str):
            fail(errors, "validation_commands keys must be requirement IDs")
            continue
        if not isinstance(commands, list) or not commands:
            fail(errors, f"{requirement_id}: validation_commands must be a non-empty array")
            continue
        normalized_commands[requirement_id] = []
        parsed_commands: list[tuple[CargoTestCommand, Path]] = []
        for command in commands:
            if not isinstance(command, str) or not command.strip():
                fail(errors, f"{requirement_id}: validation command must be a non-empty string")
                continue
            try:
                parsed = parse_cargo_test_command(command)
            except ValueError as error:
                fail(errors, f"{requirement_id}: invalid validation command {command!r}: {error}")
                continue
            package_dir = packages.get(parsed.package)
            if package_dir is None:
                fail(errors, f"{requirement_id}: unknown Cargo package {parsed.package!r}")
                continue
            if parsed.target is not None:
                target_path = package_dir / "tests" / f"{parsed.target}.rs"
                if not target_path.is_file():
                    fail(errors, f"{requirement_id}: missing Cargo test target {target_path.relative_to(ROOT)}")
                    continue
            parsed_commands.append((parsed, package_dir))
            normalized_commands[requirement_id].append(command)

        evidence_items = validated_evidence_by_id.get(requirement_id, [])
        for evidence in evidence_items:
            if not any(
                command_covers_evidence(parsed, package_dir, evidence)
                for parsed, package_dir in parsed_commands
            ):
                fail(
                    errors,
                    f"{requirement_id}: validation evidence {evidence[0]} is not executed by its mapped commands",
                )
        for parsed, package_dir in parsed_commands:
            if not any(command_covers_evidence(parsed, package_dir, evidence) for evidence in evidence_items):
                fail(
                    errors,
                    f"{requirement_id}: mapped command {parsed.command!r} covers no declared validation evidence",
                )

    normalized_commands.update(validate_native_successors(catalog, errors))
    return errors, counts, normalized_commands


def _cargo_seconds(text: str) -> float | None:
    """Seconds of a cargo `Finished ... in 3.45s` / `in 1m 05s` line (the last one), else None."""
    found = None
    for match in re.finditer(r"(?m)^\s*Finished .* in (?:(\d+)m )?(\d+(?:\.\d+)?)s\s*$", text):
        found = int(match.group(1) or 0) * 60 + float(match.group(2))
    return found


def cargo_report(output: str) -> str:
    """What the cargo behind a mapped command or a prebuild did, from its captured output: the units it
    compiled, the lock lines it printed, cargo's own `Finished` seconds and the sum of libtest's `finished in`
    seconds (RT-ARCH-927: one report line per command, so a gate shows where a command's seconds went)."""
    compiled = re.findall(r"(?m)^\s*Compiling (\S+)", output)
    blocking = len(re.findall(r"(?m)^.*Blocking waiting for file lock.*$", output))
    cargo = _cargo_seconds(output)
    tests = [float(value) for value in re.findall(r"(?m)^test result: .*; finished in (\d+(?:\.\d+)?)s", output)]
    names = ", ".join(compiled[:3])
    return (f"compiling {len(compiled)} units ({names}), blocking {blocking} lines, "
            f"cargo finished in {'n/a' if cargo is None else f'{cargo:.1f}'} s, "
            f"tests finished in {'n/a' if not tests else f'{sum(tests):.1f}'} s")


def mapped_test_execution_errors(command: str, output: str) -> list[str]:
    """Successful Cargo exit alone also accepts a filter selecting zero tests."""
    counts = re.findall(r"(?m)^test result: ok\. (\d+) passed;", output)
    if not counts or sum(map(int, counts)) == 0:
        return ["mapped command executed no passing tests"]
    parsed = parse_cargo_test_command(command)
    if parsed.include_ignored:
        name = re.escape(parsed.name_filter)
        if not re.search(rf"(?m)^test (?:[A-Za-z_][A-Za-z0-9_]*::)*{name} \.\.\. ok$", output):
            return ["exact ignored proof did not execute and pass"]
    return []


def prebuild_commands(commands: list[str]) -> list[str]:
    """The `cargo test --no-run` of each distinct package/test selection of the mapped commands
    (the same -p and --test arguments, so Cargo's artifacts are the ones the commands reuse)."""
    builds: list[str] = []
    for command in commands:
        parsed = parse_cargo_test_command(command)
        build = f"cargo test --no-run -p {parsed.package}" + (f" --test {parsed.target}" if parsed.target else "")
        if build not in builds:
            builds.append(build)
    return builds


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--require-conformance",
        action="store_true",
        help="also fail when the catalog contains a partial or gap requirement",
    )
    parser.add_argument(
        "--run-mapped-tests",
        action="store_true",
        help="execute historical implemented and separately mapped native successor commands",
    )
    parser.add_argument(
        "--mapped-parallel",
        type=int,
        default=1,
        help="with --run-mapped-tests: run this many mapped commands at once (their output is "
             "still printed and judged one command after the other, in sorted order)",
    )
    parser.add_argument(
        "--prebuild-mapped-tests",
        action="store_true",
        help="compile (cargo test --no-run, same package and test selection) every mapped command, "
             "so the mapped runs wait for no build",
    )
    args = parser.parse_args()
    if args.mapped_parallel < 1:
        parser.error("--mapped-parallel must be a positive integer")

    try:
        catalog = json.loads(
            CATALOG.read_text(encoding="utf-8"),
            object_pairs_hook=reject_duplicate_json_keys,
        )
    except (OSError, json.JSONDecodeError, ValueError) as error:
        print(f"CompuTwin PRD traceability: FAIL\n- invalid requirements.json: {error}", file=sys.stderr)
        return 1

    try:
        errors, counts, validation_commands = validate_catalog(
            tla_body=TLA.read_text(encoding="utf-8"),
            cfg_body=CFG.read_text(encoding="utf-8"),
            findings_body=FINDINGS.read_text(encoding="utf-8"),
            prd_body=PRD_DOC.read_text(encoding="utf-8"),
            catalog=catalog,
        )
    except OSError as error:
        print(f"CompuTwin PRD traceability: FAIL\n- cannot read oracle input: {error}", file=sys.stderr)
        return 1

    if errors:
        print("CompuTwin PRD traceability: FAIL", file=sys.stderr)
        for error in errors:
            print(f"- {error}", file=sys.stderr)
        return 1

    requirement_count = sum(counts.values())
    print(
        "CompuTwin PRD traceability: PASS "
        f"({requirement_count} requirements: "
        f"{counts['implemented']} implemented, {counts['partial']} partial, "
        f"{counts['gap']} gaps)"
    )
    commands = sorted({command for mapped in validation_commands.values() for command in mapped})
    if args.prebuild_mapped_tests:
        for build in prebuild_commands(commands):
            print(f"CompuTwin PRD mapped prebuild: {build}", flush=True)
            started = time.monotonic()
            # Cargo's stderr passes through line by line, as before, and is read here to count its units.
            process = subprocess.Popen(shlex.split(build), cwd=ROOT, stderr=subprocess.PIPE, text=True,
                                       encoding="utf-8", errors="replace")
            seen = []
            for line in process.stderr:
                seen.append(line)
                print(line, end="", file=sys.stderr, flush=True)
            returncode = process.wait()
            elapsed = time.monotonic() - started
            print(f"CompuTwin PRD mapped prebuild seconds: {elapsed:.0f}: {build}", file=sys.stderr, flush=True)
            compiled = len(re.findall(r"(?m)^\s*Compiling \S+", "".join(seen)))
            print(f"POOL_REPORT mapped prebuild: seconds {elapsed:.0f}, compiling {compiled} units: {build}",
                  file=sys.stderr, flush=True)
            if returncode != 0:
                print(f"CompuTwin PRD mapped prebuild: FAIL ({build})", file=sys.stderr)
                return returncode
    if args.run_mapped_tests:
        step_started = time.monotonic()

        def execute(command: str) -> tuple[subprocess.CompletedProcess, float, float]:
            started = time.monotonic()
            result = subprocess.run(shlex.split(command), cwd=ROOT, check=False,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            return result, time.monotonic() - started, started - step_started

        pool = concurrent.futures.ThreadPoolExecutor(max_workers=args.mapped_parallel)
        futures = [pool.submit(execute, command) for command in commands]
        for command, future in zip(commands, futures):
            print(f"CompuTwin PRD mapped validation: {command}", flush=True)
            result, seconds, offset = future.result()
            print(result.stdout, end="", flush=True)
            # One measured line per command; the pool copies lines tagged POOL_REPORT into the lane's output.
            print(f"POOL_REPORT mapped command: start {offset:.0f} s, seconds {seconds:.0f}, "
                  f"exit {result.returncode}, parallel {args.mapped_parallel}: {command}", file=sys.stderr, flush=True)
            print(f"CompuTwin PRD mapped validation seconds: {seconds:.0f}: {command}", file=sys.stderr, flush=True)
            print(f"POOL_REPORT mapped command cargo: {cargo_report(result.stdout)}: {command}",
                  file=sys.stderr, flush=True)
            execution_errors = [] if result.returncode else mapped_test_execution_errors(command, result.stdout)
            if result.returncode or execution_errors:
                for pending in futures:
                    pending.cancel()  # commands not yet started stay unstarted, as in a serial run
                pool.shutdown(wait=True)
            if result.returncode != 0:
                print(f"CompuTwin PRD mapped validation: FAIL ({command})", file=sys.stderr)
                return result.returncode
            if execution_errors:
                print(f"CompuTwin PRD mapped validation: FAIL ({command}): "
                      + "; ".join(execution_errors), file=sys.stderr)
                return 1
        pool.shutdown(wait=True)
        print(f"CompuTwin PRD mapped validation: PASS ({len(commands)} unique commands)")
    if args.require_conformance and (counts["partial"] or counts["gap"]):
        print(
            "CompuTwin PRD implementation conformance: FAIL "
            f"({counts['partial']} partial, {counts['gap']} gaps; see findings.md)",
            file=sys.stderr,
        )
        return 2
    if args.require_conformance:
        print("CompuTwin PRD implementation conformance: PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
