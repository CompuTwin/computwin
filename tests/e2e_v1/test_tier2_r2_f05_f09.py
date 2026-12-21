"""Tier 2 Boundary, Corner, and Negative E2E tests for R2 Features F5-F9 (30 cases)."""
from __future__ import annotations

import json
from pathlib import Path

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _write_basic(tmp: Path, name: str, v: str, specs: dict, tcl: str = "") -> Path:
    files: dict[str, object] = {
        "design.v": v,
        "specifications.json": specs,
        "design.json": {
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "specifications": ["specifications.json"],
            "constraints": ["constraints.tcl"] if tcl else [],
        },
    }
    if tcl:
        files["constraints.tcl"] = tcl
    return h.write_project(tmp / name, files)


# ---------------------------------------------------------------------------
# Feature 5: R2 Synthesis (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F5-T2-01",
    tier=2,
    features=("F5",),
    title="Negative: RT_ALLOWED_DEVICES referencing unknown spec ID fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t2_01_unknown_allowed_device_fails() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("f5.srv.v1", num_ports=1),
            h.make_switch_spec("f5.sw.v1", num_ports=2, switch_tier="leaf"),
            h.make_cable_spec("f5.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "f5.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "f5.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "f5.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    tcl = """
set_property RT_ALLOWED_DEVICES {does.not.exist.v1} [get_cells leaf]
"""
    with h.temp_workspace("f05_t2_01_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="unknown RT_ALLOWED_DEVICES", expected_any_tokens=("does.not.exist", "allowed", "spec", "unknown"), build_graph_dir=graph)


@case(
    "F5-T2-02",
    tier=2,
    features=("F5",),
    title="Negative: insufficient switch port count under RT_ALLOWED_DEVICES is infeasible",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t2_02_infeasible_allowed_device_port_count() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("fi.srv.v1", num_ports=1),
            h.make_switch_spec("fi.sw4.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("fi.sw2.v1", num_ports=2, switch_tier="leaf"),
            h.make_cable_spec("fi.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "fi.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "fi.sw4.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "fi.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [3:0] s, sp;
    srv n0(.uplink(s[0]));
    srv n1(.uplink(s[1]));
    srv n2(.uplink(s[2]));
    srv n3(.uplink(s[3]));
    sw leaf(.p(sp));
    cab c0(.a(s[0]), .b(sp[0]));
    cab c1(.a(s[1]), .b(sp[1]));
    cab c2(.a(s[2]), .b(sp[2]));
    cab c3(.a(s[3]), .b(sp[3]));
endmodule
"""
    tcl = """
set_property RT_ALLOWED_DEVICES {fi.sw2.v1} [get_cells leaf]
"""
    with h.temp_workspace("f05_t2_02_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="2-port switch forced on 4-port instance", build_graph_dir=graph)


@case(
    "F5-T2-03",
    tier=2,
    features=("F5",),
    title="Negative: infeasible parameter_domains vs oversubscription search fails loudly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t2_03_infeasible_parameter_domain_search() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pd.srv.v1", num_ports=1),
            h.make_switch_spec("pd.sw.v1", num_ports=8, switch_tier="leaf"),
            h.make_switch_spec("pd.sp.v1", num_ports=8, switch_tier="spine"),
            h.make_cable_spec("pd.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "pd.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pd.sw.v1" *) module sw(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "pd.sp.v1" *) module sp(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "pd.cab.v1" *) module cab(inout wire a, b); endmodule
module design #(parameter integer UPLINKS = 1);
    wire [3:0] h;
    wire [7:0] lp, spp;
    sw leaf(.p(lp));
    sp spine(.p(spp));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin : srvs
        srv n(.uplink(h[i]));
        cab cs(.a(h[i]), .b(lp[i]));
    end endgenerate
    generate for (i = 0; i < UPLINKS; i = i + 1) begin : ups
        cab cu(.a(lp[4 + i]), .b(spp[i]));
    end endgenerate
endmodule
"""
    tcl = """
set_property RT_BANDWIDTH_DOWNLINKS [get_pins -glob {srvs[*]/n/uplink}] [get_cells .]
"""
    # Use design.json parameter_domains so solver searches UPLINKS in {1, 2} against 1:1 oversubscription
    tcl = """
set_property RT_BANDWIDTH_DOWNLINKS [get_pins -glob {srvs[*]/n/uplink}] [get_cells leaf]
set_property RT_BANDWIDTH_UPLINKS [get_pins -glob {ups[*]/cu/a}] [get_cells leaf]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells leaf]
"""
    with h.temp_workspace("f05_t2_03_") as tmp:
        src = tmp / "src"
        h.write_project(
            src,
            {
                "design.v": v,
                "specifications.json": specs,
                "constraints.tcl": tcl,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": ["constraints.tcl"],
                    "parameter_domains": {"UPLINKS": [1, 2]},
                },
            },
        )
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="4 downlinks with UPLINKS in {1,2} cannot satisfy 1:1 oversubscription", build_graph_dir=graph)


@case(
    "F5-T2-04",
    tier=2,
    features=("F5",),
    title="Negative: port pool width mismatch against Verilog port width fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t2_04_port_pool_width_mismatch_fails() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pp.srv.v1", num_ports=1),
            {
                "id": "pp.sw.v1",
                "revision": "1",
                "kind": "switch",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    # Declared pool width=4, while Verilog module declares [1:0]
                    "p": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "allowed": ["p0", "p1", "p2", "p3"], "width": 4}},
                },
                "terminals": [{"id": f"p{i}", "modes": ["eth100"]} for i in range(4)],
                "modes": [h.make_mode("eth100", "ethernet", 100_000_000_000, 1)],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}, "switch_tier": "leaf"},
            },
            h.make_cable_spec("pp.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "pp.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pp.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "pp.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    with h.temp_workspace("f05_t2_04_") as tmp:
        src = _write_basic(tmp, "src", v, specs)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="pool width mismatch", build_graph_dir=graph)


@case(
    "F5-T2-05",
    tier=2,
    features=("F5",),
    title="Negative: link_requests naming nonexistent route/stock or empty admissible set fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t2_05_link_request_infeasible_stock_fails() -> None:
    with h.temp_workspace("f05_t2_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("tests/fixtures/verilog/ranked-route-stock", src, "design.json")
        # Force cable stock shorter than 3D distance in constraints/design
        dev_path = src / "devices.json"
        if dev_path.is_file():
            doc = json.loads(dev_path.read_text())
            for c in doc.get("components", []):
                if c.get("kind") in ("cable", "cable_assembly"):
                    c.setdefault("cable", {})["length"] = {"value": {"literal": 1}, "unit": "millimeters"}
            dev_path.write_text(json.dumps(doc, indent=2))
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="too-short stock cable on ranked-route-stock", build_graph_dir=graph)


@case(
    "F5-T2-06",
    tier=2,
    features=("F5",),
    title="Negative: --deny-warning verify.IsolationIndependence rejects warning-only isolation path",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t2_06_ranked_search_denies_only_warning_candidate() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("rk2.srv.v1", num_ports=2),
            h.make_switch_spec("rk2.sw_warn.v1", num_ports=4, switch_tier="leaf"),
            h.make_cable_spec("rk2.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "rk2.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "rk2.sw_warn.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "rk2.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [1:0] s0, s1;
    wire [3:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab ca0(.a(s0[0]), .b(sp[0]));
    cab ca1(.a(s1[0]), .b(sp[1]));
    cab cb0(.a(s0[1]), .b(sp[2]));
    cab cb1(.a(s1[1]), .b(sp[3]));
endmodule
"""
    tcl = """
create_network_domain dom_a
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[0]}] [get_pins {n1/uplink[0]}]] [get_domains dom_a]
create_network_domain dom_b
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[1]}] [get_pins {n1/uplink[1]}]] [get_domains dom_b]
create_plane plane_a
create_plane plane_b
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_a] [get_planes plane_a]
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_b] [get_planes plane_b]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes plane_a] [get_planes plane_b]] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
set_property RT_CONTRACT_SEVERITY {warning} $c
"""
    with h.temp_workspace("f05_t2_06_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        res = h.run_cli(["validate", "--deny-warning", "verify.IsolationIndependence", str(src / "design.json")], source_compile=True)
        h.assert_negative(res, context="denied isolation warning", expected_any_tokens=("Isolation", "warning", "denied"))


# ---------------------------------------------------------------------------
# Feature 6: R2 Pin Tables, Power Trees, Connector Faces & Media (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F6-T2-01",
    tier=2,
    features=("F6",),
    title="Negative: vendor_pin_tables CSV mismatch against package specification fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t2_01_vendor_pin_table_mismatch_fails() -> None:
    with h.temp_workspace("f06_t2_01_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die-fursoy", src, "design.json")
        csv_path = src / "vendor/fs-package-pins.csv"
        txt = csv_path.read_text()
        # Mutate a pin mapping in CSV so it disagrees with package spec
        mutated = txt.replace("B2,", "Z99,", 1) if "B2," in txt else (txt + "\nFAKE_PAD,fake_sig,1\n")
        h.check(mutated != txt, "failed to mutate fs-package-pins.csv")
        csv_path.write_text(mutated)
        res = h.run_cli(["validate", str(entry)], source_compile=True)
        h.assert_negative(res, context="pin table mismatch", expected_any_tokens=("pin", "Z99", "table", "mismatch"))


@case(
    "F6-T2-02",
    tier=2,
    features=("F6",),
    title="Negative: P1:DownstreamPowerBudget overload fails cleanly naming scope and current limit",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t2_02_downstream_power_budget_overload_fails() -> None:
    with h.temp_workspace("f06_t2_02_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src, "design.json")
        pwr = src / "power.json"
        txt = pwr.read_text()
        old = '"current_limit_ma": 16000'
        h.check(old in txt, "expected pdu_in current_limit_ma: 16000 in site-to-die/power.json")
        pwr.write_text(txt.replace(old, '"current_limit_ma": 300', 1))
        graph = tmp / "pwr_fail.graph"
        res = h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="P1 overload", expected_any_tokens=("P1", "300", "limit", "budget"), build_graph_dir=graph)


@case(
    "F6-T2-03",
    tier=2,
    features=("F6",),
    title="Negative: P2:PowerLinkCompatibility voltage range mismatch fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t2_03_power_voltage_compatibility_mismatch_fails() -> None:
    with h.temp_workspace("f06_t2_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src, "design.json")
        pwr = src / "power.json"
        txt = pwr.read_text()
        old = '{"id": "buck_out", "protocol": "power", "voltage_min_mv": 855, "voltage_max_mv": 945,'
        new = '{"id": "buck_out", "protocol": "power", "voltage_min_mv": 1045, "voltage_max_mv": 1155,'
        h.check(old in txt, "missing buck_out target in power.json")
        pwr.write_text(txt.replace(old, new, 1))
        res = h.run_cli(["validate", str(entry)], source_compile=True)
        h.assert_negative(res, context="P2 voltage mismatch", expected_tokens=("P2:PowerLinkCompatibility",))


@case(
    "F6-T2-04",
    tier=2,
    features=("F6",),
    title="Negative: P3:PowerLoadSourced unsourced required power terminal fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t2_04_unsourced_power_load_fails_p3() -> None:
    # Build minimal server+PSU without connecting PSU power output to server power_in
    pwr_mode = {"id": "dc12", "protocol": "power", "voltage_min_mv": 11400, "voltage_max_mv": 12600, "current_limit_ma": 50000}
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            {
                "id": "p3.load.v1",
                "revision": "1",
                "kind": "computer",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "pwr_in": {"direction": "in", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["vin"]}},
                },
                "terminals": [{"id": "vin", "modes": ["dc12"], "power": {"role": "sink", "typical_mw": 100000, "max_mw": 150000}}],
                "modes": [{"id": "dc12", "protocol": "power", "voltage_min_mv": 11400, "voltage_max_mv": 12600, "current_draw_ma": 10000}],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
            },
            {
                "id": "p3.wire.v1",
                "revision": "1",
                "kind": "cable",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
                    "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}},
                },
                "terminals": [{"id": "a", "modes": ["dc12"]}, {"id": "b", "modes": ["dc12"]}],
                "modes": [pwr_mode],
                "cable": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
                "facts": {},
            },
        ],
    }
    v = """
(* blackbox, rt_spec = "p3.load.v1" *) module loaddev(input wire pwr_in); endmodule
module design;
    wire dangling;
    loaddev ld(.pwr_in(dangling));
endmodule
"""
    with h.temp_workspace("f06_t2_04_") as tmp:
        src = _write_basic(tmp, "src", v, specs)
        res = h.run_cli(["validate", str(src / "design.json")], source_compile=True)
        h.assert_negative(res, context="unsourced power sink", expected_any_tokens=("P3", "PowerLoadSourced", "power", "vin"))


@case(
    "F6-T2-05",
    tier=2,
    features=("F6",),
    title="Negative: MK7:ConnectorMating mismatch (same-gender connector mating refusal)",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t2_05_connector_mating_mismatch_fails_mk7() -> None:
    with h.temp_workspace("f06_t2_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src, "design.json")
        pwr = src / "power.json"
        sn = src / "site-and-network.json"
        ptxt = pwr.read_text()
        stxt = sn.read_text()
        old_p = '{"id": "ac", "modes": ["psu_ac_in"], "connector": "IecC14"}'
        new_p = '{"id": "ac", "modes": ["psu_ac_in"], "connector": "IecC13"}'
        old_s = '{"id": "ac", "modes": ["node_ac_in"], "export": {"instance": ["psu"], "interface": "ac", "bit": 0}, "connector": "IecC14"}'
        new_s = '{"id": "ac", "modes": ["node_ac_in"], "export": {"instance": ["psu"], "interface": "ac", "bit": 0}, "connector": "IecC13"}'
        h.check(old_p in ptxt and old_s in stxt, "expected IecC14 fields in site-to-die JSON")
        pwr.write_text(ptxt.replace(old_p, new_p, 1))
        sn.write_text(stxt.replace(old_s, new_s, 1))
        res = h.run_cli(["validate", str(entry)], source_compile=True)
        h.assert_negative(res, context="MK7 same-gender mismatch", expected_tokens=("MK7:ConnectorMating", "IecC13", "does not mate"))


@case(
    "F6-T2-06",
    tier=2,
    features=("F6",),
    title="Negative: exported cable_requirements mismatch against multimode cable fails cleanly (RT-ARCH-1009)",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
    pending_milestone="M2",
    pending_reason="Cable requirements across multimode/exported modules (RT-ARCH-1009)",
)
def test_f06_t2_06_cable_requirements_mismatch_fails() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    m400 = h.make_mode("eth400", "ethernet", 400_000_000_000, 4)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("cr2.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("cr2.sw.v1", num_ports=2, modes=["eth400"], mode_defs=[m400]),
            h.make_cable_spec("cr2.cab.v1", length_mm=1500, modes=["eth100", "eth400"], mode_defs=[m100, m400]),
            h.make_rack_spec("cr2.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "cr2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "cr2.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "cr2.cab.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "cr2.rack.v1" *)
module pod(inout wire up);
    wire s0;
    srv n0(.uplink(s0));
    assign up = s0;
endmodule
module design;
    wire u0, u1;
    wire [1:0] sp;
    pod p0(.up(u0));
    pod p1(.up(u1));
    sw leaf(.p(sp));
    cab c0(.a(u0), .b(sp[0]));
    cab c1(.a(u1), .b(sp[1]));
endmodule
"""
    with h.temp_workspace("f06_t2_06_") as tmp:
        src = _write_basic(tmp, "src", v, specs)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="incompatible eth100 server vs eth400 switch across exported rack", build_graph_dir=graph)


# ---------------------------------------------------------------------------
# Feature 7: R2 Aggregate Bandwidth, Path Modes & Optical Loss (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F7-T2-01",
    tier=2,
    features=("F7",),
    title="Negative: RT_MAX_OVERSUBSCRIPTION {1 1} breached by 2:1 fan-in fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t2_01_oversubscription_breach_fails() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("os.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("os.sw.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("os.sp.v1", num_ports=2, switch_tier="spine", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("os.cab.v1", length_mm=1000, modes=["eth100"], mode_defs=[m100]),
        ],
    }
    v = """
(* blackbox, rt_spec = "os.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "os.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "os.sp.v1" *) module sp(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "os.cab.v1" *) module cab(inout wire a, b); endmodule
module boundary;
    wire s0, s1;
    wire [3:0] lp;
    wire [1:0] spp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(lp));
    sp spine(.p(spp));
    cab d0(.a(s0), .b(lp[0]));
    cab d1(.a(s1), .b(lp[1]));
    cab u0(.a(lp[2]), .b(spp[0]));
endmodule
module design; boundary b(); endmodule
"""
    tcl = """
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {b/n0/uplink}] [get_pins {b/n1/uplink}]] [get_cells b]
set_property RT_BANDWIDTH_UPLINKS [get_pins {b/leaf/p[2]}] [get_cells b]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells b]
"""
    with h.temp_workspace("f07_t2_01_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="2:1 breaches 1:1", expected_any_tokens=("oversubscription", "bandwidth", "infeasible", "exceed"), build_graph_dir=graph)


@case(
    "F7-T2-02",
    tier=2,
    features=("F7",),
    title="Negative: RT_BANDWIDTH_DOWNLINK_CELLS naming portless or dangling hierarchy cell rejected",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t2_02_bandwidth_cell_dangling_port_rejected() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_switch_spec("dl.sw.v1", num_ports=2, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("dl.cab.v1", length_mm=1000, modes=["eth100"], mode_defs=[m100]),
        ],
    }
    v = """
(* blackbox, rt_spec = "dl.sw.v1" *) module sw(inout wire [1:0] p); endmodule
module stub(inout wire a); endmodule
module boundary;
    wire loose;
    wire [1:0] lp;
    stub dangling(.a(loose));
    sw spine(.p(lp));
endmodule
module design; boundary b(); endmodule
"""
    tcl = """
set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells b/dangling] [get_cells b]
set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells b/spine] [get_cells b]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells b]
"""
    with h.temp_workspace("f07_t2_02_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="dangling cell membership", expected_any_tokens=("reaches 0", "dangling", "pin", "declare"), build_graph_dir=graph)


@case(
    "F7-T2-03",
    tier=2,
    features=("F7",),
    title="Negative: RT_REQUIRE_MODE forcing unsupported mode on net fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t2_03_require_unsupported_mode_fails() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    m400 = h.make_mode("eth400", "ethernet", 400_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("rm.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("rm.sw.v1", num_ports=2, modes=["eth100", "eth400"], mode_defs=[m100, m400]),
            h.make_cable_spec("rm.cab.v1", length_mm=1000, modes=["eth100", "eth400"], mode_defs=[m100, m400]),
        ],
    }
    v = """
(* blackbox, rt_spec = "rm.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "rm.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "rm.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    tcl = """
set_property RT_REQUIRE_MODE eth400 [get_nets s0]
"""
    with h.temp_workspace("f07_t2_03_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="RT_REQUIRE_MODE unsupported eth400", expected_any_tokens=("eth400", "mode", "require"), build_graph_dir=graph)


@case(
    "F7-T2-04",
    tier=2,
    features=("F7",),
    title="Negative: optical insertion loss & reach exceeded on OM3 cable fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t2_04_optical_loss_or_reach_exceeded_fails() -> None:
    m_opt = {
        "id": "eth100_sr",
        "protocol": "ethernet",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 100_000_000_000},
        "fiber_type": "multimode",
        "max_channel_insertion_loss": {"value": {"literal": 1500}, "unit": "millidecibels"},
        "reach": {"by_grade": {"om3": {"value": {"literal": 70000}, "unit": "millimeters"}}},
    }
    specs = {
        "format": "computwin.specifications.v1",
        "connectors": [{
            "id": "TestOpt2",
            "kind": "optical",
            "positions": 2,
            "active_pairs": [{"tx_position": 0, "rx_position": 1}],
            "mated_pair_loss": {"millidecibels": 1000, "source": h.CONFIGURED_SOURCE},
        }],
        "components": [
            h.make_server_spec("ol.srv.v1", num_ports=1, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestOpt2"),
            h.make_switch_spec("ol.sw.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestOpt2"),
            h.make_cable_spec(
                "ol.fib.v1",
                length_mm=120000,  # exceeds OM3 70m reach AND loss > 1500 mdB (2 mated pairs = 2000 mdB)
                modes=["eth100_sr"],
                mode_defs=[m_opt],
                connector="TestOpt2",
                extra_cable={
                    "fiber_strands": {"literal": 2},
                    "positions": {"literal": 2},
                    "attenuation": {"value": {"literal": 3500}, "unit": "millidecibels_per_kilometer"},
                    "fiber": {"type": "multimode", "grade": "om3"},
                    "polarity": "type_a",
                },
            ),
        ],
    }
    v = """
(* blackbox, rt_spec = "ol.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "ol.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "ol.fib.v1" *) module fib(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    fib f0(.a(s0), .b(sp[0]));
    fib f1(.a(s1), .b(sp[1]));
endmodule
"""
    with h.temp_workspace("f07_t2_04_") as tmp:
        src = _write_basic(tmp, "src", v, specs)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="optical loss/reach exceeded", expected_any_tokens=("optical", "loss", "reach", "om3"), build_graph_dir=graph)


@case(
    "F7-T2-05",
    tier=2,
    features=("F7",),
    title="Negative: --constraints strict rejects optical budget violation disclosed under --constraints warn",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t2_05_deny_optical_warning_fails() -> None:
    m_opt = {
        "id": "eth100_sr",
        "protocol": "ethernet",
        "lanes": {"literal": 4},
        "rate_bps": {"literal": 100_000_000_000},
        "fiber_type": "multimode",
        "max_channel_insertion_loss": {"value": {"literal": 1000}, "unit": "millidecibels"},
        "reach": {"value": {"literal": 100000}, "unit": "millimeters"},
    }
    specs = {
        "format": "computwin.specifications.v1",
        "connectors": [{
            "id": "TestOptWarn",
            "kind": "optical",
            "positions": 8,
            "active_pairs": [
                {"tx_position": 0, "rx_position": 7},
                {"tx_position": 1, "rx_position": 6},
                {"tx_position": 2, "rx_position": 5},
                {"tx_position": 3, "rx_position": 4},
            ],
            "mated_pair_loss": {"millidecibels": 350, "source": h.CONFIGURED_SOURCE},
        }],
        "components": [
            h.make_server_spec("ow.srv.v1", num_ports=1, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestOptWarn"),
            h.make_switch_spec("ow.sw.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestOptWarn"),
            h.make_cable_spec(
                "ow.fib.v1",
                length_mm=50000,
                modes=["eth100_sr"],
                mode_defs=[m_opt],
                connector="TestOptWarn",
                extra_cable={
                    "fiber_strands": {"literal": 8},
                    "positions": {"literal": 8},
                    "attenuation": {"value": {"literal": 25000}, "unit": "millidecibels_per_kilometer"},
                    "fiber": {"type": "multimode", "grade": "om4"},
                    "polarity": "type_b",
                },
            ),
        ],
    }
    v = """
(* blackbox, rt_spec = "ow.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "ow.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "ow.fib.v1" *) module fib(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    fib f0(.a(s0), .b(sp[0]));
    fib f1(.a(s1), .b(sp[1]));
endmodule
"""
    with h.temp_workspace("f07_t2_05_") as tmp:
        src = _write_basic(tmp, "src", v, specs)
        graph = tmp / "fail.graph"
        # Under --constraints strict, optical insertion loss budget exceedance must fail build (NOT polarity)
        res = h.run_cli(["build", "--constraints", "strict", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="strict optical insertion loss budget fails", expected_any_tokens=("insertion loss", "budget", "millidecibels"), build_graph_dir=graph)
        h.check("polarity" not in res.combined.lower(), f"unexpected polarity failure instead of insertion loss:\n{res.combined}")
        # Under --constraints warn, the same violation is disclosed in optical_findings
        warn_doc = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", "--constraints", "warn", "--format", "json", str(src / "design.json")], source_compile=True), "warn optical"),
            "warn optical",
        )
        h.check(warn_doc["passed"] is True and len(warn_doc.get("optical_findings", [])) > 0, f"expected optical_findings in warn mode: {warn_doc}")


@case(
    "F7-T2-06",
    tier=2,
    features=("F7",),
    title="Boundary: exact RT_MAX_OVERSUBSCRIPTION {2 1} passes at 2:1 and fails at 3:1",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t2_06_oversubscription_exact_boundary() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("eb.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("eb.sw.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("eb.sp.v1", num_ports=2, switch_tier="spine", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("eb.cab.v1", length_mm=1000, modes=["eth100"], mode_defs=[m100]),
        ],
    }
    v = """
(* blackbox, rt_spec = "eb.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "eb.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "eb.sp.v1" *) module sp(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "eb.cab.v1" *) module cab(inout wire a, b); endmodule
module boundary;
    wire s0, s1, s2;
    wire [3:0] lp;
    wire [1:0] spp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    srv n2(.uplink(s2));
    sw leaf(.p(lp));
    sp spine(.p(spp));
    cab d0(.a(s0), .b(lp[0]));
    cab d1(.a(s1), .b(lp[1]));
    cab d2(.a(s2), .b(lp[2]));
    cab u0(.a(lp[3]), .b(spp[0]));
endmodule
module design; boundary b(); endmodule
"""
    tcl_pass = """
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {b/n0/uplink}] [get_pins {b/n1/uplink}]] [get_cells b]
set_property RT_BANDWIDTH_UPLINKS [get_pins {b/leaf/p[3]}] [get_cells b]
set_property RT_MAX_OVERSUBSCRIPTION {2 1} [get_cells b]
"""
    tcl_fail = """
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {b/n0/uplink}] [get_pins {b/n1/uplink}] [get_pins {b/n2/uplink}]] [get_cells b]
set_property RT_BANDWIDTH_UPLINKS [get_pins {b/leaf/p[3]}] [get_cells b]
set_property RT_MAX_OVERSUBSCRIPTION {2 1} [get_cells b]
"""
    with h.temp_workspace("f07_t2_06_") as tmp:
        src_ok = _write_basic(tmp, "ok", v, specs, tcl_pass)
        h.assert_ok(h.run_cli(["validate", str(src_ok / "design.json")], source_compile=True), "exact 2:1 passes")
        src_fail = _write_basic(tmp, "fail", v, specs, tcl_fail)
        graph_fail = tmp / "fail.graph"
        h.assert_negative(
            h.run_cli(["build", str(src_fail / "design.json"), "-o", str(graph_fail)], source_compile=True),
            context="3:1 exceeds 2:1",
            build_graph_dir=graph_fail,
        )


# ---------------------------------------------------------------------------
# Feature 8: R2 Planes, Isolation Contracts & Wiring Polarity (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F8-T2-01",
    tier=2,
    features=("F8",),
    title="Negative: RT_CONTRACT_DISJOINT {switch} violated on shared switch fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t2_01_disjoint_switch_violation_fails() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("iso.srv.v1", num_ports=2),
            h.make_switch_spec("iso.sw.v1", num_ports=4, switch_tier="leaf"),
            h.make_cable_spec("iso.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "iso.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "iso.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "iso.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [1:0] s0, s1;
    wire [3:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw shared_sw(.p(sp));
    cab ca0(.a(s0[0]), .b(sp[0]));
    cab ca1(.a(s1[0]), .b(sp[1]));
    cab cb0(.a(s0[1]), .b(sp[2]));
    cab cb1(.a(s1[1]), .b(sp[3]));
endmodule
"""
    tcl = """
create_network_domain dom_a
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[0]}] [get_pins {n1/uplink[0]}]] [get_domains dom_a]
create_network_domain dom_b
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[1]}] [get_pins {n1/uplink[1]}]] [get_domains dom_b]
create_plane pa
create_plane pb
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_a] [get_planes pa]
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_b] [get_planes pb]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes pa] [get_planes pb]] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
"""
    with h.temp_workspace("f08_t2_01_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="disjoint switch violation", expected_any_tokens=("shared_sw", "disjoint", "isolation", "plane"), build_graph_dir=graph)


@case(
    "F8-T2-02",
    tier=2,
    features=("F8",),
    title="Negative: endpoint computer cell listed in RT_PLANE_ELEMENTS is rejected",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t2_02_endpoint_in_plane_elements_rejected() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("ep.srv.v1", num_ports=1),
            h.make_switch_spec("ep.sw.v1", num_ports=2),
            h.make_cable_spec("ep.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "ep.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "ep.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "ep.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    tcl = """
create_plane badp
set_property RT_PLANE_ELEMENTS [get_cells n0] [get_planes badp]
"""
    with h.temp_workspace("f08_t2_02_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        res = h.run_cli(["validate", str(src / "design.json")], source_compile=True)
        h.assert_negative(res, context="endpoint in RT_PLANE_ELEMENTS", expected_any_tokens=("endpoint", "plane"))


@case(
    "F8-T2-03",
    tier=2,
    features=("F8",),
    title="Negative: warning-disclosures fixture fails strictly under --deny-warning verify.IsolationIndependence",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t2_03_deny_isolation_warning_fails() -> None:
    with h.temp_workspace("f08_t2_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("tests/fixtures/verilog/warning-disclosures", src, "design.json")
        res = h.run_cli(["validate", "--deny-warning", "verify.IsolationIndependence", str(entry)], source_compile=True)
        h.assert_negative(res, context="deny IsolationIndependence", expected_any_tokens=("IsolationIndependence", "warning", "denied"))


@case(
    "F8-T2-04",
    tier=2,
    features=("F8",),
    title="Negative: invalid optical panel polarity/strand_continuity fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t2_04_panel_polarity_rule_mismatch_fails() -> None:
    m_opt = {
        "id": "eth100_sr",
        "protocol": "ethernet",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 100_000_000_000},
        "fiber_type": "multimode",
        "max_channel_insertion_loss": {"value": {"literal": 3000}, "unit": "millidecibels"},
    }
    specs = {
        "format": "computwin.specifications.v1",
        "connectors": [{
            "id": "PnlOpt2",
            "kind": "optical",
            "positions": 2,
            "active_pairs": [{"tx_position": 0, "rx_position": 1}],
            "mated_pair_loss": {"millidecibels": 200, "source": h.CONFIGURED_SOURCE},
        }],
        "components": [
            h.make_server_spec("pn.srv.v1", num_ports=1, modes=["eth100_sr"], mode_defs=[m_opt], connector="PnlOpt2"),
            h.make_switch_spec("pn.sw.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="PnlOpt2"),
            h.make_rack_spec("pn.rack.v1"),
            h.make_cable_spec(
                "pn.fib.v1",
                length_mm=5000,
                modes=["eth100_sr"],
                mode_defs=[m_opt],
                connector="PnlOpt2",
                extra_cable={"fiber_strands": {"literal": 2}, "positions": {"literal": 2}, "fiber": {"type": "multimode", "grade": "om4"}, "polarity": "type_a"},
            ),
            {
                "id": "pn.panel.v1",
                "revision": "1",
                "kind": "panel",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "front": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["f0", "f1"]}},
                    "back": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b0", "b1"]}},
                },
                "terminals": [{"id": t, "modes": ["eth100_sr"], "connector": "PnlOpt2"} for t in ("f0", "f1", "b0", "b1")],
                "modes": [m_opt],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
                "panel": {
                    "front": ["f0", "f1"],
                    "back": ["b0", "b1"],
                    "wiring": "straight_through",
                    "strand_continuity": "identity",
                    "mated_pairs": 99,  # wrong pair count!
                    "fiber": {"type": "multimode", "grade": "om4"},
                    "face_adapter": {"front": "key_up_key_down", "back": "key_up_key_down"},
                    "fiber_map": "crossed",
                },
            },
        ],
    }
    v = """
(* blackbox, rt_spec = "pn.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pn.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "pn.fib.v1" *) module fib(inout wire a, b); endmodule
(* blackbox, rt_spec = "pn.panel.v1" *) module pnl(inout wire [1:0] front, back); endmodule
(* rt_spec = "pn.rack.v1" *)
module rk;
    wire s0, s1;
    wire [1:0] pf, pb, sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    pnl pp(.front(pf), .back(pb));
    sw leaf(.p(sp));
    fib f0(.a(s0), .b(pf[0]));
    fib f1(.a(s1), .b(pf[1]));
    fib b0(.a(pb[0]), .b(sp[0]));
    fib b1(.a(pb[1]), .b(sp[1]));
endmodule
module design; rk rack(); endmodule
"""
    with h.temp_workspace("f08_t2_04_") as tmp:
        src = _write_basic(tmp, "src", v, specs)
        res = h.run_cli(["validate", str(src / "design.json")], source_compile=True)
        h.assert_negative(res, context="bad panel mated_pairs", expected_any_tokens=("panel", "mated_pairs", "99"))


@case(
    "F8-T2-05",
    tier=2,
    features=("F8",),
    title="Boundary: RT_CONTRACT_ALLOW_SHARED permits only named switch and rejects a second unlisted switch",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t2_05_allow_shared_does_not_excuse_unlisted_switch() -> None:
    with h.temp_workspace("f08_t2_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/dual-rail-clos", src, "design.json")
        # Re-check that dual-rail-clos has valid isolation; construct two shared switches where only 1 is allowed
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("al.srv.v1", num_ports=4),
                h.make_switch_spec("al.sw.v1", num_ports=4, switch_tier="leaf"),
                h.make_cable_spec("al.cab.v1", length_mm=1000),
            ],
        }
        v = """
(* blackbox, rt_spec = "al.srv.v1" *) module srv(inout wire [3:0] uplink); endmodule
(* blackbox, rt_spec = "al.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "al.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [3:0] s0, s1, p1, p2;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw sw_allowed(.p(p1));
    sw sw_extra(.p(p2));
    cab a0(.a(s0[0]), .b(p1[0]));
    cab a1(.a(s1[0]), .b(p1[1]));
    cab b0(.a(s0[1]), .b(p1[2]));
    cab b1(.a(s1[1]), .b(p1[3]));
    cab a2(.a(s0[2]), .b(p2[0]));
    cab a3(.a(s1[2]), .b(p2[1]));
    cab b2(.a(s0[3]), .b(p2[2]));
    cab b3(.a(s1[3]), .b(p2[3]));
endmodule
"""
        tcl = """
create_network_domain dom_a1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[0]}] [get_pins {n1/uplink[0]}]] [get_domains dom_a1]
create_network_domain dom_a2
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[2]}] [get_pins {n1/uplink[2]}]] [get_domains dom_a2]
create_network_domain dom_b1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[1]}] [get_pins {n1/uplink[1]}]] [get_domains dom_b1]
create_network_domain dom_b2
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[3]}] [get_pins {n1/uplink[3]}]] [get_domains dom_b2]
create_plane pa
create_plane pb
set_property RT_PLANE_ELEMENTS [concat [get_cells sw_allowed] [get_cells sw_extra]] [get_planes pa]
set_property RT_PLANE_ELEMENTS [concat [get_cells sw_allowed] [get_cells sw_extra]] [get_planes pb]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes pa] [get_planes pb]] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
set_property RT_CONTRACT_ALLOW_SHARED [get_cells sw_allowed] $c
"""
        src2 = _write_basic(tmp, "src2", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src2 / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="unlisted sw_extra caught despite sw_allowed", expected_any_tokens=("sw_extra", "disjoint", "isolation"), build_graph_dir=graph)


@case(
    "F8-T2-06",
    tier=2,
    features=("F8",),
    title="Negative: exterior switch group plane disjoint violation across composed bridge (RT-ARCH-1913)",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
    pending_milestone="M3",
    pending_reason="Exterior switch group composition & disjointness error reporting (RT-ARCH-1913)",
)
def test_f08_t2_06_exterior_switch_group_disjoint_breach() -> None:
    # Require disjoint {switch} across routed vs observer on the F8-T1-03 shape where pods share exterior spine
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("ex.srv.v1", num_ports=1),
            h.make_switch_spec("ex.leaf.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("ex.spine.v1", num_ports=4, switch_tier="spine"),
            h.make_cable_spec("ex.fib.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "ex.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "ex.leaf.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "ex.spine.v1" *) module sp(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "ex.fib.v1" *) module fib(inout wire a, b); endmodule
module pod(inout wire [1:0] up);
    wire s0, s1;
    wire [3:0] lp;
    srv a(.uplink(s0));
    srv b(.uplink(s1));
    sw leaf(.p(lp));
    fib f0(.a(s0), .b(lp[0]));
    fib f1(.a(s1), .b(lp[1]));
    assign up = lp[3:2];
endmodule
module design;
    wire [1:0] u0, u1;
    wire [3:0] spp;
    sp outside(.p(spp));
    pod p0(.up(u0));
    pod p1(.up(u1));
    fib x0(.a(u0[0]), .b(spp[0]));
    fib x1(.a(u1[0]), .b(spp[1]));
    fib y0(.a(u0[1]), .b(spp[2]));
    fib y1(.a(u1[1]), .b(spp[3]));
endmodule
"""
    tcl = """
create_plane p_one
create_plane p_two
set_property RT_PLANE_ELEMENTS [get_cells outside] [get_planes p_one]
set_property RT_PLANE_ELEMENTS [get_cells outside] [get_planes p_two]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes p_one] [get_planes p_two]] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
"""
    with h.temp_workspace("f08_t2_06_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="exterior switch overlap", expected_any_tokens=("outside", "disjoint", "isolation"), build_graph_dir=graph)


# ---------------------------------------------------------------------------
# Feature 9: R2 Latency Spread, Unknown Optics & 3D Geometry (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F9-T2-01",
    tier=2,
    features=("F9",),
    title="Negative: RT_MAX_LATENCY_PS exceeded by switch + cable + optic sum fails cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t2_01_max_latency_exceeded_fails() -> None:
    m_sw = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, forwarding_latency={"value": {"literal": 500_000}, "unit": "picoseconds"})
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("lt.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[h.make_mode("eth100", "ethernet", 100_000_000_000, 1)]),
            h.make_switch_spec("lt.sw.v1", num_ports=2, modes=["eth100"], mode_defs=[m_sw]),
            h.make_cable_spec(
                "lt.cab.v1",
                length_mm=10000,
                modes=["eth100"],
                mode_defs=[h.make_mode("eth100", "ethernet", 100_000_000_000, 1)],
                extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}},
            ),
        ],
    }
    v = """
(* blackbox, rt_spec = "lt.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "lt.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "lt.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    tcl = """
create_network_domain dom
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink}] [get_pins {n1/uplink}]] [get_domains dom]
set_property RT_MAX_LATENCY_PS 200000 [get_domains dom]
"""
    with h.temp_workspace("f09_t2_01_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="latency > 200 ns (200000 ps)", expected_any_tokens=("latency", "200000", "600", "exceed"), build_graph_dir=graph)


@case(
    "F9-T2-02",
    tier=2,
    features=("F9",),
    title="Negative: RT_MAX_LATENCY_PAIR_SPREAD_PS violated by asymmetric cable lengths",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t2_02_latency_spread_exceeded_fails() -> None:
    m_sw = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, forwarding_latency={"value": {"literal": 200_000}, "unit": "picoseconds"})
    m_nic = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 1000}, "unit": "picoseconds"})
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("sp.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m_nic]),
            h.make_switch_spec("sp.sw.v1", num_ports=3, modes=["eth100"], mode_defs=[m_sw]),
            h.make_cable_spec("sp.short.v1", length_mm=1000, modes=["eth100"], mode_defs=[m_nic], extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}}),
            h.make_cable_spec("sp.long.v1", length_mm=100000, modes=["eth100"], mode_defs=[m_nic], extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}}),
        ],
    }
    v = """
(* blackbox, rt_spec = "sp.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "sp.sw.v1" *) module sw(inout wire [2:0] p); endmodule
(* blackbox, rt_spec = "sp.short.v1" *) module cshort(inout wire a, b); endmodule
(* blackbox, rt_spec = "sp.long.v1" *) module clong(inout wire a, b); endmodule
module design;
    wire s0, s1, s2;
    wire [2:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    srv n2(.uplink(s2));
    sw leaf(.p(sp));
    cshort c0(.a(s0), .b(sp[0]));
    cshort c1(.a(s1), .b(sp[1]));
    clong c2(.a(s2), .b(sp[2]));
endmodule
"""
    tcl = """
create_network_domain dom
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink}] [get_pins {n1/uplink}] [get_pins {n2/uplink}]] [get_domains dom]
set_property RT_MAX_LATENCY_PAIR_SPREAD_PS 10000 [get_domains dom]
"""
    with h.temp_workspace("f09_t2_02_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="latency spread > 10 ns (10000 ps)", expected_any_tokens=("spread", "latency", "10000"), build_graph_dir=graph)


@case(
    "F9-T2-03",
    tier=2,
    features=("F9",),
    title="Negative/Boundary: unstated latency reports unknown (never 0) and negative RT_MAX_LATENCY_PS is rejected",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t2_03_deny_unknown_latency_fails() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("uk.srv.v1", num_ports=1),
            h.make_switch_spec("uk.sw.v1", num_ports=2),
            h.make_cable_spec("uk.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "uk.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "uk.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "uk.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    tcl = """
create_network_domain dom
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink}] [get_pins {n1/uplink}]] [get_domains dom]
set_property RT_MAX_LATENCY_PS 1000000 [get_domains dom]
"""
    with h.temp_workspace("f09_t2_03_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        # Unstated forwarding/optic latency must yield explicit `unknown` state (never 0) and fail negative/tight latency or invalid property check
        insp = h.parse_json_stdout(h.assert_ok(h.run_cli(["inspect", str(src / "design.json")], source_compile=True), "inspect unknown"), "inspect unknown")
        lb = insp.get("producer_facts", {}).get("latency_bounds", {})
        h.check("unknown" in json.dumps(lb).lower(), f"expected unknown latency state (never 0): {lb}")
        # Negative bound RT_MAX_LATENCY_PS -1 must be rejected cleanly
        (src / "constraints.tcl").write_text(
            "create_network_domain dom\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink}] [get_pins {n1/uplink}]] [get_domains dom]\nset_property RT_MAX_LATENCY_PS -1 [get_domains dom]\n"
        )
        res = h.run_cli(["validate", str(src / "design.json")], source_compile=True)
        h.assert_negative(res, context="negative RT_MAX_LATENCY_PS rejected", expected_any_tokens=("latency", "-1", "non-negative", "invalid"))


@case(
    "F9-T2-04",
    tier=2,
    features=("F9",),
    title="Negative: 3D rack placement exceeding stock cable length fails verify.CableLengthFeasibility",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t2_04_3d_rack_distance_exceeds_stock_cable() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("g3.srv.v1", num_ports=1),
            h.make_switch_spec("g3.sw.v1", num_ports=2),
            h.make_cable_spec("g3.short.v1", length_mm=500),
            h.make_rack_spec("g3.rack.v1", width_mm=600, height_mm=2000, depth_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "g3.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "g3.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "g3.short.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "g3.rack.v1" *) module rk0(inout wire out); srv n(.uplink(out)); endmodule
(* rt_spec = "g3.rack.v1" *) module rk1(inout wire out); wire [1:0] p; sw l(.p(p)); assign out = p[0]; endmodule
module design;
    wire w0, w1;
    rk0 r0(.out(w0));
    rk1 r1(.out(w1));
    cab c(.a(w0), .b(w1));
endmodule
"""
    tcl = """
set_property RT_POSITION_MM {0 0 0} [get_cells r0]
set_property RT_POSITION_MM {20000 0 0} [get_cells r1]
"""
    with h.temp_workspace("f09_t2_04_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        res = h.run_cli(["validate", "--deny-warning", "verify.CableLengthFeasibility", str(src / "design.json")], source_compile=True)
        h.assert_negative(res, context="3D distance 20m exceeds 0.5m cable", expected_any_tokens=("CableLengthFeasibility", "500", "length", "reach"))


@case(
    "F9-T2-05",
    tier=2,
    features=("F9",),
    title="Negative: malformed 2-tuple RT_POSITION_MM rejected cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t2_05_malformed_3d_position_rejected() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("bad3.srv.v1", num_ports=1),
            h.make_switch_spec("bad3.sw.v1", num_ports=2),
            h.make_cable_spec("bad3.cab.v1", length_mm=1000),
            h.make_rack_spec("bad3.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "bad3.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "bad3.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "bad3.cab.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "bad3.rack.v1" *) module rk(inout wire out); srv n(.uplink(out)); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    rk r0(.out(s0));
    rk r1(.out(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    tcl = """
set_property RT_POSITION_MM {100 200} [get_cells r0]
"""
    with h.temp_workspace("f09_t2_05_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        res = h.run_cli(["validate", str(src / "design.json")], source_compile=True)
        h.assert_negative(res, context="2-tuple RT_POSITION_MM rejected")


@case(
    "F9-T2-06",
    tier=2,
    features=("F9",),
    title="Negative: placement-dependent optic latency fails latency bound across repeated scope",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t2_06_placement_dependent_optic_latency_over_bound() -> None:
    m_sw = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, forwarding_latency={"value": {"literal": 200_000}, "unit": "picoseconds"})
    m_opt = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 150_000}, "unit": "picoseconds"})
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("op2.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m_opt]),
            h.make_switch_spec("op2.sw.v1", num_ports=4, modes=["eth100"], mode_defs=[m_sw]),
            h.make_cable_spec(
                "op2.cab.v1",
                length_mm=1000,
                modes=["eth100"],
                mode_defs=[m_opt],
                extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}},
            ),
        ],
    }
    v = """
(* blackbox, rt_spec = "op2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "op2.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "op2.cab.v1" *) module cab(inout wire a, b); endmodule
module pod;
    wire s0, s1;
    wire [3:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
module design;
    pod p0();
    pod p1();
endmodule
"""
    tcl = """
current_block pod {
    create_network_domain dom
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink}] [get_pins {n1/uplink}]] [get_domains dom]
    set_property RT_MAX_LATENCY_PS 400000 [get_domains dom]
}
"""
    with h.temp_workspace("f09_t2_06_") as tmp:
        src = _write_basic(tmp, "src", v, specs, tcl)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="optic + switch latency exceeds 400 ns", expected_tokens=("p0/n0/nic0 -> p0/n1/nic0", "510000 ps", "400000 ps", "110000 ps"), build_graph_dir=graph)
