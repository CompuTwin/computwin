"""Small standard-library client for the CompuTwin CLI used by the web examples."""

import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "examples"


def require(test, message):
    if not test:
        raise ValueError(message)


def executable():
    installed = ROOT.parent.parent / "bin" / "computwin"
    binary = os.environ.get("COMPUTWIN_BIN") or (
        str(installed)
        if ROOT.parent.name == "share" and installed.is_file()
        else shutil.which("computwin")
    )
    require(binary, "Install CompuTwin or set COMPUTWIN_BIN to the built CLI.")
    path = Path(binary).resolve()
    require(path.is_file() and os.access(path, os.X_OK), f"Not an executable: {path}")
    return str(path)


def invoke(*args, expected_error=None):
    p = subprocess.run(
        [executable(), *args], text=True, capture_output=True, timeout=180, check=False
    )
    if expected_error:
        require(
            p.returncode and expected_error in p.stderr,
            "Unexpected negative control result: " + (p.stderr or p.stdout)[:500],
        )
        return expected_error
    require(p.returncode == 0, (p.stderr or p.stdout or "CLI command failed")[:800])
    return p.stdout


def build(name, *, parameters=None, cable_mm=None):
    """Leave the complete checked graph, including trust files, for further queries."""
    work = Path(tempfile.mkdtemp(prefix="computwin-"))
    project = EXAMPLES / "designs" / name
    if parameters or cable_mm is not None:
        # Stage only the files referenced by this example. The installed tree is read-only.
        manifest = json.loads((project / "design.json").read_text())
        for field in ["sources", "specifications", "constraints"]:
            files = []
            for item in manifest.get(field, []):
                dest = Path(item).name if item.startswith("../") else item
                out = work / dest
                out.parent.mkdir(parents=True, exist_ok=True)
                require(not out.exists(), f"Duplicate example input {dest}")
                shutil.copyfile(project / item, out)
                files.append(dest)
            manifest[field] = files
        for table in manifest.get("vendor_pin_tables", []):
            dest = work / table["path"]
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(project / table["path"], dest)
        if parameters:
            manifest["parameters"] = parameters
        (work / "design.json").write_text(json.dumps(manifest, indent=2) + "\n")
        project = work
        if cable_mm is not None:
            design = project / "design.v"
            old = "LENGTH_MM(6000)"
            source = design.read_text()
            require(source.count(old) == 1, "Expected one 6 m inter-rack cable")
            design.write_text(source.replace(old, f"LENGTH_MM({cable_mm})"))
    graph = work / (name + ".graph")
    invoke("build", project / "design.v", "--require-checked", "-o", graph)
    return graph


class Model:
    """Retain one frozen model for repeated queries and verify before returning results."""

    def __init__(self, graph):
        self.graph = graph
        self.index = 0

    def __enter__(self):
        self.child = subprocess.Popen(
            [executable(), "target", "session", self.graph, "--frozen"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )
        try:
            hello = json.loads(self.child.stdout.readline())
            require(hello.get("status") == "ready", "Could not open target session")
            self.target = hello["target"]
            checked = self.ask("validate", policy="require_checked", page_size=1000)
            authority, method = checked["authority"], "sealed model"
            if (
                checked["verdict"] == "unsupported"
                and self.graph.name == "vera-rubin-nvl72.graph"
            ):
                # The seal alone cannot rederive every reachability clause. Check the
                # exact source against the built model ID and its report instead.
                replay = json.loads(
                    invoke(
                        "validate",
                        self.graph,
                        "--require-checked",
                        "--sources",
                        self.graph.parent / "design.v",
                        "--format",
                        "json",
                    )
                )
                require(replay["passed"] is True, "Source replay failed")
                authority, method = replay["authority"], "checked source replay"
            else:
                require(checked["verdict"] == "valid", "Invalid or unsupported design")
            require(
                authority["policy_satisfied"]
                and authority["evidence_level"] == "checked",
                "This example requires a checked design.",
            )
            self.evidence = {
                "verification": method,
                "graph": str(self.graph),
                "model_id": self.target["source"]["sha256"],
                "snapshot": self.target["snapshot"]["fingerprint"],
                "warnings": [
                    c["check_name"]
                    for c in checked["items"]
                    if c["severity"] == "warning"
                ],
            }
            return self
        except BaseException:
            self.close()
            raise

    def close(self):
        self.child.stdin.close()
        self.child.stdout.close()
        try:
            self.child.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
            raise

    def __exit__(self, exc_type, exc, tb):
        try:
            if exc_type is None:
                require(
                    self.ask("verify")["verified"] is True,
                    "Model changed during queries",
                )
        finally:
            self.close()
        if exc_type is None:
            require(self.child.returncode == 0, "Target session failed")

    def ask(self, operation, **arguments):
        self.index += 1
        request = {
            "id": self.index,
            "protocol_version": 1,
            "operation": operation,
            "arguments": arguments,
        }
        print(json.dumps(request), file=self.child.stdin, flush=True)
        reply = json.loads(self.child.stdout.readline())
        require(
            reply.get("id") == self.index and reply.get("status") == "ok",
            str(reply.get("error", "Unexpected query response")),
        )
        body = reply["result"]
        require(body["snapshot"] == self.target["snapshot"], "Mixed snapshots")
        # The chosen per-owner queries fit on a page. Never plan on a partial answer.
        require(
            not body.get("next_cursor"),
            "Incomplete query result. Narrow the selected scope.",
        )
        return body

    def items(self, kind, properties=(), **options):
        if properties:
            options.update(include_properties=True, properties=list(properties))
        return self.ask("list", kinds=[kind], page_size=1000, **options)["items"]

    def connections(self, entity):
        return self.ask(
            "connections",
            entity=entity,
            direction="both",
            include_internal_ports=True,
            page_size=1000,
        )["items"]

    def brief(self):
        brief = json.loads(invoke("target", "brief", self.graph, "--json"))
        require(
            brief["source"]["sha256"] == self.evidence["model_id"], "Mismatched brief"
        )
        return brief["hardware_groups"]

    def fail(self, action, path):
        result = json.loads(
            invoke("simulate", self.graph, "--fail-" + action, path, "--json")
        )
        require(
            result["format"] == "computwin.simulation.v1"
            and result["model_id"] == self.evidence["model_id"],
            "The failure report does not match the checked graph",
        )
        (case,) = result["scenarios"]
        require(
            case["paths"] == [path] and case["action"] == action, "Wrong failure scope"
        )
        require(case["survivors"]["complete"], "Incomplete failure report")
        return case


def known(item, key):
    cell = item["properties"][key]
    require(cell["state"] == "known", f"Missing modeled fact {key}")
    return cell["value"]
