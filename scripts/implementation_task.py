#!/usr/bin/env python3
"""Read-only task listing, prompt rendering and planning audits. Never dispatches work."""

import argparse
from collections import Counter
import json
from pathlib import Path
import sys


ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "docs/superpowers/plans/2026-10-06-racktwin-dispatch.json"
def blockers(task, data):
    tasks = {item["id"]: item for item in data["tasks"]}
    decisions = {item["id"]: item for item in data["decisions"]}
    environments = {item["id"]: item for item in data["environments"]}
    result = [name for name in task["depends_on"] if tasks[name]["status"] != "accepted"]
    result += [name for name in task["decisions"] if decisions[name]["status"] != "answered"]
    result += [name for name in task["environment"] if environments[name].get("status") != "available"]
    return result


def audit(data):
    errors = []
    tasks = data["tasks"]
    ids = [item["id"] for item in tasks]
    by_id = {item["id"]: item for item in tasks}
    if len(ids) != len(set(ids)):
        errors.append("duplicate packet IDs")
    parents = json.loads((ROOT / data["parent_manifest"]).read_text())
    parent_ids = {item["id"] for item in parents["tasks"]}
    decisions = {item["id"]: item for item in data["decisions"]}
    environments = {item["id"] for item in data["environments"]}
    required = ("title", "parents", "route", "repo", "reads", "writes", "interfaces", "steps", "acceptance", "verification")
    covered = set(data["already_complete"]) | {item["parent"] for item in data["deferred"]}
    for task in tasks:
        label = task["id"]
        for key in required:
            if not task.get(key):
                errors.append(f"{label}: missing {key}")
        if task["route"] not in data["routing"] or task["repo"] not in {"editor", "native"}:
            errors.append(f"{label}: invalid routing or repository")
        if task["status"] not in {"queued", "in_progress", "accepted", "blocked"}:
            errors.append(f"{label}: invalid status")
        if task["status"] == "accepted" and not (task.get("receipt") and task.get("receipt_sha256")):
            errors.append(f"{label}: accepted without a receipt and SHA-256")
        if not set(task["parents"]) <= parent_ids:
            errors.append(f"{label}: unknown parent work package")
        if len(task["reads"]) > 6:
            errors.append(f"{label}: split the initial reading list to at most six inputs")
        for key in ("starting_state", "excludes", "test_cases"):
            if key in task and (not isinstance(task[key], list)
                                or not task[key]
                                or any(not isinstance(item, str) or not item.strip() for item in task[key])):
                errors.append(f"{label}: {key} must be a nonempty list of instructions")
        covered.update(task["parents"])
        for dep in task["depends_on"]:
            if dep not in by_id or dep == label:
                errors.append(f"{label}: invalid dependency {dep}")
        for name in task["decisions"]:
            if name not in decisions or label not in decisions[name]["blocks"]:
                errors.append(f"{label}: inconsistent decision {name}")
        if not set(task["environment"]) <= environments:
            errors.append(f"{label}: unknown environment")
        for check in task["verification"]:
            if check.get("cwd") not in {"editor", "native"} or not check.get("command"):
                errors.append(f"{label}: invalid verification command")
            if check.get("availability") not in {"existing", "introduced-by-task", "dependency-output", "manual"}:
                errors.append(f"{label}: missing command availability")
    for decision in decisions.values():
        if decision["status"] == "answered" and not decision.get("answer"):
            errors.append(f"{decision['id']}: answered without a recorded answer")
        for task_id in decision["blocks"]:
            if task_id not in by_id or decision["id"] not in by_id[task_id]["decisions"]:
                errors.append(f"{decision['id']}: inconsistent blocked packet {task_id}")
    if covered != parent_ids:
        errors.append(f"parent coverage mismatch: {sorted(covered ^ parent_ids)}")
    checkpoint = data.get("current_checkpoint", {})
    checkpoint_task = by_id.get(checkpoint.get("task"), {})
    if (checkpoint_task.get("status") != "accepted"
            or not checkpoint.get("scope")
            or any(checkpoint.get(key) != checkpoint_task.get(key)
                   for key in ("receipt", "receipt_sha256"))):
        errors.append("current checkpoint must reference a matching accepted packet receipt")
    active, visited = set(), set()

    def visit(name):
        if name in active:
            errors.append(f"dependency cycle at {name}")
            return
        if name in visited or name not in by_id:
            return
        active.add(name)
        for dep in by_id[name]["depends_on"]:
            visit(dep)
        active.remove(name)
        visited.add(name)

    for name in by_id:
        visit(name)
    if errors:
        raise ValueError("\n".join(errors))
    return len(parent_ids)


def bullets(items):
    return "\n".join(f"- {item}" for item in items)


def render(task, data):
    pending = blockers(task, data)
    by_id = {item["id"]: item for item in data["tasks"]}
    checkpoint = data["current_checkpoint"]
    parts = [f"# {task['id']} {task['title']}",
             f"Parent packages: {', '.join(task['parents'])}. Suggested worker: {task['route']}. Status: {task['status']}.",
             "Implement this single bounded assignment. Reading this prompt does not authorize delegation or resolve its prerequisites.",
             f"Editor root: `{data['editor_root']}`. Native main: `{data['native_main']}` (currently read-only). "
             f"Native candidate at planning time: `{data['native_candidate']}`; use B01's accepted path for native work.",
             "Goal: language-neutral CompuTwin machine context in VS Code, static Python intent, and actual C layout/initialized-byte observations. "
             "Preserve the existing v1 schemas and implementation. Optional NumPy collection and a Rust adapter are outside the initial release.",
             "## Preconditions", bullets([f"Dependencies: {', '.join(task['depends_on']) or 'none'}",
             f"Unresolved prerequisites in the manifest: {', '.join(pending) or 'none; confirm the coordinator has assigned this packet'}"])]
    if task["status"] == "accepted":
        parts.append("This packet is already accepted. Use its receipt; do not repeat the assignment.")
    elif pending:
        parts.append("Do not start implementation while any listed prerequisite is unresolved.")
    elif task["status"] == "in_progress":
        parts.append("Resume the preserved unfinished implementation after coordinator assignment; it is not an accepted checkpoint.")
    parts.extend(["## Accepted implementation checkpoint",
                  f"{checkpoint['task']}: `{checkpoint['receipt']}` "
                  f"(SHA-256 `{checkpoint['receipt_sha256']}`). {checkpoint['scope']}",
                  "Use the receipt to confirm relevant inputs, not as additional required reading of every historical log."])
    if task["depends_on"]:
        handoffs = []
        for name in task["depends_on"]:
            dep = by_id[name]
            handoffs.append(f"{name}: `{dep['receipt']}` (SHA-256 `{dep['receipt_sha256']}`)."
                            if dep["status"] == "accepted" else f"{name}: {dep['status']}; no accepted handoff yet.")
        parts.extend(["## Dependency handoffs", bullets(handoffs)])
    for name in task["decisions"]:
        decision = next(item for item in data["decisions"] if item["id"] == name)
        parts.append(f"{name}: {decision['question']} Status: {decision['status']}. "
                     f"Recorded answer: {decision.get('answer', 'none; do not infer one from the recommendation')}.")
    for name in task["environment"]:
        environment = next(item for item in data["environments"] if item["id"] == name)
        parts.append(f"{name}: {environment['condition']}")
    if task.get("starting_state"):
        parts.extend(["## Starting state", bullets(task["starting_state"])])
    parts.extend(["## Working rules", bullets(data["rules"]),
                  "## Read only the relevant inputs", bullets(task["reads"]),
                  "Paths without a prefix belong to the packet's repository. `editor:` and `native:` override that root. "
                  + "A missing input produced by a prerequisite is a stop condition until its accepted change is integrated. "
                  "For large generated files or design documents, read only the referenced types or relevant sections.",
                  "## Owned writes", bullets(task["writes"]),
                  "## Shared integration files", bullets(task["shared_files"])
                  if task["shared_files"] else "None.",
                  "## Input and output boundary", task["interfaces"]])
    if task.get("excludes"):
        parts.extend(["## Outside this assignment", bullets(task["excludes"])])
    parts.extend(["## Steps",
                  "\n".join(f"{i}. {step}" for i, step in enumerate(task["steps"], 1)),
                  "## Acceptance", bullets(task["acceptance"])])
    if task.get("test_cases"):
        parts.extend(["## Concrete test cases", bullets(task["test_cases"])])
    parts.append("## Verification")
    for check in task["verification"]:
        parts.append(f"Working directory: {check['cwd']}. Command availability: {check['availability']}.\n\n```sh\n{check['command']}\n```")
    if task.get("note"):
        parts.extend(["## Task specific note", task["note"]])
    parts.extend(["## Return format", "Return changed files and behavior, commands with outcomes, the receipt and candidate identity, "
                  "and one concrete unresolved question if blocked. Stop when this packet is ready for coordinator review or needs escalation; do not start the next packet."])
    return "\n\n".join(parts) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["list", "ready", "show", "check"])
    parser.add_argument("task", nargs="?")
    args = parser.parse_args()
    try:
        data = json.loads(MANIFEST.read_text())
        parent_count = audit(data)
        if args.action == "check":
            print(f"PASS: {len(data['tasks'])} complete task packets, acyclic dependencies, {parent_count} parent packages covered, explicit decisions and command availability.")
            print("Scope: planning consistency only; no product test, permission or deployment is implied.")
        elif args.action in {"list", "ready"}:
            selected = data["tasks"] if args.action == "list" else [
                task for task in data["tasks"] if task["status"] in {"queued", "in_progress"} and not blockers(task, data)]
            for task in selected:
                waits = blockers(task, data)
                state = "needs " + ", ".join(waits) if waits and task["status"] != "accepted" else (
                    "resume unfinished work" if task["status"] == "in_progress" else
                    "eligible for assignment" if task["status"] == "queued" else task["status"])
                print(f"{task['id']:5} {task['route']:8} {task['title']} [{state}]")
            if args.action == "list":
                print("Routing:", dict(Counter(task["route"] for task in selected)))
            else:
                print(f"{len(selected)} eligible packets. Listing them does not assign or launch work.")
        else:
            task = next((item for item in data["tasks"] if item["id"] == args.task), None)
            if task is None:
                parser.error("show requires a valid task ID; use list")
            print(render(task, data), end="")
        return 0
    except (OSError, KeyError, ValueError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
