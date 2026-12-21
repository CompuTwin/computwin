#!/usr/bin/env python3
"""Cut the RT-ARCH-813 sample cut sheets from a built reference model.

The reference design (reference/leaf-spine-hall/design.v) is built with `computwin design`, its cable
schedule exported with `computwin artifacts`, and every sheet here is that schedule renamed the way a
site would name it: site device names (leaf-1, spine-2, host-03), the vendor port labels the model's
faceplate numbering gives (swp33s0 on an SN5600), rack and U columns, site labels. The truth is the
reference model, so a sheet's expected import is known.

    python3 -B examples/cutsheets/datacenter/generate.py --computwin target/debug/computwin --out DIR

Needs the pinned Verilog tools on PATH, as every computwin design does. Nothing is written outside
--out and a temporary workspace.
"""
import argparse
import csv
import io
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REFERENCE = HERE / "reference" / "leaf-spine-hall" / "design.v"

SPEC_FILE = "bundled:specifications/configured/hardware-reference.json"
LEAF_SPEC = "configured.hardware.nvidia-sn5600.leaf.v1"
SPINE_SPEC = "configured.hardware.nvidia-sn5600.spine.v1"

COLUMNS = [
    "cable_id", "a_device", "a_port", "b_device", "b_port", "connector_a", "connector_b",
    "strands", "length_m", "medium", "a_label", "b_label", "a_rack", "a_u", "b_rack", "b_u",
]


def run(command, work):
    result = subprocess.run(command, capture_output=True, text=True, cwd=work)
    if result.returncode != 0:
        sys.exit(f"{' '.join(map(str, command))} failed:\n{result.stdout}\n{result.stderr}")


def schedule(computwin, work):
    workspace = Path(work) / "workspace"
    run([computwin, "design", str(REFERENCE), "-w", str(workspace)], work)
    run([computwin, "artifacts", "-w", str(workspace)], work)
    with open(workspace / "artifacts" / "cable_schedule.csv", newline="") as handle:
        return list(csv.DictReader(handle))


def site_name(path):
    for pattern, template in (
        (r"host_racks\[(\d+)\]", "host-{:02d}"),
        (r"leaf_racks\[(\d+)\]", "leaf-{}"),
        (r"spine_racks\[(\d+)\]", "spine-{}"),
    ):
        match = re.search(pattern, path)
        if match:
            return template.format(int(match.group(1)) + 1)
    sys.exit(f"no site name for {path}")


def rack_name(path):
    for pattern, template in (
        (r"host_racks\[(\d+)\]", "H1-A{:02d}"),
        (r"leaf_racks\[(\d+)\]", "H1-B{:02d}"),
        (r"spine_racks\[(\d+)\]", "H1-C{:02d}"),
    ):
        match = re.search(pattern, path)
        if match:
            return template.format(int(match.group(1)) + 1)
    sys.exit(f"no rack name for {path}")


def port_label(row, side):
    """The vendor label where the model records one, else the host's own name for the port."""
    faceplate = row[f"{side}_faceplate"]
    if faceplate:
        return faceplate
    terminal = row[f"{side}_port"].rsplit("/", 1)[-1]
    if not terminal.startswith("nic"):
        sys.exit(f"no port label for {terminal}")
    return "eth" + terminal[len("nic"):]


def clean_rows(model):
    rows = []
    for number, row in enumerate(model, start=1):
        record = {
            "cable_id": f"C-{number:03d}",
            "connector_a": row["connector_a"],
            "connector_b": row["connector_b"],
            "strands": row["strands"],
            "length_m": row["length_m"],
            "medium": row["medium"],
        }
        for side in ("a", "b"):
            device = site_name(row[f"{side}_device"])
            port = port_label(row, side)
            rack = rack_name(row[f"{side}_device"])
            record[f"{side}_device"] = device
            record[f"{side}_port"] = port
            record[f"{side}_rack"] = rack
            record[f"{side}_u"] = row[f"{side}_u"]
            record[f"{side}_label"] = f"{rack}-U{int(row[f'{side}_u']):02d}-{port}"
        rows.append(record)
    return rows


def write_csv(path, header, rows):
    buffer = io.StringIO()
    writer = csv.writer(buffer, lineterminator="\n")
    writer.writerow(header)
    for row in rows:
        writer.writerow(row)
    Path(path).write_text(buffer.getvalue())


def table(rows):
    return [[row[column] for column in COLUMNS] for row in rows]


def find(rows, **fields):
    matches = [row for row in rows if all(row[key] == value for key, value in fields.items())]
    if len(matches) != 1:
        sys.exit(f"expected one row for {fields}, found {len(matches)}")
    return matches[0]


def devices_json(rows):
    names = sorted({row[f"{side}_device"] for row in rows for side in ("a", "b")})
    entries = []
    for name in names:
        if name.startswith("host-"):
            entries.append({"name": name, "type": "compute"})
        elif name.startswith("leaf-"):
            entries.append({"name": name, "type": "switch", "tier": "leaf"})
        else:
            entries.append({"name": name, "type": "switch", "tier": "spine"})
    return {
        "format": "computwin.cutsheet-devices/v1",
        "switch_tiers": ["leaf", "spine"],
        "devices": entries,
    }


def bindings_json(rows):
    names = sorted({row[f"{side}_device"] for row in rows for side in ("a", "b")})
    return {
        "format": "computwin.cutsheet-bindings/v1",
        "specifications": [SPEC_FILE],
        "devices": [
            {"names": [n for n in names if n.startswith("leaf-")], "specification": LEAF_SPEC},
            {"names": [n for n in names if n.startswith("spine-")], "specification": SPINE_SPEC},
        ],
    }


def messy_sheet(path, rows):
    """The shape of a real spreadsheet export: renamed headers, extra columns, padding, blank rows,
    mixed case and two rows nobody removed (one decommissioned, one planned)."""
    header = [
        "Cable ID", "A Device", "A Port", "B Device", "B Port", "Connector A", "Connector B",
        "Strands", "Length M", "Medium", "A Label", "B Label", "A Rack", "A U", "B Rack", "B U", "Status",
        "Owner", "Notes", "Install Date",
    ]
    out = []
    for index, row in enumerate(reversed(rows)):
        cells = table([row])[0]
        cells[9] = cells[9].capitalize()
        status = ["Active", "ACTIVE", "active "][index % 3]
        owner = "netops" if row["a_device"].startswith("host-") else "fabric"
        cells += [status, owner, "", f"2026-0{1 + index % 9}-1{index % 10}"]
        if index % 5 == 2:
            cells = [f" {cell} " for cell in cells]
        out.append(cells)
    blank = [""] * len(header)
    def uplink(cable_id, leaf, leaf_port, spine_port):
        number = int(leaf.split("-")[1])
        return {
            "cable_id": cable_id, "a_device": leaf, "a_port": leaf_port, "b_device": "spine-1",
            "b_port": spine_port, "connector_a": "Mpo12", "connector_b": "Mpo12", "strands": "12",
            "length_m": "12",
            "medium": "fiber", "a_label": "", "b_label": "", "a_rack": f"H1-B{number:02d}",
            "a_u": "41", "b_rack": "H1-C01", "b_u": "41",
        }

    old = uplink("OLD-017", "leaf-2", "swp40s0", "swp9s0")
    old_cells = table([old])[0] + ["Decommissioned", "fabric", "removed 2026-03", "2024-11-02"]
    new = uplink("NEW-001", "leaf-4", "swp35s0", "swp5s0")
    new_cells = table([new])[0] + ["Planned", "fabric", "ticket 4411", ""]
    out[7:7] = [blank]
    out[3:3] = [old_cells]
    out[20:20] = [blank]
    out[12:12] = [new_cells]
    write_csv(path, header, out)


def mistakes_sheet(path, rows):
    """A crossed trunk leg, a wrong length and a cable to a device the device list lacks."""
    rows = [dict(row) for row in rows]
    first = find(rows, a_device="leaf-1", a_port="swp33s0")
    second = find(rows, a_device="leaf-1", a_port="swp33s1")
    first["b_port"], second["b_port"] = second["b_port"], first["b_port"]
    find(rows, a_device="host-03", a_port="eth0")["length_m"] = "9"
    find(rows, a_device="leaf-4", a_port="swp34s1")["b_device"] = "spine-3"
    write_csv(path, COLUMNS, table(rows))


def duplicate_port_sheet(path, rows):
    """Two cables on one port."""
    rows = [dict(row) for row in rows]
    victim = find(rows, a_device="host-02", a_port="eth1")
    taken = find(rows, a_device="host-01", a_port="eth1")
    victim["b_device"], victim["b_port"] = taken["b_device"], taken["b_port"]
    write_csv(path, COLUMNS, table(rows))


def generate(computwin, out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="computwin-sheets-") as work:
        rows = clean_rows(schedule(computwin, work))
    write_csv(out / "leaf-spine-hall.csv", COLUMNS, table(rows))
    for name, document in (
        ("leaf-spine-hall.devices.json", devices_json(rows)),
        ("leaf-spine-hall.bindings.json", bindings_json(rows)),
    ):
        (out / name).write_text(json.dumps(document, indent=2) + "\n")
    messy_sheet(out / "leaf-spine-hall.messy.csv", rows)
    mistakes_sheet(out / "leaf-spine-hall.mistakes.csv", rows)
    duplicate_port_sheet(out / "leaf-spine-hall.duplicate-port.csv", rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--computwin", required=True, help="the computwin executable")
    parser.add_argument("--out", required=True, help="directory to write the sheets to")
    args = parser.parse_args()
    generate(args.computwin, args.out)


if __name__ == "__main__":
    main()
