# Cut-sheet samples

Observed cable data in CSV form, for `gather` and `diff`. A cut sheet describes
as-built data; it is not a design language. The
[observation guide](../../docs/site/cli/docs/samples/cutsheets.md) explains how
`gather`, `plan` and `diff` use it.

| File | Contents |
| --- | --- |
| `sample_cutsheet.csv` | The as-built cut sheet of the `cutsheet-sample-infer` project: 14 devices and 16 links |
| `sample_devices.json` | Device metadata for it (`computwin.cutsheet-devices/v1`): classification and dimensions |
| `sample_cutsheet_panels.csv` | A cut sheet with typed panel faces and one decommissioned row |
| `sample_cutsheet_panels.panels.json` | Its panel contract (`computwin.cutsheet-panels/v1`) |
| `sample_cutsheet_panels.devices.json` | Its device metadata (`computwin.cutsheet-devices/v1`) |
| `datacenter/` | Realistic hall sheets cut from a reference model, for `init --from-cutsheet` (below) |
| `walkthrough/` | Five small CSVs: direct links, a redundant CLOS, a panel trace, a vendor export with custom headers, and opaque names |

## Gather the sample

The sample matches the native project
[cutsheet-sample-infer](../designs/cutsheet-sample-infer/README.md). From the
repository root:

```sh
computwin design examples/designs/cutsheet-sample-infer/design.v -w /tmp/computwin-cutsheet
computwin gather examples/cutsheets/sample_cutsheet.csv --provider csv --medium fiber \
  --devices examples/cutsheets/sample_devices.json -w /tmp/computwin-cutsheet
```

`gather` reports 14 devices and 16 links. The CSV has no `medium` column, so
`--medium fiber` supplies it for every row. From a source checkout without the
installed binary, replace `computwin` with `cargo run --locked -p fabric-cli --`.

## Gather the panel sample

`sample_cutsheet_panels.csv` has a row with status `decommissioned` (row 18) and
panel rows that need their typed contract. Author the decommissioned-row policy
with `--decommissioned exclude` (or `include`) and load the contract with
`--panels`:

```sh
computwin design examples/designs/cutsheet-sample-infer/design.v -w /tmp/computwin-panels
computwin gather examples/cutsheets/sample_cutsheet_panels.csv --provider csv --medium fiber \
  --devices examples/cutsheets/sample_cutsheet_panels.devices.json \
  --decommissioned exclude --panels examples/cutsheets/sample_cutsheet_panels.panels.json \
  -w /tmp/computwin-panels
```

`gather` reports 10 devices and 8 links, and prints what it did with every row:
16 rows gathered, row 18 excluded as decommissioned, no blank rows, no ignored
columns, and a panel contract of 2 panels with 16 face bindings. Add
`--dispositions-out FILE` to write that account as
`computwin.cutsheet-dispositions/v1` JSON. Without `--decommissioned`, `gather`
stops at row 18 and names the option; `--decommissioned include` imports row 18
as a cable, which the panel contract then rejects because panel port
`panels/pp-rack1/p5` has no authored binding. `diff` takes the same options.

## Bootstrap a design from a cut sheet

`datacenter/` holds sheets with the shape of a real export: vendor port names
(`swp33s1`, the SN5600 faceplate numbering), site device names, rack and U
columns and site labels. `datacenter/generate.py` cuts them from the reference
model `datacenter/reference/leaf-spine-hall/` (eight hosts, four SN5600 leaves,
two SN5600 spines, 32 cables), so the truth is known:

| File | Contents |
| --- | --- |
| `leaf-spine-hall.csv` | The clean sheet: 32 cables |
| `leaf-spine-hall.devices.json`, `leaf-spine-hall.bindings.json` | Exact device classes, and the leaves and spines bound to the SN5600 specifications |
| `leaf-spine-hall.messy.csv` | A spreadsheet export of the same hall: renamed headers, extra columns, padding, mixed case, two blank rows, a decommissioned row and a planned row |
| `leaf-spine-hall.mistakes.csv` | Planted mistakes: a crossed trunk leg, a wrong length and a cable to `spine-3`, which the device list lacks |
| `leaf-spine-hall.duplicate-port.csv` | Two cables on one port |

```sh
computwin init /tmp/computwin-hall --from-cutsheet examples/cutsheets/datacenter/leaf-spine-hall.csv \
  --devices examples/cutsheets/datacenter/leaf-spine-hall.devices.json \
  --bind examples/cutsheets/datacenter/leaf-spine-hall.bindings.json
computwin validate /tmp/computwin-hall/design.v
computwin diff /tmp/computwin-hall/design.v examples/cutsheets/datacenter/leaf-spine-hall.csv \
  --local-port-names --wiring-only \
  --devices examples/cutsheets/datacenter/leaf-spine-hall.devices.json
```

`init` reports 14 devices (6 bound, 8 stand-in stubs) and 32 cables, and writes
`design.v`, `design.json`, `specifications.json`, `constraints.tcl` and
`TODO.md`; `diff` reports 32 matched and nothing missing, unexpected or in
conflict. The messy sheet needs its policies and its extra columns named:

```sh
computwin init /tmp/computwin-hall-messy \
  --from-cutsheet examples/cutsheets/datacenter/leaf-spine-hall.messy.csv \
  --devices examples/cutsheets/datacenter/leaf-spine-hall.devices.json \
  --bind examples/cutsheets/datacenter/leaf-spine-hall.bindings.json \
  --decommissioned exclude --planned exclude --ignore-column "Owner,Notes,Install Date"
```

Importing the mistakes sheet succeeds and lists `spine-3` as unresolved; `diff`
of the design from the clean sheet against it finds the crossed leg (two missing,
two unexpected), the length (one conflict) and the cable to `spine-3` (one
missing, one unexpected). The duplicate-port sheet stops the import: `duplicate
endpoint observation 'leaf-3:swp2s0' on rows 3 and 5`. Not yet sampled: a
dual-rail fabric with shuffle panels, a power cut sheet, and a second header
block (the reader does not support one).
