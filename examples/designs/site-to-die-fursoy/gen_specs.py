#!/usr/bin/env python3
"""Generate fursoy-package.json, the specifications of the site-to-die-fursoy package.

The package carries two dies joined by a 1093-bit die-to-die link, so the specifications
list one interface per port and one terminal per bit. Writing that by hand would drift from
rtl/fs_chip.v and rtl/fs_dram.v, so this script is the one source of the link's names and
widths; a test (crates/fabric-cli/tests/verilog_site_to_die_fursoy.rs) checks that the
checked-in JSON equals this script's output and that every link in package.v has a width
listed here.

    python3 gen_specs.py            print the JSON
    python3 gen_specs.py --write    rewrite fursoy-package.json beside this script
"""
import json
import os
import sys

SOURCE = {
    "title": "Configured illustrative part for the site-to-die-fursoy variant; not a vendor fact",
    "reference": "docs/tickets/799-one-physical-model-from-site-to-die.md",
    "revision": "1",
}

# The die-to-die link: (port name, width). Names are the ports of rtl/fs_chip.v and
# rtl/fs_dram.v, which are the SoC's DRAM controller ports with the _i/_o suffix dropped.
CHIP_TO_DRAM = [
    ("dram_clk", 1),
    ("dram_rst_n", 1),
    ("dram_req_valid", 1),
    ("dram_req_write", 1),
    ("dram_req_addr", 50),
    ("dram_req_wdata", 512),
    ("dram_req_mid", 3),
    ("dram_req_tag", 2),
    ("dram_rd_rsp_ready", 1),
]
DRAM_TO_CHIP = [
    ("dram_req_ready", 1),
    ("dram_rd_rsp_valid", 1),
    ("dram_rd_rsp_mid", 3),
    ("dram_rd_rsp_tag", 2),
    ("dram_rd_rsp_data", 512),
    ("dram_rd_rsp_error", 1),
    ("dram_wr_rsp_valid", 1),
]

MODES = {
    "clock": {"id": "clock", "protocol": "electrical"},
    "reset": {"id": "reset", "protocol": "electrical"},
    "irq": {"id": "irq", "protocol": "electrical"},
    "eth1g": {"id": "eth1g", "protocol": "ethernet", "rate_bps": {"literal": 1000000000}, "lanes": {"literal": 1}},
    "jtag": {"id": "jtag", "protocol": "jtag"},
    "d2d": {"id": "d2d", "protocol": "electrical"},
    "core_rail_in": {"id": "core_rail_in", "protocol": "power", "voltage_min_mv": 855, "voltage_max_mv": 945, "current_limit_ma": 16000},
    "dram_rail_in": {"id": "dram_rail_in", "protocol": "power", "voltage_min_mv": 855, "voltage_max_mv": 945, "current_limit_ma": 6000},
}


def bits(name, width):
    return [name] if width == 1 else [f"{name}{i}" for i in range(width)]


def fixed(terminals):
    return {"kind": "fixed", "terminals": terminals}


def iface(direction, terminals, required=False, granularity="pin"):
    out = {"direction": direction, "granularity": granularity, "binding": fixed(terminals)}
    if required:
        out["required"] = True
    return out


def link_ports(table, direction):
    """Interfaces and terminals of one die for one direction of the die-to-die link."""
    interfaces, terminals = {}, []
    for name, width in table:
        ids = bits(name, width)
        interfaces[name] = iface(direction, ids, required=True)
        terminals += [{"id": t, "modes": ["d2d"]} for t in ids]
    return interfaces, terminals


def chip():
    interfaces = {
        "clk": iface("input", ["clk"], True),
        "rst_n": iface("input", ["rst_n"], True),
        "ext_irq": iface("input", ["ext_irq"], True),
        "uart_tx": iface("output", ["uart_tx"], True),
        "tck": iface("input", ["tck"]),
        "tms": iface("input", ["tms"]),
        "tdi": iface("input", ["tdi"]),
        "tdo": iface("output", ["tdo"]),
        "vdd": iface("input", ["vdd"], True),
    }
    terminals = [
        {"id": "clk", "modes": ["clock"]},
        {"id": "rst_n", "modes": ["reset"]},
        {"id": "ext_irq", "modes": ["eth1g"]},
        {"id": "uart_tx", "modes": ["eth1g"]},
        {"id": "tck", "modes": ["jtag"]},
        {"id": "tms", "modes": ["jtag"]},
        {"id": "tdi", "modes": ["jtag"]},
        {"id": "tdo", "modes": ["jtag"]},
        {"id": "vdd", "modes": ["core_rail_in"]},
    ]
    for table, direction in ((CHIP_TO_DRAM, "output"), (DRAM_TO_CHIP, "input")):
        i, t = link_ports(table, direction)
        interfaces.update(i)
        terminals += t
    return component(
        "site-to-die-fursoy.chip.v1", "die", interfaces, terminals,
        ["clock", "reset", "eth1g", "jtag", "d2d", "core_rail_in"],
        {"power": {"value": {"literal": 13500}, "unit": "milliwatts"}, "power_basis": "configured"},
        {"allowed_parents": ["cpu_package"], "allowed_children": []},
    )


def dram():
    interfaces = {"vdd": iface("input", ["vdd"], True)}
    terminals = [{"id": "vdd", "modes": ["dram_rail_in"]}]
    for table, direction in ((CHIP_TO_DRAM, "input"), (DRAM_TO_CHIP, "output")):
        i, t = link_ports(table, direction)
        interfaces.update(i)
        terminals += t
    return component(
        "site-to-die-fursoy.dram.v1", "die", interfaces, terminals,
        ["d2d", "dram_rail_in"],
        {"power": {"value": {"literal": 3000}, "unit": "milliwatts"}, "power_basis": "configured"},
        {"allowed_parents": ["cpu_package"], "allowed_children": []},
    )


def package():
    balls = [
        # ball, function (the exported child port), die instance, interface mode, required
        ("A1", "clk", "die", "clock", True),
        ("A2", "rst_n", "die", "reset", True),
        ("B1", "ext_irq", "die", "eth1g", True),
        ("B2", "uart_tx", "die", "eth1g", True),
        ("C1", "tck", "die", "jtag", False),
        ("C2", "tms", "die", "jtag", False),
        ("C3", "tdi", "die", "jtag", False),
        ("C4", "tdo", "die", "jtag", False),
        ("D1", "vdd", "die", "core_rail_in", True),
        ("D2", "vddq", "dram", "dram_rail_in", True),
    ]
    interfaces, terminals = {}, []
    for ball, function, instance, mode, required in balls:
        direction = "input" if mode.endswith("_rail_in") else "inout"
        interfaces[function] = iface(direction, [ball], required)
        child = "vdd" if function == "vddq" else function
        terminals.append(
            {"id": ball, "modes": [mode], "export": {"instance": [instance], "interface": child, "bit": 0}}
        )
    return component(
        "site-to-die-fursoy.package.v1", "cpu_package", interfaces, terminals,
        ["clock", "reset", "eth1g", "jtag", "core_rail_in", "dram_rail_in"],
        {"width": {"value": {"literal": 35}, "unit": "millimeters"}, "height": {"value": {"literal": 2}, "unit": "millimeters"}, "depth": {"value": {"literal": 35}, "unit": "millimeters"}},
        {"allowed_parents": ["board"], "allowed_children": ["die", "internal_link"]},
    )


def d2d_link():
    return {
        "id": "site-to-die-fursoy.d2d.v1",
        "revision": "1",
        "kind": "internal_link",
        "source": SOURCE,
        "interfaces": {"a": iface("inout", ["a"], True), "b": iface("inout", ["b"], True)},
        "terminals": [{"id": "a", "modes": ["d2d"]}, {"id": "b", "modes": ["d2d"]}],
        "modes": [MODES["d2d"]],
        "facts": {},
        "internal_link": {"protocol": "electrical", "mode": "d2d", "topology": "point_to_point", "bidirectional": True},
    }


def component(ident, kind, interfaces, terminals, modes, facts, containment):
    return {
        "id": ident,
        "revision": "1",
        "kind": kind,
        "source": SOURCE,
        "interfaces": interfaces,
        "terminals": terminals,
        "modes": [MODES[m] for m in modes],
        "facts": facts,
        "containment": containment,
    }


def line(value):
    return json.dumps(value, separators=(", ", ": "))


def render(spec):
    """One component per block, one interface or terminal per line: reviewable and stable."""
    out = ['{', '  "format": ' + line(spec["format"]) + ',', '  "components": [']
    for n, comp in enumerate(spec["components"]):
        out.append("    {")
        keys = list(comp)
        for k, key in enumerate(keys):
            tail = "," if k + 1 < len(keys) else ""
            value = comp[key]
            if key == "interfaces":
                out.append('      "interfaces": {')
                names = list(value)
                for j, name in enumerate(names):
                    out.append(f"        {line(name)}: {line(value[name])}" + ("," if j + 1 < len(names) else ""))
                out.append("      }" + tail)
            elif key in ("terminals", "modes"):
                out.append(f'      "{key}": [')
                for j, item in enumerate(value):
                    out.append("        " + line(item) + ("," if j + 1 < len(value) else ""))
                out.append("      ]" + tail)
            else:
                out.append(f'      "{key}": {line(value)}' + tail)
        out.append("    }" + ("," if n + 1 < len(spec["components"]) else ""))
    out += ["  ]", "}"]
    return "\n".join(out) + "\n"


def generate():
    spec = {
        "format": "computwin.specifications.v1",
        "components": [package(), chip(), dram(), d2d_link()],
    }
    return render(spec)


if __name__ == "__main__":
    text = generate()
    json.loads(text)
    if "--write" in sys.argv[1:]:
        here = os.path.dirname(os.path.abspath(__file__))
        with open(os.path.join(here, "fursoy-package.json"), "w") as f:
            f.write(text)
    else:
        sys.stdout.write(text)
