#!/usr/bin/env python3
"""Audit planning artifacts, task dependencies, ownership, and local links.

This checks documentation consistency, not future implementation behavior.
It uses only the Python standard library and does not contact external sites.
"""

import json
import re
import sys
from pathlib import Path
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[1]
DESIGN = "docs/superpowers/specs/2026-10-05-racktwin-assisted-development-design.md"
CONTRACT = "docs/contracts/racktwin-development-v1.md"
PLAN = "docs/superpowers/plans/2026-10-05-racktwin-assisted-development-plan.md"
PACKAGES = "docs/superpowers/plans/2026-10-05-racktwin-work-packages.json"
REQUIRED = ["README.md", DESIGN, CONTRACT, PLAN, PACKAGES]


def main():
    errors = []
    for name in REQUIRED:
        if not (ROOT / name).is_file():
            errors.append(f"missing required artifact: {name}")
    if errors:
        return finish(errors)

    try:
        manifest = json.loads((ROOT / PACKAGES).read_text())
    except (ValueError, OSError) as exc:
        return finish([f"cannot read work packages: {exc}"])
    if manifest.get("version") != 1:
        errors.append("work package version must be 1")
    tasks = manifest.get("tasks", [])
    if not tasks:
        return finish(errors + ["work package list is empty"])
    ids = [task.get("id") for task in tasks]
    if len(set(ids)) != len(ids):
        errors.append("duplicate task IDs")
    by_id = {task.get("id"): task for task in tasks}
    required_fields = [
        "id", "title", "phase", "repo", "status", "depends_on", "owns",
        "inputs", "deliverables", "steps", "acceptance", "verification",
        "excludes", "shared_files",
    ]
    plan = (ROOT / PLAN).read_text()
    catalog = {}
    for line in plan.splitlines():
        cells = [cell.strip() for cell in line.split("|")]
        if len(cells) == 6 and re.fullmatch(r"[A-Z][0-9]{2}", cells[1]):
            catalog[cells[1]] = set(re.findall(r"[A-Z][0-9]{2}", cells[3]))
    for task in tasks:
        task_id = task.get("id", "<missing>")
        for field in required_fields:
            if field not in task:
                errors.append(f"{task_id}: missing {field}")
            elif field not in {"depends_on", "shared_files"} and not task[field]:
                errors.append(f"{task_id}: empty {field}")
        if task.get("status") not in {"planned", "in_progress", "complete"}:
            errors.append(f"{task_id}: invalid work package status")
        if task.get("repo") not in {"racktwin", "vscode_memdev", "both"}:
            errors.append(f"{task_id}: invalid repo")
        if not re.search(rf"(?<![A-Z0-9-]){re.escape(task_id)}(?![A-Z0-9-])", plan):
            errors.append(f"{task_id}: absent from human implementation plan")
        for dep in task.get("depends_on", []):
            if dep == task_id or dep not in by_id:
                errors.append(f"{task_id}: invalid dependency {dep}")
        if catalog.get(task_id) != set(task.get("depends_on", [])):
            errors.append(f"{task_id}: human catalog dependencies differ from manifest")
        for check in task.get("verification", []):
            if not all(check.get(key) for key in ("cwd", "command", "purpose")):
                errors.append(f"{task_id}: verification requires cwd, command, purpose")
            if check.get("status") not in {"planned", "passed", "blocked"}:
                errors.append(f"{task_id}: invalid verification status")

    visited, active = set(), set()

    def visit(task_id):
        if task_id in active:
            errors.append(f"dependency cycle at {task_id}")
            return
        if task_id in visited or task_id not in by_id:
            return
        active.add(task_id)
        for dep in by_id[task_id].get("depends_on", []):
            visit(dep)
        active.remove(task_id)
        visited.add(task_id)

    for task_id in by_id:
        visit(task_id)

    # Every repeated exact ownership path must be ordered by dependencies.
    def ancestors(task_id, seen=None):
        seen = set() if seen is None else seen
        for dep in by_id.get(task_id, {}).get("depends_on", []):
            if dep not in seen:
                seen.add(dep)
                ancestors(dep, seen)
        return seen

    owners = {}
    for task in tasks:
        for path in task.get("owns", []):
            if ":" not in path:
                errors.append(f"{task['id']}: ownership path needs repo prefix: {path}")
            for other in owners.get(path, []):
                if other not in ancestors(task["id"]) and task["id"] not in ancestors(other):
                    errors.append(f"unordered ownership overlap: {other}, {task['id']}: {path}")
            owners.setdefault(path, []).append(task["id"])

    markdown = [ROOT / "README.md", *sorted((ROOT / "docs").rglob("*.md"))]
    links_checked = 0
    for path in markdown:
        content = path.read_text()
        for number, line in enumerate(content.splitlines(), 1):
            if line != line.rstrip():
                errors.append(f"trailing whitespace: {path.relative_to(ROOT)}:{number}")
        if content.count("```") % 2:
            errors.append(f"unclosed code fence: {path.relative_to(ROOT)}")
        for destination in re.findall(r"(?<!!)\[[^\]]+\]\(([^\s)]+)\)", content):
            parsed = urlsplit(destination.strip("<>"))
            if parsed.scheme or not parsed.path:
                continue
            target = (path.parent / unquote(parsed.path)).resolve()
            if not target.exists():
                errors.append(f"broken local link in {path.relative_to(ROOT)}: {destination}")
            links_checked += 1

    if errors:
        return finish(errors)
    statuses = ", ".join(
        f"{sum(task['status'] == status for task in tasks)} {status}"
        for status in ("planned", "in_progress", "complete")
        if any(task["status"] == status for task in tasks)
    )
    print(f"PASS: {len(markdown)} Markdown files, {len(tasks)} work packages ({statuses}), "
          f"matching dependency catalog, acyclic dependencies, ordered exact ownership, "
          f"{links_checked} local links, clean Markdown whitespace")
    print("Scope: document consistency only; product tests and external links are not executed.")
    return 0


def finish(errors):
    for error in errors:
        print(f"FAIL: {error}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
