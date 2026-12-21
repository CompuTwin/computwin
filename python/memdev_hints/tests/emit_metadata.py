"""Test-only runtime witness for the shared literal-value and duplicate corpus."""
import json
from pathlib import Path

import memdev_hints
from memdev_hints import PreferMemory, get_workloads, workload

fixture = json.loads((Path(__file__).parent / "fixtures" / "metadata.json").read_text())
cases = []
for case in fixture["cases"]:
    def function():
        return 1
    try:
        if case["form"] == "workload":
            workload(**case["arguments"])(function)
            intent = get_workloads(function)[0].to_intent()
        else:
            intent = PreferMemory(**case["arguments"]).to_intent()
        cases.append({"id": case["id"], "intent": dict(intent)})
    except (TypeError, ValueError) as error:
        cases.append({"id": case["id"], "error": type(error).__name__})

duplicates = []
for case in fixture["duplicates"]:
    def function():
        return 1
    for arguments in reversed(case["declarations"]):
        workload(**arguments)(function)
    duplicates.append({"id": case["id"], "intents": [dict(value.to_intent()) for value in get_workloads(function)]})

print(json.dumps({"version": memdev_hints.__version__, "module_file": memdev_hints.__file__, "cases": cases, "duplicates": duplicates}))
