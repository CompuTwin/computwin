#!/usr/bin/env python3
"""Derive every repeated formal-requirement table from ``requirements.json``.

``requirements.json`` is the single editable registry of stable requirement IDs
and their executable formal-property mapping (RT-ARCH-070). This generator
renders, deterministically:

* the normative ID inventory block in ``PRD.md``;
* the ``RequirementIds`` set, the advertised ``RequirementInvariantMap`` and the
  executable ``RequirementObligation`` dispatch inside ``CompuTwinPRD.tla``.

The two TLA tables are rendered from the same list, so the advertised mapping
and the checked conjunction cannot have separate owners. ``--check`` never
rewrites files; it fails when a committed rendering is stale. The canonical
formal gate runs ``check_traceability.py``, which performs the same comparison.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any


HERE = Path(__file__).resolve().parent
CATALOG = HERE / "requirements.json"
TLA = HERE / "CompuTwinPRD.tla"
PRD_DOC = HERE / "PRD.md"

TLA_BEGIN = (
    "\\* BEGIN GENERATED REQUIREMENT REGISTRY: derived from requirements.json by\n"
    "\\* generate_requirements.py. Do not edit by hand; regenerate instead.\n"
)
TLA_END = "\\* END GENERATED REQUIREMENT REGISTRY\n"
CONJUNCTION = " /\\ "
INVENTORY_START = "<!-- REQUIREMENT-INVENTORY:START -->"
INVENTORY_END = "<!-- REQUIREMENT-INVENTORY:END -->"


class GenerationError(ValueError):
    """The registry cannot be rendered or a target lacks its markers."""


def load_catalog(path: Path = CATALOG) -> Any:
    def reject_duplicates(pairs: list[tuple[str, object]]) -> dict[str, object]:
        result: dict[str, object] = {}
        for key, value in pairs:
            if key in result:
                raise GenerationError(f"duplicate JSON key: {key}")
            result[key] = value
        return result

    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=reject_duplicates)


def registry_mapping(catalog: Any) -> list[tuple[str, list[str]]]:
    """Return ``[(id, [operators...])]`` in registry order, validating shape."""

    if not isinstance(catalog, dict) or not isinstance(catalog.get("requirements"), list):
        raise GenerationError("requirements.json must contain a requirements array")
    result: list[tuple[str, list[str]]] = []
    seen: set[str] = set()
    for index, requirement in enumerate(catalog["requirements"]):
        if not isinstance(requirement, dict):
            raise GenerationError(f"requirements[{index}] must be an object")
        requirement_id = requirement.get("id")
        operators = requirement.get("formal_invariants")
        if not isinstance(requirement_id, str) or not requirement_id:
            raise GenerationError(f"requirements[{index}] has no id")
        if requirement_id in seen:
            raise GenerationError(f"duplicate registry entry {requirement_id}")
        seen.add(requirement_id)
        if (
            not isinstance(operators, list)
            or not operators
            or any(not isinstance(item, str) or not item.isidentifier() for item in operators)
        ):
            raise GenerationError(f"{requirement_id}: formal_invariants must be operator names")
        if len(set(operators)) != len(operators):
            raise GenerationError(f"{requirement_id}: duplicate formal_invariants")
        result.append((requirement_id, list(operators)))
    if not result:
        raise GenerationError("requirements.json has no requirements")
    return result


def render_tla_block(catalog: Any) -> str:
    mapping = registry_mapping(catalog)
    ids = [requirement_id for requirement_id, _ in mapping]
    lines = [TLA_BEGIN.rstrip("\n")]
    lines.append("RequirementIds == {")
    for index, requirement_id in enumerate(ids):
        suffix = "," if index + 1 < len(ids) else ""
        lines.append(f'    "{requirement_id}"{suffix}')
    lines.append("}")
    lines.append("")
    lines.append("\\* Advertised requirement-to-property relation (string-valued).")
    lines.append("RequirementInvariantMap == [id \\in RequirementIds |->")
    for index, (requirement_id, operators) in enumerate(mapping):
        keyword = "CASE" if index == 0 else "  []"
        quoted = ", ".join(f'"{operator}"' for operator in operators)
        suffix = "]" if index + 1 == len(mapping) else ""
        lines.append(f'    {keyword} id = "{requirement_id}" -> {{{quoted}}}{suffix}')
    lines.append("")
    lines.append("\\* Executable obligation: exactly the conjunction advertised above.")
    lines.append("RequirementObligation(id) ==")
    for index, (requirement_id, operators) in enumerate(mapping):
        keyword = "CASE" if index == 0 else "  []"
        conjunction = CONJUNCTION.join(operators)
        lines.append(f'    {keyword} id = "{requirement_id}" -> {conjunction}')
    lines.append(TLA_END.rstrip("\n"))
    return "\n".join(lines) + "\n"


def render_prd_inventory(catalog: Any) -> str:
    ids = [requirement_id for requirement_id, _ in registry_mapping(catalog)]
    body = "\n".join(f"- `{requirement_id}`" for requirement_id in ids)
    return f"{INVENTORY_START}\n{body}\n{INVENTORY_END}"


def _replace_once(body: str, start: str, end: str, replacement: str, target: str) -> str:
    if body.count(start) != 1 or body.count(end) != 1:
        raise GenerationError(f"{target} must contain exactly one generated block")
    head, _, rest = body.partition(start)
    _, _, tail = rest.partition(end)
    return head + replacement + tail


def apply_tla(tla_body: str, catalog: Any) -> str:
    return _replace_once(tla_body, TLA_BEGIN, TLA_END, render_tla_block(catalog), "CompuTwinPRD.tla")


def apply_prd(prd_body: str, catalog: Any) -> str:
    return _replace_once(
        prd_body, INVENTORY_START, INVENTORY_END, render_prd_inventory(catalog), "PRD.md"
    )


def stale_targets(tla_body: str, prd_body: str, catalog: Any) -> list[str]:
    """Return the names of committed renderings that differ from the registry."""

    stale = []
    if apply_tla(tla_body, catalog) != tla_body:
        stale.append("CompuTwinPRD.tla generated requirement registry")
    if apply_prd(prd_body, catalog) != prd_body:
        stale.append("PRD.md requirement inventory")
    return stale


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail on stale output; never write")
    args = parser.parse_args(argv)
    try:
        catalog = load_catalog()
        tla_body = TLA.read_text(encoding="utf-8")
        prd_body = PRD_DOC.read_text(encoding="utf-8")
        if args.check:
            stale = stale_targets(tla_body, prd_body, catalog)
            if stale:
                print("stale generated requirement output: " + ", ".join(stale), file=sys.stderr)
                print("run: python3 formal/tla/prd/generate_requirements.py", file=sys.stderr)
                return 1
            print("CompuTwin PRD generated requirement tables: current")
            return 0
        TLA.write_text(apply_tla(tla_body, catalog), encoding="utf-8")
        PRD_DOC.write_text(apply_prd(prd_body, catalog), encoding="utf-8")
    except (OSError, ValueError) as error:
        print(f"requirement generation failed: {error}", file=sys.stderr)
        return 1
    print("CompuTwin PRD generated requirement tables: written")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
