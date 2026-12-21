# Observe CSV or NetBox data

Starting from a spreadsheet? [Import a cable sheet](../learning/hardware.md#cable-sheet) to create your first design.

Try [a local cable survey](#try-a-local-cable-survey) to see how a missing
observation appears in the plan. Only the CLI and Python are needed.

Save a native desired design with `design` before gathering observations into
its workspace. Workspace metadata lives in `workspace.json`. Desired models
and observed snapshots remain separate.

`gather` accepts a CSV cut sheet or the NetBox provider. Every CSV row needs a
physical medium: from a `medium` column (`fiber` or `copper`), or from
`--medium` for rows without one; the two must agree. A JSON field map translates custom column headers
to canonical fields; inline mappings can override entries. A row names the connector of each
end of its cable in the columns `connector_a` and `connector_b` (RT-ARCH-974); a sheet with
the single column `connector_type` is refused, and a row whose two ends differ is refused
by name because the importer builds one connector per cable segment. Map actual device
and port identities, never classifications guessed from names. Known desired
owners can provide exact classification; other devices require explicit metadata.
Missing dimensions remain unknown.

NetBox gathering uses the configured service URL and credentials, with optional
site filtering. Only gather from a service you are authorized to read. An
observation describes the collected data; it is not a deployment action.

`plan` compares the external cable projection of desired and observed states.
Review the differences before recording plan approval. Work-order exports
require a current approved plan bound to both input states. Changing either
state requires a fresh plan. `diff` compares two inputs directly without saving
a workspace plan.

`artifacts` exports schedules and BOMs. `costed-bom` uses JSON or CSV part prices;
unknown prices remain unpriced. `render-artifacts` writes files and work orders,
while `verify-artifacts --workspace <ws>` checks the resulting artifact set and
rejects it when it is stale for the workspace's current design, approved plan
or HEAD-desired change. The physical `apply`
entry point is unavailable; rendering files does not change installed hardware.

See the [agent CLI guide](https://github.com/CompuTwin/computwin/blob/main/docs/agent-cli-guide.md)
for runnable workspace commands and the command help for provider arguments.
The sample cut sheets and device metadata are described in
[examples/cutsheets](https://github.com/CompuTwin/computwin/blob/main/examples/cutsheets/README.md).

## Try a local cable survey

After [setting up the CLI](../learning/setup.md), run from the repository
root. Save a desired design and export its 16-cable schedule. The exercise
uses a **synthetic observation** and a fresh workspace under `/tmp`.

```sh
work=$(mktemp -d /tmp/computwin-survey.XXXXXX)
ws="$work/workspace"
computwin design examples/designs/minimal-leaf-spine/design.v -w "$ws"
computwin artifacts -w "$ws" -o "$work/export"
```

Imagine the survey is missing its last row and calls each cable a
`circuit`. Copy the other 15 rows and provide a field map for that header.
The schedule already supplies a `medium` for each cable.

```sh
python3 - "$work" <<'PYTHON'
import csv
import json
from pathlib import Path
import sys

root = Path(sys.argv[1])
with (root / 'export/cable_schedule.csv').open() as source:
    rows = list(csv.reader(source))
rows[0][0] = 'circuit'
with (root / 'observed.csv').open('w', newline='') as target:
    csv.writer(target).writerows(rows[:-1])
with (root / 'fields.json').open('w') as target:
    json.dump({'field_map': {'circuit': 'cable_id'}}, target)
PYTHON
computwin gather "$work/observed.csv" --provider csv --field-map-file "$work/fields.json" -w "$ws"
computwin plan -w "$ws"
```

Expect **15 matched, one missing**. For this example the missing link runs
from `hosts[7]/server/nic0` to `leaf_b/p3`. That tells you what the survey
failed to record. An incomplete survey and a physically absent cable could
produce the same difference. Check the installation before acting.

Now import the complete schedule as a second synthetic observation.

```sh
computwin gather "$work/export/cable_schedule.csv" --provider csv -w "$ws"
computwin plan -w "$ws"
computwin change log -w "$ws" --format json
```

Expect **16 matched, zero missing**. Both observations compare against the
same desired revision. The change log describes desired history. Gathering
an observation does not rewrite the design or the snapshot your agent used.
If an as-built difference is confirmed, review the design change, rebuild
and [give the new target to your agent](../learning/coding-agent.md#use-your-own-target).

## Export the reviewed example

Only for this disposable workspace, after reviewing the second plan, record
local approval and check the rendered files.

```sh
computwin plan -w "$ws" --approve
computwin render-artifacts -w "$ws" -o "$work/rendered"
computwin verify-artifacts --workspace "$ws" "$work/rendered"
```

For real reconciliation, use independently collected observations and your
organization's approval process. An exported schedule is never evidence
that a technician installed those cables.
