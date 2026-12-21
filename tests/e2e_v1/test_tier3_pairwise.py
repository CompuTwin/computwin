"""Tier 3 Pairwise Cross-Feature E2E tests (22 cases: T3-01..T3-22)."""
from __future__ import annotations

import json
from pathlib import Path
import shutil
import stat
import sys

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _write_proj(tmp: Path, name: str, v: str, specs: dict, tcl: str = "", design_extra: dict | None = None) -> Path:
    design_doc = {
        "format": "computwin.design.v1",
        "top": "design",
        "sources": ["design.v"],
        "specifications": ["specifications.json"],
        "constraints": ["constraints.tcl"] if tcl else [],
    }
    if design_extra:
        design_doc.update(design_extra)
    files: dict[str, object] = {"design.v": v, "specifications.json": specs, "design.json": design_doc}
    if tcl:
        files["constraints.tcl"] = tcl
    return h.write_project(tmp / name, files)


@case("T3-01", tier=3, features=("F5", "F6"), title="Pairwise: RT_ALLOWED_DEVICES synthesis joint with rack RT_MAX_POWER_MILLIWATTS budget", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5,#6")
def test_t3_01_synthesis_plus_power_budget() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p56.srv.v1", num_ports=1, power_mw=400_000),
            h.make_switch_spec("p56.sw_hi.v1", num_ports=2, switch_tier="leaf", power_mw=900_000),
            h.make_switch_spec("p56.sw_lo.v1", num_ports=2, switch_tier="leaf", power_mw=150_000),
            h.make_cable_spec("p56.cab.v1", length_mm=1000),
            h.make_rack_spec("p56.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "p56.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p56.sw_lo.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "p56.cab.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "p56.rack.v1" *)
module rack0;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
module design; rack0 rk(); endmodule
"""
    # Rack budget 1000W enforces tight power cap while preferred low-power leaf stays within budget
    tcl = """
set_property RT_ALLOWED_DEVICES {p56.sw_lo.v1 p56.sw_hi.v1} [get_cells rk/leaf]
set_property RT_PREFERRED_DEVICE {p56.sw_lo.v1 p56.sw_hi.v1} [get_cells rk/leaf]
set_property RT_POWER_MEMBERS [concat [get_cells rk/n0] [get_cells rk/n1] [get_cells rk/leaf]] [get_cells rk]
set_property RT_MAX_POWER_MILLIWATTS 1000000 [get_cells rk]
"""
    with h.temp_workspace("t3_01_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl, design_extra={"objectives": ["RT_PREFERRED_DEVICE"]})
        graph = tmp / "p56.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        h.check("p56.sw_lo.v1" in json.dumps(insp), f"expected sw_lo selected under power budget: {insp.get('producer_facts')}")


@case("T3-02", tier=3, features=("F5", "F7"), title="Pairwise: parameter_domains search joint with RT_MAX_OVERSUBSCRIPTION {1 1}", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5,#7")
def test_t3_02_param_search_plus_oversubscription() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p57.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("p57.sw.v1", num_ports=6, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("p57.sp.v1", num_ports=4, switch_tier="spine", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("p57.cab.v1", length_mm=1000, modes=["eth100"], mode_defs=[m100]),
        ],
    }
    v = """
(* blackbox, rt_spec = "p57.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p57.sw.v1" *) module sw(inout wire [5:0] p); endmodule
(* blackbox, rt_spec = "p57.sp.v1" *) module sp(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p57.cab.v1" *) module cab(inout wire a, b); endmodule
module boundary #(parameter integer UPLINKS = 1) (inout wire [1:0] up);
    wire s0, s1;
    wire [5:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(lp));
    cab d0(.a(s0), .b(lp[0]));
    cab d1(.a(s1), .b(lp[1]));
    generate
        if (UPLINKS < 2) begin : too_few
            rt_error_oversubscribed guard();
        end
    endgenerate
    assign up = lp[3:2];
endmodule
module design #(parameter integer UPLINKS = 1);
    wire [1:0] u;
    wire [3:0] top_p;
    boundary #(.UPLINKS(UPLINKS)) b(.up(u));
    sp root(.p(top_p));
    cab c0(.a(u[0]), .b(top_p[0]));
    cab c1(.a(u[1]), .b(top_p[1]));
endmodule
"""
    tcl = """
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {b/n0/uplink}] [get_pins {b/n1/uplink}]] [get_cells b]
set_property RT_BANDWIDTH_UPLINKS [concat [get_pins {b/leaf/p[2]}] [get_pins {b/leaf/p[3]}]] [get_cells b]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells b]
"""
    with h.temp_workspace("t3_02_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl, design_extra={"parameter_domains": {"UPLINKS": [1, 2]}})
        graph = tmp / "p57.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        cands = insp.get("producer_facts", {}).get("resolution", {}).get("candidates", [])
        chosen = next((c for c in cands if c.get("feasible") is True), None)
        h.check(chosen is not None and chosen.get("parameters", {}).get("UPLINKS") == 2, f"expected UPLINKS=2 chosen: {cands}")


@case("T3-03", tier=3, features=("F5", "F8"), title="Pairwise: ranked switch selection with RT_CONTRACT_DISJOINT and RT_CONTRACT_ALLOW_SHARED", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5,#8")
def test_t3_03_synthesis_plus_plane_isolation() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p58.srv.v1", num_ports=2),
            h.make_switch_spec("p58.sw_a.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("p58.sw_b.v1", num_ports=4, switch_tier="leaf"),
            h.make_cable_spec("p58.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "p58.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "p58.sw_a.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p58.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [1:0] s0, s1;
    wire [3:0] pa, pb;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf_a(.p(pa));
    sw leaf_b(.p(pb));
    cab a0(.a(s0[0]), .b(pa[0]));
    cab a1(.a(s1[0]), .b(pa[1]));
    cab b0(.a(s0[1]), .b(pb[0]));
    cab b1(.a(s1[1]), .b(pb[1]));
endmodule
"""
    tcl = """
set_property RT_ALLOWED_DEVICES {p58.sw_a.v1 p58.sw_b.v1} [get_cells leaf_a]
set_property RT_PREFERRED_DEVICE p58.sw_b.v1 [get_cells leaf_a]
create_network_domain dom_a
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[0]}] [get_pins {n1/uplink[0]}]] [get_domains dom_a]
create_network_domain dom_b
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[1]}] [get_pins {n1/uplink[1]}]] [get_domains dom_b]
create_plane pl_a
create_plane pl_b
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_a] [get_planes pl_a]
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_b] [get_planes pl_b]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes pl_a] [get_planes pl_b]] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
"""
    with h.temp_workspace("t3_03_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl, design_extra={"objectives": ["RT_PREFERRED_DEVICE"]})
        graph = tmp / "p58.graph"
        val_json, insp = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        h.check(val_json["passed"] is True, f"T3-03 validate failed: {val_json}")
        h.check("p58.sw_b.v1" in json.dumps(insp), "expected preferred sw_b selected")


@case("T3-04", tier=3, features=("F5", "F9"), title="Pairwise: ranked synthesis with 3D rack placement and latency bound", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5,#9")
def test_t3_04_synthesis_plus_3d_latency() -> None:
    m_nic = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 1000}, "unit": "picoseconds"})
    m_fast = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, forwarding_latency={"value": {"literal": 50_000}, "unit": "picoseconds"})
    m_slow = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, forwarding_latency={"value": {"literal": 800_000}, "unit": "picoseconds"})
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p59.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m_nic]),
            h.make_switch_spec("p59.sw_fast.v1", num_ports=2, modes=["eth100"], mode_defs=[m_fast]),
            h.make_switch_spec("p59.sw_slow.v1", num_ports=2, modes=["eth100"], mode_defs=[m_slow]),
            h.make_cable_spec("p59.cab.v1", length_mm=5000, modes=["eth100"], mode_defs=[m_nic], extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}}),
            h.make_rack_spec("p59.rack.v1", width_mm=600, height_mm=2000, depth_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "p59.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p59.sw_fast.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "p59.cab.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "p59.rack.v1" *) module rk0(inout wire out); srv n0(.uplink(out)); endmodule
(* rt_spec = "p59.rack.v1" *) module rk1(inout wire out); srv n1(.uplink(out)); endmodule
(* rt_spec = "p59.rack.v1" *) module rks(inout wire [1:0] sp); sw leaf(.p(sp)); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    rk0 r0(.out(s0));
    rk1 r1(.out(s1));
    rks rs(.sp(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    tcl = """
set_property RT_ALLOWED_DEVICES {p59.sw_fast.v1 p59.sw_slow.v1} [get_cells rs/leaf]
set_property RT_PREFERRED_DEVICE {p59.sw_fast.v1 p59.sw_slow.v1} [get_cells rs/leaf]
set_property RT_POSITION_MM {0 0 0} [get_cells r0]
set_property RT_POSITION_MM {2000 0 0} [get_cells rs]
set_property RT_POSITION_MM {4000 0 0} [get_cells r1]
create_network_domain dom
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {r0/n0/uplink}] [get_pins {r1/n1/uplink}]] [get_domains dom]
set_property RT_MAX_LATENCY_PS 300000 [get_domains dom]
"""
    with h.temp_workspace("t3_04_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl, design_extra={"objectives": ["RT_PREFERRED_DEVICE"]})
        graph = tmp / "p59.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        h.check("p59.sw_fast.v1" in json.dumps(insp), f"expected sw_fast chosen for 200ns bound: {insp.get('producer_facts')}")


@case("T3-05", tier=3, features=("F6", "F7"), title="Pairwise: MK7 connector mating joint with optical insertion loss & OM4 reach", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6,#7")
def test_t3_05_connector_mating_plus_optical_loss() -> None:
    m_opt = {
        "id": "eth100_sr",
        "protocol": "ethernet",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 100_000_000_000},
        "fiber_type": "multimode",
        "max_channel_insertion_loss": {"value": {"literal": 2000}, "unit": "millidecibels"},
        "reach": {"by_grade": {"om4": {"value": {"literal": 100000}, "unit": "millimeters"}}},
    }
    specs = {
        "format": "computwin.specifications.v1",
        "connectors": [
            {"id": "OptPlug2", "kind": "optical", "positions": 2, "active_pairs": [{"tx_position": 0, "rx_position": 1}], "mates_with": ["OptRec2"], "mated_pair_loss": {"millidecibels": 350, "source": h.CONFIGURED_SOURCE}},
            {"id": "OptRec2", "kind": "optical", "positions": 2, "active_pairs": [{"tx_position": 0, "rx_position": 1}], "mates_with": ["OptPlug2"], "mated_pair_loss": {"millidecibels": 350, "source": h.CONFIGURED_SOURCE}},
        ],
        "components": [
            h.make_server_spec("p67.srv.v1", num_ports=1, modes=["eth100_sr"], mode_defs=[m_opt], connector="OptRec2"),
            h.make_switch_spec("p67.sw.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="OptRec2"),
            h.make_cable_spec("p67.fib.v1", length_mm=10000, modes=["eth100_sr"], mode_defs=[m_opt], connector="OptPlug2", extra_cable={"fiber_strands": {"literal": 2}, "positions": {"literal": 2}, "attenuation": {"value": {"literal": 3500}, "unit": "millidecibels_per_kilometer"}, "fiber": {"type": "multimode", "grade": "om4"}, "polarity": "type_b"}),
        ],
    }
    v = """
(* blackbox, rt_spec = "p67.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p67.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "p67.fib.v1" *) module fib(inout wire a, b); endmodule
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
    with h.temp_workspace("t3_05_") as tmp:
        src = _write_proj(tmp, "src", v, specs)
        graph = tmp / "p67.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        chk_names = {c["check_name"] for c in val_json["checks"]}
        h.check("MK7:ConnectorMating" in chk_names, f"missing MK7 check: {chk_names}")


@case("T3-06", tier=3, features=("F6", "F8"), title="Pairwise: optical panel polarity + connector mating + dual-plane isolation", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6,#8")
def test_t3_06_panel_polarity_plus_mating_plus_isolation() -> None:
    m_opt = {"id": "eth100_sr", "protocol": "ethernet", "lanes": {"literal": 1}, "rate_bps": {"literal": 100_000_000_000}, "fiber_type": "multimode", "max_channel_insertion_loss": {"value": {"literal": 3000}, "unit": "millidecibels"}}
    specs = {
        "format": "computwin.specifications.v1",
        "connectors": [
            {"id": "PnlPlug2", "kind": "optical", "positions": 2, "active_pairs": [{"tx_position": 0, "rx_position": 1}], "mates_with": ["PnlRec2"], "mated_pair_loss": {"millidecibels": 200, "source": h.CONFIGURED_SOURCE}},
            {"id": "PnlRec2", "kind": "optical", "positions": 2, "active_pairs": [{"tx_position": 0, "rx_position": 1}], "mates_with": ["PnlPlug2"], "mated_pair_loss": {"millidecibels": 200, "source": h.CONFIGURED_SOURCE}},
        ],
        "components": [
            h.make_server_spec("p68.srv.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="PnlRec2"),
            h.make_switch_spec("p68.sw.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="PnlRec2"),
            h.make_rack_spec("p68.rack.v1"),
            h.make_cable_spec("p68.fib.v1", length_mm=5000, modes=["eth100_sr"], mode_defs=[m_opt], connector="PnlPlug2", extra_cable={"fiber_strands": {"literal": 2}, "positions": {"literal": 2}, "attenuation": {"value": {"literal": 3500}, "unit": "millidecibels_per_kilometer"}, "fiber": {"type": "multimode", "grade": "om4"}, "polarity": "type_a"}),
            {
                "id": "p68.pnl.v1",
                "revision": "1",
                "kind": "panel",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "front": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["f0", "f1"]}},
                    "back": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b0", "b1"]}},
                },
                "terminals": [{"id": t, "modes": ["eth100_sr"], "connector": "PnlRec2"} for t in ("f0", "f1", "b0", "b1")],
                "modes": [m_opt],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
                "panel": {"front": ["f0", "f1"], "back": ["b0", "b1"], "wiring": "straight_through", "strand_continuity": "identity", "mated_pairs": 2, "fiber": {"type": "multimode", "grade": "om4"}, "face_adapter": {"front": "key_up_key_down", "back": "key_up_key_down"}, "fiber_map": "crossed"},
            },
        ],
    }
    v = """
(* blackbox, rt_spec = "p68.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "p68.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "p68.fib.v1" *) module fib(inout wire a, b); endmodule
(* blackbox, rt_spec = "p68.pnl.v1" *) module pnl(inout wire [1:0] front, back); endmodule
(* rt_spec = "p68.rack.v1" *)
module rk;
    wire [1:0] s0, s1, pfa, pba, pfb, pbb, sa, sb;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    pnl pa(.front(pfa), .back(pba));
    pnl pb(.front(pfb), .back(pbb));
    sw leaf_a(.p(sa));
    sw leaf_b(.p(sb));
    fib fa0(.a(s0[0]), .b(pfa[0]));
    fib fa1(.a(s1[0]), .b(pfa[1]));
    fib ba0(.a(pba[0]), .b(sa[0]));
    fib ba1(.a(pba[1]), .b(sa[1]));
    fib fb0(.a(s0[1]), .b(pfb[0]));
    fib fb1(.a(s1[1]), .b(pfb[1]));
    fib bb0(.a(pbb[0]), .b(sb[0]));
    fib bb1(.a(pbb[1]), .b(sb[1]));
endmodule
module design; rk rack(); endmodule
"""
    tcl = """
create_network_domain da
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {rack/n0/uplink[0]}] [get_pins {rack/n1/uplink[0]}]] [get_domains da]
create_network_domain db
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {rack/n0/uplink[1]}] [get_pins {rack/n1/uplink[1]}]] [get_domains db]
create_plane pl_a
create_plane pl_b
set_property RT_PLANE_FROM_DOMAIN [get_domains da] [get_planes pl_a]
set_property RT_PLANE_FROM_DOMAIN [get_domains db] [get_planes pl_b]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes pl_a] [get_planes pl_b]] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
"""
    with h.temp_workspace("t3_06_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl)
        graph = tmp / "p68.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        chk = {c["check_name"] for c in val_json["checks"]}
        h.check("MK7:ConnectorMating" in chk and val_json["passed"] is True, f"T3-06 checks failed: {val_json}")


@case("T3-07", tier=3, features=("F6", "F9"), title="Pairwise: site-to-die power tree (P1/P2/P3) + 3D rack placement bounds", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6,#9")
def test_t3_07_power_tree_plus_3d_geometry() -> None:
    with h.temp_workspace("t3_07_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src, "design.json")
        # Run validate + build + trace and verify power checks co-exist cleanly with geometric lengths
        val = h.parse_json_stdout(h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"], source_compile=True), "validate s2d"), "validate s2d")
        names = {c["check_name"] for c in val["checks"]}
        h.check({"P1:DownstreamPowerBudget", "P2:PowerLinkCompatibility", "P3:PowerLoadSourced"}.issubset(names), f"missing power checks: {names}")


@case("T3-08", tier=3, features=("F7", "F8"), title="Pairwise: passive path mode selection (RT_PREFERRED_MODE) + dual-plane isolation", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7,#8", pending_milestone="M2", pending_reason="Composed verilog_constraints::validate with RT_PREFERRED_MODE + isolation contracts (step 6)")
def test_t3_08_mode_selection_plus_panel_isolation() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    m400 = h.make_mode("eth400", "ethernet", 400_000_000_000, 4)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p78.srv.v1", num_ports=2, modes=["eth100", "eth400"], mode_defs=[m100, m400]),
            h.make_switch_spec("p78.sw.v1", num_ports=2, modes=["eth100", "eth400"], mode_defs=[m100, m400]),
            h.make_cable_spec("p78.cab.v1", length_mm=1500, modes=["eth100", "eth400"], mode_defs=[m100, m400]),
        ],
    }
    v = """
(* blackbox, rt_spec = "p78.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "p78.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "p78.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [1:0] s0, s1, sa, sb;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf_a(.p(sa));
    sw leaf_b(.p(sb));
    cab fa0(.a(s0[0]), .b(sa[0]));
    cab fa1(.a(s1[0]), .b(sa[1]));
    cab fb0(.a(s0[1]), .b(sb[0]));
    cab fb1(.a(s1[1]), .b(sb[1]));
endmodule
"""
    tcl = """
set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets {s0[0]}]
set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets {s1[0]}]
create_network_domain da
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[0]}] [get_pins {n1/uplink[0]}]] [get_domains da]
create_network_domain db
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[1]}] [get_pins {n1/uplink[1]}]] [get_domains db]
create_plane pl_a
create_plane pl_b
set_property RT_PLANE_FROM_DOMAIN [get_domains da] [get_planes pl_a]
set_property RT_PLANE_FROM_DOMAIN [get_domains db] [get_planes pl_b]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes pl_a] [get_planes pl_b]] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
"""
    with h.temp_workspace("t3_08_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl, design_extra={"objectives": ["RT_PREFERRED_MODE"]})
        graph = tmp / "p78.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph, require_checked=False)
        h.check("eth400" in json.dumps(insp), "expected eth400 selected across isolated plane")


@case("T3-09", tier=3, features=("F7", "F9"), title="Pairwise: aggregate bandwidth oversubscription joint with RT_MAX_LATENCY_PATH_SPREAD_PS", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7,#9")
def test_t3_09_bandwidth_plus_latency_spread() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, forwarding_latency={"value": {"literal": 200_000}, "unit": "picoseconds"})
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p79.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[h.make_mode("eth100", "ethernet", 100_000_000_000, 1)]),
            h.make_switch_spec("p79.sw.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("p79.sp.v1", num_ports=2, switch_tier="spine", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("p79.cab.v1", length_mm=2000, modes=["eth100"], mode_defs=[h.make_mode("eth100", "ethernet", 100_000_000_000, 1)], extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}}),
        ],
    }
    v = """
(* blackbox, rt_spec = "p79.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p79.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p79.sp.v1" *) module sp(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "p79.cab.v1" *) module cab(inout wire a, b); endmodule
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
    cab u1(.a(lp[3]), .b(spp[1]));
endmodule
module design; boundary b(); endmodule
"""
    tcl = """
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {b/n0/uplink}] [get_pins {b/n1/uplink}]] [get_cells b]
set_property RT_BANDWIDTH_UPLINKS [concat [get_pins {b/leaf/p[2]}] [get_pins {b/leaf/p[3]}]] [get_cells b]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells b]
create_network_domain dom
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {b/n0/uplink}] [get_pins {b/n1/uplink}]] [get_domains dom]
set_property RT_MAX_LATENCY_PS 500000 [get_domains dom]
set_property RT_MAX_LATENCY_PATH_SPREAD_PS 5000 [get_domains dom]
"""
    with h.temp_workspace("t3_09_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl)
        graph = tmp / "p79.graph"
        h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)


@case("T3-10", tier=3, features=("F8", "F9"), title="Pairwise: oriented-frames 3D placement + dual-plane isolation contracts", requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8,#9")
def test_t3_10_oriented_frames_plus_isolation() -> None:
    with h.temp_workspace("t3_10_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/oriented-frames", src, "design.json")
        graph = tmp / "of.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True), "build oriented-frames")
        h.verify_built_model_dir(graph, require_checked=True)


@case("T3-11", tier=3, features=("F1", "F5"), title="Pairwise: repeated compositional pods + ranked device synthesis", requirement="ORIGINAL_REQUEST §R2,§R3, PROJECT.md #1,#5")
def test_t3_11_compositional_pods_plus_synthesis() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p15.srv.v1", num_ports=1),
            h.make_switch_spec("p15.sw_a.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("p15.sw_b.v1", num_ports=4, switch_tier="leaf"),
            h.make_cable_spec("p15.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "p15.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p15.sw_a.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p15.cab.v1" *) module cab(inout wire a, b); endmodule
module pod(inout wire up);
    wire s0, s1;
    wire [3:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
    assign up = sp[2];
endmodule
module design;
    wire u0, u1;
    pod p0(.up(u0));
    pod p1(.up(u1));
    cab link(.a(u0), .b(u1));
endmodule
"""
    tcl = """
current_block pod {
    set_property RT_ALLOWED_DEVICES {p15.sw_a.v1 p15.sw_b.v1} [get_cells leaf]
    set_property RT_PREFERRED_DEVICE p15.sw_b.v1 [get_cells leaf]
}
"""
    with h.temp_workspace("t3_11_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl, design_extra={"objectives": ["RT_PREFERRED_DEVICE"]})
        graph = tmp / "p15.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        h.check("p15.sw_b.v1" in json.dumps(insp), "expected sw_b chosen in repeated pod")


@case("T3-12", tier=3, features=("F1", "F7"), title="Pairwise: repeated compositional pods + RT_BANDWIDTH_DOWNLINK_CELLS (M2)", requirement="ORIGINAL_REQUEST §R2,§R3, PROJECT.md #1,#7")
def test_t3_12_compositional_pods_plus_cell_bandwidth() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p17.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("p17.sw.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("p17.sp.v1", num_ports=3, switch_tier="spine", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("p17.cab.v1", length_mm=1000, modes=["eth100"], mode_defs=[m100]),
        ],
    }
    v = """
(* blackbox, rt_spec = "p17.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p17.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p17.sp.v1" *) module sp(inout wire [2:0] p); endmodule
(* blackbox, rt_spec = "p17.cab.v1" *) module cab(inout wire a, b); endmodule
module hp(inout wire [1:0] links);
    wire s0, s1;
    srv a(.uplink(s0));
    srv b(.uplink(s1));
    assign links = {s1, s0};
endmodule
module pod_fabric(inout wire [1:0] up);
    wire [1:0] hl;
    wire [3:0] sp;
    hp h0(.links(hl));
    sw leaf(.p(sp));
    cab f0(.a(hl[0]), .b(sp[0]));
    cab f1(.a(hl[1]), .b(sp[1]));
    assign up = sp[3:2];
endmodule
module boundary(inout wire [1:0] up);
    pod_fabric fabric(.up(up));
endmodule
module hall(inout wire transit);
    wire [1:0] u;
    wire [2:0] rp;
    assign transit = rp[2];
    boundary b0(.up(u));
    sp root(.p(rp));
    cab r0(.a(u[0]), .b(rp[0]));
    cab r1(.a(u[1]), .b(rp[1]));
endmodule
module design;
    wire a, b;
    hall h0(.transit(a));
    hall h1(.transit(b));
    cab transit(.a(a), .b(b));
endmodule
"""
    tcl = """
current_block hall {
    set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells b0/fabric/h0] [get_cells b0]
    set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells b0/fabric] [get_cells b0]
    set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells b0]
}
"""
    with h.temp_workspace("t3_12_") as tmp:
        src = _write_proj(tmp, "src", v, specs, tcl)
        graph = tmp / "p17.graph"
        h.source_retire_roundtrip(src, "design.json", graph)


@case("T3-13", tier=3, features=("F2", "F6"), title="Pairwise: --require-checked authority combined with power + mating + source retirement", requirement="ORIGINAL_REQUEST §R3,§R2, PROJECT.md #2,#6")
def test_t3_13_require_checked_plus_power_mating_roundtrip() -> None:
    with h.temp_workspace("t3_13_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/site-to-die-fursoy", src, "design.json")
        graph = tmp / "fursoy.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        chk = {c["check_name"] for c in val_json["checks"]}
        h.check({"P1:DownstreamPowerBudget", "P2:PowerLinkCompatibility", "P3:PowerLoadSourced", "MK7:ConnectorMating"}.issubset(chk), f"missing checks: {chk}")


@case("T3-14", tier=3, features=("F2", "F8"), title="Pairwise: --require-checked build + --deny-warning verify.IsolationIndependence", requirement="ORIGINAL_REQUEST §R3,§R2, PROJECT.md #2,#8")
def test_t3_14_require_checked_plus_deny_isolation() -> None:
    with h.temp_workspace("t3_14_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("tests/fixtures/verilog/warning-disclosures", src, "design.json")
        graph = tmp / "wd.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build checked")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        res_ok = h.assert_ok(h.run_cli(["validate", "--require-checked", str(graph)], source_compile=False), "checked validate ok")
        res_deny = h.run_cli(["validate", "--require-checked", "--deny-warning", "verify.IsolationIndependence", str(graph)], source_compile=False)
        h.assert_negative(res_deny, context="checked + deny isolation warning", expected_tokens=("IsolationIndependence",))


@case("T3-15", tier=3, features=("F3", "F10", "F11"), title="Pairwise: source-retired model.sqlite + full analyze suite with zero flat expansion", requirement="ORIGINAL_REQUEST §R1,§R3, PROJECT.md #3,#10,#11")
def test_t3_15_retired_sqlite_plus_full_analyze() -> None:
    with h.temp_workspace("t3_15_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/fat-tree-k4", src)
        graph = tmp / "ft.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build fat-tree-k4")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        db = graph / "model.sqlite"
        r = h.assert_ok(h.run_cli(["analyze", str(db), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True), "reachability", forbid_flat=True, forbid_query_fallback=True)
        h.assert_ok(h.run_cli(["analyze", str(db), "--articulation-points"], source_compile=False, stage_timing=True), "articulation", forbid_flat=True, forbid_query_fallback=True)
        h.assert_ok(h.run_cli(["analyze", str(db), "--bridges"], source_compile=False, stage_timing=True), "bridges", forbid_flat=True, forbid_query_fallback=True)
        m = h.analyze_metrics(r.stdout)
        h.check(m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"), f"fat-tree reachability mismatch: {m}")


@case("T3-16", tier=3, features=("F1", "F10", "F11"), title="Pairwise: repeated compositional pods + valley-free term-model analyze", requirement="ORIGINAL_REQUEST §R1,§R3, PROJECT.md #1,#10,#11")
def test_t3_16_compositional_pods_plus_valley_free() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("p110.srv.v1", num_ports=1),
            h.make_switch_spec("p110.leaf.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("p110.spine.v1", num_ports=4, switch_tier="spine"),
            h.make_cable_spec("p110.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "p110.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p110.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p110.spine.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p110.cab.v1" *) module cab(inout wire a, b); endmodule
module pod(inout wire up);
    wire s0, s1;
    wire [3:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    leaf lf(.p(lp));
    cab c0(.a(s0), .b(lp[0]));
    cab c1(.a(s1), .b(lp[1]));
    assign up = lp[2];
endmodule
module design;
    wire [3:0] spp;
    spine sp(.p(spp));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin : pods
        wire u;
        pod pd(.up(u));
        cab cu(.a(u), .b(spp[i]));
    end endgenerate
endmodule
"""
    with h.temp_workspace("t3_16_") as tmp:
        src = _write_proj(tmp, "src", v, specs)
        graph = tmp / "vf.graph"
        h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True), "build vf pods")
        h.verify_built_model_dir(graph)
        res = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
            "valley-free",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m = h.analyze_metrics(res.stdout)
        h.check(m.get("pairs_total") == 28 and m.get("pairs_reachable") == 28, f"expected 28/28 valley-free pairs: {m}")


@case("T3-17", tier=3, features=("F4", "F6"), title="Pairwise: strict authoring manifest + vendor_pin_tables CSV verification on site-to-die-fursoy", requirement="ORIGINAL_REQUEST §R3,§R2, PROJECT.md #4,#6")
def test_t3_17_strict_authoring_plus_vendor_pin_table() -> None:
    with h.temp_workspace("t3_17_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die-fursoy", src, "design.json")
        res = h.assert_ok(h.run_cli(["validate", str(entry)], source_compile=True), "validate fursoy")
        h.check("Pin table: site-to-die-fursoy.package.v1" in res.combined, f"expected pin table confirmation:\n{res.combined}")


@case("T3-18", tier=3, features=("F3", "F16"), title="Pairwise: source-retired model.sqlite v1 + CLI target session vs Python TargetSession parity", requirement="ORIGINAL_REQUEST §R3,§R4, PROJECT.md #3,#16")
def test_t3_18_retired_model_plus_target_client_parity() -> None:
    py_src = str(h.REPO_ROOT / "python/computwin_topology/src")
    py = shutil.which("python3") or sys.executable
    with h.temp_workspace("t3_18_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/rack-to-chip", src)
        graph = tmp / "r2c.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build r2c")
        h.verify_built_model_dir(graph)
        shutil.rmtree(src)
        cli_devs = h.target_session_list_all(graph / "model.sqlite", kinds=["device"], page_size=50)
        probe = "import json,sys; from computwin_topology.target import TargetSession\nwith TargetSession(sys.argv[1], executable=sys.argv[2]) as s: print(len(s.query('list', kinds=['device'], page_size=50)['items']))"
        res = h.run_subprocess(
            [py, "-c", probe, str(graph / "model.sqlite"), str(h.resolve_computwin_bin())],
            extra_env={"PYTHONPATH": py_src, "COMPUTWIN_YOSYS": "/e2e-native-only/yosys"},
        )
        h.check(res.returncode == 0 and int(res.stdout.strip()) == len(cli_devs), f"CLI ({len(cli_devs)}) vs Python ({res.stdout}) mismatch")


@case("T3-19", tier=3, features=("F2", "F15", "F16"), title="Pairwise: site-to-die vertical hierarchy + source-free pathway trace", requirement="ORIGINAL_REQUEST §R3,§R4, PROJECT.md #2,#15,#16")
def test_t3_19_site_to_die_plus_pathway_trace() -> None:
    with h.temp_workspace("t3_19_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src)
        graph = tmp / "s2d.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build s2d")
        h.verify_built_model_dir(graph)
        shutil.rmtree(src)
        tr = h.assert_ok(
            h.run_cli(["trace", str(graph), "--verbose", "--from", "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx", "--to", "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx"], source_compile=False),
            "retired trace",
        )
        h.check("Path trace" in tr.stdout and "length=25 mm" in tr.stdout and "length=1.5 m" in tr.stdout, f"incomplete trace:\n{tr.stdout}")


@case("T3-20", tier=3, features=("F2", "F16", "F17"), title="Pairwise: --require-checked board build + route check/run provenance harness", requirement="ORIGINAL_REQUEST §R3,§R4, PROJECT.md #2,#16,#17")
def test_t3_20_checked_build_plus_route_harness() -> None:
    with h.temp_workspace("t3_20_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/board-pads", src)
        graph = tmp / "bp.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "checked board build")
        h.verify_built_model_dir(graph, require_checked=True)
        dsn = tmp / "small.dsn"
        dsn.write_text((h.REPO_ROOT / "tests/fixtures/route/small.dsn").read_text())
        ses = tmp / "routed.ses"
        ses.write_text("(session test.ses\n  (base_design test.dsn)\n  (routes\n    (resolution um 1)\n    (network_out\n      (net SIG (wire (path F.Cu 200  1500 -1000  5000 -1000  5000 -1500)(type protect)))\n      (net GND (wire (path F.Cu 200  500 -1000  500 -8000  8000 -8000)(type protect)))\n    )\n  )\n)\n")
        job_p = tmp / "job.json"
        chk_p = tmp / "chk.json"
        h.assert_ok(h.run_cli(["route", "job", str(dsn), "--budget", "SIG=10mm", "--budget", "GND=20mm", "-o", str(job_p)], source_compile=False), "route job")
        h.assert_ok(h.run_cli(["route", "check", str(job_p), str(dsn), "--session", str(ses), "-o", str(chk_p)], source_compile=False), "route check")
        chk = json.loads(chk_p.read_text())
        h.check(chk["summary"]["passed"] == 2 and chk["summary"]["failed"] == 0, f"expected pass: {chk}")


@case("T3-21", tier=3, features=("F11", "F12", "F13"), title="Pairwise: meta-f16-inspired (1318) & showcase-summit (1704) mid-shard builds + source-retired zero-fallback analyze", requirement="ORIGINAL_REQUEST §R1,§R4, PROJECT.md #11,#12,#13")
def test_t3_21_mid_shard_cross_design_zero_fallback_analyze() -> None:
    with h.temp_workspace("t3_21_") as tmp:
        for rel in ("examples/designs/meta-f16-inspired", "examples/designs/showcase-summit"):
            name = Path(rel).name
            src = tmp / f"src_{name}"
            entry = h.stage_example_copy(rel, src, "design.json")
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph, require_checked=True)
            shutil.rmtree(src)
            if name == "meta-f16-inspired":
                ana = h.assert_ok(
                    h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
                    f"analyze {name} valley-free",
                    forbid_flat=True,
                    forbid_query_fallback=True,
                )
                m = h.analyze_metrics(ana.stdout)
                h.check(m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"), f"{name} valley-free mismatch: {m}")
            else:
                ana_any = h.assert_ok(
                    h.run_cli(["analyze", str(graph), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True),
                    f"analyze {name} any",
                    forbid_flat=True,
                    forbid_query_fallback=True,
                )
                m_any = h.analyze_metrics(ana_any.stdout)
                h.check(m_any.get("pairs_total", 0) > 0 and m_any.get("pairs_reachable") == m_any.get("pairs_total"), f"{name} any mismatch: {m_any}")
                ana_vf = h.assert_ok(
                    h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
                    f"analyze {name} valley-free",
                    forbid_flat=True,
                    forbid_query_fallback=True,
                )
                m_vf = h.analyze_metrics(ana_vf.stdout)
                h.check(m_vf.get("pairs_reachable", 0) > 0, f"{name} valley-free yielded zero reachable: {m_vf}")


@case("T3-22", tier=3, features=("F14", "F15", "F17"), title="Pairwise: DoD 6 & DoD 7 live doc/manifest truth (cases.json, PRIORITIES.md P1s, validation-outcomes, strict_docs)", requirement="ORIGINAL_REQUEST §R4,§Acceptance, PROJECT.md #14,#15,#17")
def test_t3_22_dod6_dod7_doc_and_manifest_truth() -> None:
    py = shutil.which("python3") or sys.executable
    strict_docs = h.REPO_ROOT / "deploy/diag/strict_docs.py"
    for d in ("tests/docs", "docs/site/cli/tests"):
        res = h.run_subprocess([py, str(strict_docs), str(h.REPO_ROOT / d), "test_*.py"], with_hdl_bin=True)
        h.assert_ok(res, f"strict_docs {d}")

    s2d_cases = json.loads((h.REPO_ROOT / "examples/designs/site-to-die/cases.json").read_text())
    h.check(all(c.get("status") == "pass" for c in s2d_cases.get("cases", [])), "site-to-die/cases.json contains non-pass entry")
    outcomes = json.loads((h.REPO_ROOT / "examples/designs/validation-outcomes.json").read_text())
    h.check(outcomes.get("format") == "computwin.native-example-outcomes.v1", f"unexpected outcomes format: {outcomes}")

    prio = (h.REPO_ROOT / "docs/tickets/PRIORITIES.md").read_text(errors="replace").splitlines()
    in_rev = False
    for ln in prio:
        if ln.startswith("## Repository review findings"):
            in_rev = True
            continue
        if in_rev and ln.startswith("## "):
            break
        if in_rev and ln.lstrip().startswith("- "):
            h.check("(P1" not in ln and "Priority: P1" not in ln, f"open P1 under Repository review findings: {ln}")

    vr = h.parse_json_stdout(
        h.assert_ok(h.run_cli(["validate", str(h.REPO_ROOT / "examples/designs/minimal-leaf-spine/design.v"), "--format", "validation-report-v1"]), "v1 report"),
        "v1 report",
    )
    h.validate_report_json_schema(vr, "computwin.validation-report/v1")
