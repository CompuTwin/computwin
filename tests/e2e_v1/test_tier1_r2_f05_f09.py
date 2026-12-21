"""Tier 1 Happy-Path E2E tests for R2 Features F5-F9 (26 cases)."""
from __future__ import annotations

from pathlib import Path

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _mpo_connector(conn_id: str = "TestMpo8") -> dict:
    return {
        "id": conn_id,
        "kind": "optical",
        "positions": 8,
        "active_pairs": [
            {"tx_position": 0, "rx_position": 7},
            {"tx_position": 1, "rx_position": 6},
            {"tx_position": 2, "rx_position": 5},
            {"tx_position": 3, "rx_position": 4},
        ],
        "mated_pair_loss": {"millidecibels": 350, "source": h.CONFIGURED_SOURCE},
    }


# ---------------------------------------------------------------------------
# Feature 5: R2 (1017) Candidate Searches (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F5-T1-01",
    tier=1,
    features=("F5",),
    title="RT_SWITCH_TIER spine specialization in root and repeated pod scope + valley-free analyze",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t1_01_switch_tier_specialization() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("f5.srv.v1", num_ports=1),
            h.make_switch_spec("f5.leaf.v1", num_ports=8, switch_tier="leaf"),
            h.make_cable_spec("f5.fib.v1", length_mm=2000),
            h.make_rack_spec("f5.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "f5.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "f5.leaf.v1" *) module sw(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "f5.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "f5.rack.v1" *)
module pod(inout wire [1:0] up);
    wire s0, s1;
    wire [7:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf0(.p(lp));
    fib c0(.a(s0), .b(lp[0]));
    fib c1(.a(s1), .b(lp[1]));
    assign up[0] = lp[2];
    assign up[1] = lp[3];
endmodule
module design;
    wire [1:0] u0, u1;
    wire [7:0] sp0, sp1;
    pod p0(.up(u0));
    pod p1(.up(u1));
    sw spine0(.p(sp0));
    sw spine1(.p(sp1));
    fib f00(.a(u0[0]), .b(sp0[0]));
    fib f01(.a(u0[1]), .b(sp1[0]));
    fib f10(.a(u1[0]), .b(sp0[1]));
    fib f11(.a(u1[1]), .b(sp1[1]));
endmodule
"""
    tcl = """
set_property RT_SWITCH_TIER spine [get_cells spine0]
set_property RT_SWITCH_TIER spine [get_cells spine1]
"""
    with h.temp_workspace("f05_t1_01_") as tmp:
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
                },
            },
        )
        graph = tmp / "st.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        res_facts = insp.get("producer_facts", {})
        h.check("tier" in str(res_facts).lower(), f"expected tier override evidence in inspect: {list(res_facts.keys())}")
        ana = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
            "valley-free analyze",
        )
        m = h.analyze_metrics(ana.stdout)
        h.check(m.get("pairs_reachable") == 6 and m.get("pairs_total") == 6, f"expected 6/6 valley-free pairs: {m}")


@case(
    "F5-T1-02",
    tier=1,
    features=("F5",),
    title="parameter_domains searches past rt_error_* guard to first feasible assignment",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
)
def test_f05_t1_02_parameter_domain_guard_search() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pd.srv.v1", num_ports=1),
            h.make_switch_spec("pd.leaf.v1", num_ports=8, switch_tier="leaf"),
            h.make_cable_spec("pd.fib.v1", length_mm=2000),
        ],
    }
    v = """
(* blackbox, rt_spec = "pd.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pd.leaf.v1" *) module leaf(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "pd.fib.v1" *) module fib(inout wire a, b); endmodule
module design #(parameter N = 1);
    wire [7:0] lp;
    leaf sw(.p(lp));
    genvar i;
    generate
        if (N < 2) begin : bad_n
            rt_error_too_few guard();
        end
        for (i = 0; i < N; i = i + 1) begin : hosts
            wire u;
            srv s(.uplink(u));
            fib f(.a(u), .b(lp[i]));
        end
    endgenerate
endmodule
"""
    with h.temp_workspace("f05_t1_02_") as tmp:
        src = tmp / "src"
        h.write_project(
            src,
            {
                "design.v": v,
                "specifications.json": specs,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": [],
                    "parameters": {},
                    "parameter_domains": {"N": [1, 2, 4]},
                    "objectives": [],
                },
            },
        )
        graph = tmp / "pd.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        res = insp.get("producer_facts", {}).get("resolution", {})
        cands = res.get("candidates", [])
        h.check(len(cands) == 3, f"expected 3 candidate records in resolution.candidates, got {len(cands)}: {res}")
        n1 = next((c for c in cands if c.get("parameters", {}).get("N") == 1), None)
        h.check(n1 is not None and n1.get("feasible") is False, f"expected N=1 infeasible: {n1}")
        h.check("too_few" in str(n1), f"expected rt_error_too_few in N=1 candidate: {n1}")
        first_feasible = next((c for c in cands if c.get("feasible") is True), None)
        h.check(
            first_feasible is not None and first_feasible.get("parameters", {}).get("N") == 2,
            f"expected first feasible N=2, got {first_feasible}; full res={res}",
        )


@case(
    "F5-T1-03",
    tier=1,
    features=("F5",),
    title="Multi-objective RT_ALLOWED_DEVICES + RT_ALLOWED_RACK_U tradeoff flips with objective order",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
    pending_milestone="M2",
    pending_reason="Coupled device + rack-U candidate search in unprojected/nested scopes (RT-ARCH-1017)",
)
def test_f05_t1_03_multi_objective_device_and_rack_u_tradeoff() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("mo.compact.v1", num_ports=1, rack_units=1),
            h.make_server_spec("mo.roomy.v1", num_ports=1, rack_units=2),
            h.make_switch_spec("mo.leaf.v1", num_ports=4, switch_tier="leaf", rack_units=1),
            h.make_cable_spec("mo.fib.v1", length_mm=1500),
            h.make_rack_spec("mo.rack.v1", rack_units=42),
        ],
    }
    v = """
(* blackbox, rt_spec = "mo.compact.v1" *) module srv_compact(inout wire uplink); endmodule
(* blackbox, rt_spec = "mo.roomy.v1" *) module srv_roomy(inout wire uplink); endmodule
(* blackbox, rt_spec = "mo.leaf.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "mo.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "mo.rack.v1" *)
module rk;
    wire u0, u1;
    wire [3:0] sp;
    sw fixed_tor(.p(sp));
    srv_compact tor_a(.uplink(u0));
    srv_compact fixed_srv(.uplink(u1));
    fib f0(.a(u0), .b(sp[0]));
    fib f1(.a(u1), .b(sp[1]));
endmodule
module design; rk rack(); endmodule
"""
    tcl = """
set_property RT_RACK_U 41 [get_cells rack/fixed_tor]
set_property RT_RACK_U 1 [get_cells rack/fixed_srv]
set_property RT_ALLOWED_DEVICES {mo.compact.v1 mo.roomy.v1} [get_cells rack/tor_a]
set_property RT_PREFERRED_DEVICE {mo.roomy.v1 mo.compact.v1} [get_cells rack/tor_a]
set_property RT_ALLOWED_RACK_U {39 40} [get_cells rack/tor_a]
set_property RT_PREFERRED_RACK_U {40 39} [get_cells rack/tor_a]
"""
    with h.temp_workspace("f05_t1_03_") as tmp:
        winners = {}
        for idx, objs in enumerate(
            (["RT_PREFERRED_RACK_U", "RT_PREFERRED_DEVICE"], ["RT_PREFERRED_DEVICE", "RT_PREFERRED_RACK_U"])
        ):
            src = tmp / f"v_{idx}"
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
                        "objectives": objs,
                    },
                },
            )
            graph = tmp / f"g_{idx}.graph"
            h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)]), f"build obj {idx}")
            h.verify_built_model_dir(graph)
            insp = h.parse_json_stdout(
                h.assert_ok(h.run_cli(["inspect", str(graph)], source_compile=False), f"inspect {idx}"), f"inspect {idx}"
            )
            winners[idx] = insp.get("producer_facts", {}).get("resolution", {})
        h.check(winners[0] != winners[1], "flipped objectives must select distinct (device, rack_u) placements")


@case(
    "F5-T1-04",
    tier=1,
    features=("F5",),
    title="link_request realization with RT_ALLOWED_CABLE_STOCK + RT_REQUIRED_ROUTE tradeoff",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
    pending_milestone="M2",
    pending_reason="Standalone link_request realization on terms track (uncomposed.rs:285)",
)
def test_f05_t1_04_link_request_stock_and_route_tradeoff() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("lr.srv.v1", num_ports=1),
            h.make_cable_spec("lr.stock-a.v1", length_mm=5000),
            h.make_cable_spec("lr.stock-b.v1", length_mm=9000),
            {
                "id": "lr.req.v1",
                "revision": "1",
                "kind": "link_request",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}, "required": True},
                    "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}, "required": True},
                },
                "terminals": [
                    {"id": "a", "modes": []},
                    {"id": "b", "modes": []},
                ],
                "modes": [],
            },
            {
                "id": "lr.site.v1",
                "revision": "1",
                "kind": "datacenter",
                "source": h.CONFIGURED_SOURCE,
                "physical_context": {
                    "facility": {
                        "units": "m",
                        "rooms": [{"id": "room", "bounds": {"min": [0, 0, 0], "max": [10, 10, 10]}}],
                    },
                    "pathways": [
                        {
                            "id": "dc_pathways",
                            "name": "Tray",
                            "room": "room",
                            "segments": [
                                {"id": "a0x", "from": "l0", "to": "j0", "polyline": [[1, 2, 1], [3, 2, 1]]},
                                {"id": "a0y", "from": "j0", "to": "r0", "polyline": [[3, 2, 1], [5, 2, 1]]},
                                {"id": "b0x", "from": "l0", "to": "j1", "polyline": [[1, 2, 1], [1, 6, 1]]},
                                {"id": "b0y", "from": "j1", "to": "j2", "polyline": [[1, 6, 1], [5, 6, 1]]},
                                {"id": "b0z", "from": "j2", "to": "r0", "polyline": [[5, 6, 1], [5, 2, 1]]},
                            ],
                        }
                    ],
                    "route_policies": [{"id": "fixed", "objective": "manual"}],
                },
            },
        ],
    }
    v = """
(* blackbox, rt_spec = "lr.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "lr.req.v1" *) module lreq(inout wire a, b); endmodule
(* rt_spec = "lr.site.v1" *) module site;
    wire l0, r0;
    srv left(.uplink(l0));
    srv right(.uplink(r0));
    lreq link0(.a(l0), .b(r0));
endmodule
module design; site site(); endmodule
"""
    tcl = """
set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left/uplink]
set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right/uplink]
set_property RT_ALLOWED_CABLE_STOCK {lr.stock-a.v1 lr.stock-b.v1} [get_cells site/link0]
set_property RT_ROUTE_POLICY fixed [get_cells site/link0]
set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/link0]
set_property RT_PREFERRED_CABLE_STOCK {lr.stock-a.v1 lr.stock-b.v1} [get_cells site/link0]
set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/link0]
"""
    with h.temp_workspace("f05_t1_04_") as tmp:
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
                    "objectives": ["RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"],
                },
            },
        )
        graph = tmp / "lr.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        pf = insp.get("producer_facts", {})
        h.check("link_requests" in pf and len(pf["link_requests"]) >= 1, f"expected link_requests in inspect: {pf.keys()}")


@case(
    "F5-T1-05",
    tier=1,
    features=("F5",),
    title="Ranked port pool under repeated parent exports with RT_PHYSICAL_PORT + RT_PREFERRED_PORT",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
    pending_milestone="M2",
    pending_reason="Repeated-export / module-scoped port pool choices (RT-ARCH-1017)",
)
def test_f05_t1_05_ranked_port_pool_repeated_exports() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pp.srv.v1", num_ports=1),
            {
                "id": "pp.sw.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "p_in": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "allowed": ["p0", "p1", "p2", "p3"], "width": 1}},
                    "p_up": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["p4"]}},
                },
                "terminals": [
                    {"id": tid, "logical_index": i, "modes": ["eth100"], "connector": "LcDuplex"}
                    for i, tid in enumerate(["p0", "p1", "p2", "p3", "p4"])
                ],
                "modes": [h.make_mode("eth100")],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
            },
            h.make_switch_spec("pp.sp.v1", num_ports=4, switch_tier="spine"),
            h.make_cable_spec("pp.fib.v1", length_mm=1500),
            h.make_rack_spec("pp.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "pp.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pp.sw.v1" *) module leaf(inout wire p_in, p_up); endmodule
(* blackbox, rt_spec = "pp.sp.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "pp.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "pp.rack.v1" *)
module bay(inout wire up);
    wire u, w;
    srv s(.uplink(u));
    leaf sw(.p_in(w), .p_up(up));
    fib c(.a(u), .b(w));
endmodule
module design;
    wire [1:0] ups;
    wire [3:0] sp;
    spine core(.p(sp));
    bay b0(.up(ups[0]));
    bay b1(.up(ups[1]));
    fib f0(.a(ups[0]), .b(sp[0]));
    fib f1(.a(ups[1]), .b(sp[1]));
endmodule
"""
    tcl = """
set_property RT_PHYSICAL_PORT p1 [get_pins b0/sw/p_in]
set_property RT_PREFERRED_PORT {p3 p2 p1 p0} [get_pins b1/sw/p_in]
"""
    with h.temp_workspace("f05_t1_05_") as tmp:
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
                    "objectives": ["RT_PREFERRED_PORT"],
                },
            },
        )
        graph = tmp / "pp.graph"
        h.source_retire_roundtrip(src, "design.json", graph)
        p_b0 = h.assert_ok(h.run_cli(["ports", str(graph), "b0/sw"], source_compile=False), "ports b0/sw")
        p_b1 = h.assert_ok(h.run_cli(["ports", str(graph), "b1/sw"], source_compile=False), "ports b1/sw")
        h.check("p1" in p_b0.stdout and "p3" in p_b1.stdout, f"expected p1 on b0 and p3 on b1:\n{p_b0.stdout}\n{p_b1.stdout}")


@case(
    "F5-T1-06",
    tier=1,
    features=("F5",),
    title="Ranked search prefers zero-finding candidate over isolation warning candidate",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #5",
    pending_milestone="M2",
    pending_reason="Isolation-finding ranking during candidate search (RT-ARCH-1017)",
)
def test_f05_t1_06_ranked_search_prefers_clean_over_isolation_warning() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("is.srv.v1", num_ports=1, rack_units=1),
            h.make_switch_spec("is.leaf.v1", num_ports=4, switch_tier="leaf", rack_units=1),
            h.make_cable_spec("is.fib.v1", length_mm=1500),
            h.make_rack_spec("is.rack.v1", rack_units=42),
        ],
    }
    v = """
(* blackbox, rt_spec = "is.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "is.leaf.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "is.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "is.rack.v1" *)
module rk;
    wire u0, u1, u2, u3;
    wire [3:0] sa, sb;
    sw leaf0(.p(sa));
    sw leaf1(.p(sb));
    srv a0(.uplink(u0));
    srv a1(.uplink(u1));
    srv b0(.uplink(u2));
    srv b1(.uplink(u3));
    fib fa0(.a(u0), .b(sa[0]));
    fib fa1(.a(u1), .b(sa[1]));
    fib fb0(.a(u2), .b(sb[0]));
    fib fb1(.a(u3), .b(sb[1]));
    fib link_ab(.a(sa[2]), .b(sb[2]));
endmodule
module design; rk rack(); endmodule
"""
    tcl = """
create_network_domain dom_a
set_property RT_REACHABILITY_TERMINALS [concat [get_pins rack/a0/uplink] [get_pins rack/a1/uplink]] [get_domains dom_a]
create_network_domain dom_b
set_property RT_REACHABILITY_TERMINALS [concat [get_pins rack/b0/uplink] [get_pins rack/b1/uplink]] [get_domains dom_b]
create_plane pa
create_plane pb
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_a] [get_planes pa]
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_b] [get_planes pb]
set c [create_contract c0]
set_property RT_CONTRACT_PLANES [concat [get_planes pa] [get_planes pb]] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_SEVERITY warning $c
set_property RT_ALLOWED_RACK_U {1 2} [get_cells rack/leaf0]
set_property RT_PREFERRED_RACK_U {1 2} [get_cells rack/leaf0]
"""
    with h.temp_workspace("f05_t1_06_") as tmp:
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
                    "objectives": ["RT_PREFERRED_RACK_U"],
                },
            },
        )
        res = h.assert_ok(h.run_cli(["validate", str(src / "design.json"), "--format", "json"]), "validate iso rank")
        doc = h.parse_json_stdout(res, "iso rank")
        h.check(doc["passed"] is True, f"expected pass: {doc}")


# ---------------------------------------------------------------------------
# Feature 6: R2 (1019) Constraint Validation as Terms (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F6-T1-01",
    tier=1,
    features=("F6",),
    title="Vendor pin table + RT_PLACEMENT + RT_NO_CONNECT + repeated RT_REFERENCE_DESIGNATOR U1",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t1_01_pin_table_placement_no_connect_and_designators() -> None:
    with h.temp_workspace("f06_t1_01_") as tmp:
        bp_entry = h.REPO_ROOT / "examples/designs/board-pads/design.json"
        bp_graph = tmp / "bp.graph"
        h.assert_ok(h.run_cli(["build", str(bp_entry), "-o", str(bp_graph)]), "build board-pads")
        h.verify_built_model_dir(bp_graph)
        bp_insp = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["inspect", str(bp_graph)], source_compile=False), "inspect board-pads"),
            "inspect board-pads",
        )
        bp_txt = str(bp_insp)
        h.check("8250000" in bp_txt and "no_connect" in bp_txt, "expected RT_PLACEMENT x_nm=8250000 and no_connect in board-pads inspect")
        std_entry = h.REPO_ROOT / "examples/designs/site-to-die/design.json"
        std_val = h.assert_ok(
            h.run_cli(["validate", str(std_entry), "--format", "text"]),
            "validate site-to-die pin table",
        )
        h.check("Pin table:" in std_val.stdout, f"expected Pin table line in validate stdout:\n{std_val.stdout}")
        std_insp = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["inspect", str(std_entry)], source_compile=True), "inspect site-to-die designators"),
            "inspect site-to-die",
        )
        std_pf = std_insp.get("producer_facts", {})
        inv = std_insp.get("inventory", {})
        h.check(
            inv.get("reference_designators", 0) >= 3 and '"U1"' in str(std_pf).replace("'", '"'),
            f"expected repeated RT_REFERENCE_DESIGNATOR U1 in site-to-die inspect: {inv.get('reference_designators')}",
        )


@case(
    "F6-T1-02",
    tier=1,
    features=("F6",),
    title="Counted power budget at exact 80.0% boundary + inspect --power-budget --member-limit",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t1_02_power_budget_80pct_and_member_limit_slice() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pb.srv.v1", num_ports=1, power_mw=100_000),
            h.make_switch_spec("pb.sw.v1", num_ports=8, switch_tier="leaf", power_mw=0),
            h.make_cable_spec("pb.fib.v1", length_mm=1000),
            h.make_rack_spec("pb.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "pb.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pb.sw.v1" *) module sw(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "pb.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "pb.rack.v1" *) module rk;
    wire [7:0] u, sp;
    sw leaf(.p(sp));
    genvar i;
    generate for (i = 0; i < 8; i = i + 1) begin : n
        srv s(.uplink(u[i]));
        fib f(.a(u[i]), .b(sp[i]));
    end endgenerate
endmodule
module design; rk rack(); endmodule
"""
    tcl = r"""
set members [get_cells -glob {rack/n\[*\]/s}]
set_property RT_POWER_MEMBERS $members [get_cells rack]
set_property RT_MAX_POWER_MILLIWATTS 1000000 [get_cells rack]
"""
    with h.temp_workspace("f06_t1_02_") as tmp:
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
                },
            },
        )
        graph = tmp / "pb.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        pb = val_json.get("power_budgets", [])[0]
        h.check(pb["used_milliwatts"] == 800_000 and pb["near_cap"] is False, f"unexpected 80% budget: {pb}")
        sliced = h.parse_json_stdout(
            h.assert_ok(
                h.run_cli(["inspect", str(graph), "--power-budget", "rack", "--member-limit", "8"], source_compile=False),
                "inspect --power-budget --member-limit 8",
            ),
            "power budget slice",
        )
        members = sliced.get("members", [])
        h.check(len(members) == 8, f"expected 8 members, got {len(members)}: {sliced}")
        over_limit = h.run_cli(["inspect", str(graph), "--power-budget", "rack", "--member-limit", "4"], source_compile=False)
        h.assert_negative(over_limit, context="member-limit 4 guard", expected_tokens=("has 8 members, limit 4",))


@case(
    "F6-T1-03",
    tier=1,
    features=("F6",),
    title="Power budget >80% triggers verify.PowerBudgetNearCap warning and --deny-warning fails",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t1_03_power_budget_near_cap_warning_and_deny() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pw2.srv.v1", num_ports=1, power_mw=100_000),
            h.make_switch_spec("pw2.sw.v1", num_ports=8, switch_tier="leaf", power_mw=0),
            h.make_cable_spec("pw2.fib.v1", length_mm=1000),
            h.make_rack_spec("pw2.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "pw2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pw2.sw.v1" *) module sw(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "pw2.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "pw2.rack.v1" *) module rk;
    wire [7:0] u, sp;
    sw leaf(.p(sp));
    genvar i;
    generate for (i = 0; i < 8; i = i + 1) begin : n
        srv s(.uplink(u[i]));
        fib f(.a(u[i]), .b(sp[i]));
    end endgenerate
endmodule
module design; rk rack(); endmodule
"""
    tcl = r"""
set members [get_cells -glob {rack/n\[*\]/s}]
set_property RT_POWER_MEMBERS $members [get_cells rack]
set_property RT_MAX_POWER_MILLIWATTS 999999 [get_cells rack]
"""
    with h.temp_workspace("f06_t1_03_") as tmp:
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
                },
            },
        )
        ok_res = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(src / "design.json"), "--format", "json"]), "validate >80%"),
            "validate >80%",
        )
        pb = ok_res["power_budgets"][0]
        h.check(pb["near_cap"] is True and pb["percent_of_cap_tenths"] == 801, f"expected near_cap=True, tenths=801: {pb}")
        deny_res = h.run_cli(
            ["validate", str(src / "design.json"), "--format", "json", "--deny-warning", "verify.PowerBudgetNearCap"]
        )
        h.assert_negative(deny_res, context="deny PowerBudgetNearCap", expected_tokens=("PowerBudgetNearCap",))


@case(
    "F6-T1-04",
    tier=1,
    features=("F6",),
    title="R10 power tree (P1/P2/P3/MK7) across multi-stage feed -> UPS -> PDU -> PSU -> buck -> die passes",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
)
def test_f06_t1_04_r10_power_tree_p1_p2_p3_mk7() -> None:
    entry = h.REPO_ROOT / "examples/designs/site-to-die/design.json"
    res = h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"]), "validate site-to-die R10")
    doc = h.parse_json_stdout(res, "site-to-die R10")
    h.check(doc["passed"] is True, "site-to-die should pass")
    by_name = {c["check_name"]: c for c in doc["checks"]}
    for chk in ("P1:DownstreamPowerBudget", "P2:PowerLinkCompatibility", "P3:PowerLoadSourced", "MK7:ConnectorMating"):
        h.check(chk in by_name and by_name[chk]["passed"] is True, f"expected {chk} passed=True: {by_name.get(chk)}")


@case(
    "F6-T1-05",
    tier=1,
    features=("F6",),
    title="Multi-mode scalar nets + exported cable endpoints + coupled stock preferences (CableRequirements)",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #6",
    pending_milestone="M2",
    pending_reason="Step::CableRequirements for multi-mode scalar nets & exported cable endpoints (RT-ARCH-1019)",
)
def test_f06_t1_05_cable_requirements_multimode_exported() -> None:
    m10 = h.make_mode("eth10", "ethernet", 10_000_000_000, 1)
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("cr.srv.v1", num_ports=1, modes=["eth10", "eth100"], mode_defs=[m10, m100]),
            h.make_switch_spec("cr.sw.v1", num_ports=4, modes=["eth10", "eth100"], mode_defs=[m10, m100]),
            h.make_cable_spec("cr.c10.v1", length_mm=2000, modes=["eth10"], mode_defs=[m10]),
            h.make_cable_spec("cr.c100.v1", length_mm=2000, modes=["eth10", "eth100"], mode_defs=[m10, m100]),
            h.make_rack_spec("cr.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "cr.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "cr.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "cr.c100.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "cr.rack.v1" *)
module pod(inout wire [1:0] ext);
    wire s0, s1;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    assign ext[0] = s0;
    assign ext[1] = s1;
endmodule
module design;
    wire [1:0] e0, e1;
    wire [3:0] sp;
    pod p0(.ext(e0));
    pod p1(.ext(e1));
    sw leaf(.p(sp));
    fib c0(.a(e0[0]), .b(sp[0]));
    fib c1(.a(e0[1]), .b(sp[1]));
    fib c2(.a(e1[0]), .b(sp[2]));
    fib c3(.a(e1[1]), .b(sp[3]));
endmodule
"""
    tcl = """
set_property RT_MIN_RATE_BPS 100000000000 [get_nets {e0[0]}]
set_property RT_MAX_LENGTH_MM 3000 [get_nets {e0[0]}]
set_property RT_ALLOWED_CABLE_STOCK {cr.c10.v1 cr.c100.v1} [get_cells c0]
set_property RT_PREFERRED_CABLE_STOCK {cr.c100.v1 cr.c10.v1} [get_cells c0]
"""
    with h.temp_workspace("f06_t1_05_") as tmp:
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
                    "objectives": ["RT_PREFERRED_CABLE_STOCK"],
                },
            },
        )
        graph = tmp / "cr.graph"
        h.source_retire_roundtrip(src, "design.json", graph)


# ---------------------------------------------------------------------------
# Feature 7: R2 (1020) Bandwidth, Passive Modes & Optical Tuples (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F7-T1-01",
    tier=1,
    features=("F7",),
    title="Aggregate bandwidth pin sets and exact integer ratio {1 1} and {3 2}",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t1_01_aggregate_bandwidth_pin_sets_and_ratios() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    m200 = h.make_mode("eth200", "ethernet", 200_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("bw.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            {
                "id": "bw.leaf.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "leaf",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "down": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["d0", "d1", "d2", "d3"]}},
                    "up": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["u0", "u1"]}},
                },
                "terminals": [
                    *[{"id": f"d{i}", "logical_index": i, "modes": ["eth100"], "connector": "LcDuplex"} for i in range(4)],
                    *[{"id": f"u{i}", "logical_index": 4 + i, "modes": ["eth200"], "connector": "LcDuplex"} for i in range(2)],
                ],
                "modes": [m100, m200],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
            },
            h.make_switch_spec("bw.spine.v1", num_ports=4, switch_tier="spine", modes=["eth200"], mode_defs=[m200]),
            h.make_cable_spec("bw.f100.v1", length_mm=1500, modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("bw.f200.v1", length_mm=3000, modes=["eth200"], mode_defs=[m200]),
            h.make_rack_spec("bw.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "bw.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "bw.leaf.v1" *) module leaf(inout wire [3:0] down, inout wire [1:0] up); endmodule
(* blackbox, rt_spec = "bw.spine.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "bw.f100.v1" *) module f100(inout wire a, b); endmodule
(* blackbox, rt_spec = "bw.f200.v1" *) module f200(inout wire a, b); endmodule
(* rt_spec = "bw.rack.v1" *)
module leaf_rack(inout wire [1:0] ups);
    wire [3:0] d, h;
    leaf sw(.down(d), .up(ups));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin : hosts
        srv s(.uplink(h[i]));
        f100 c(.a(h[i]), .b(d[i]));
    end endgenerate
endmodule
module design;
    wire [1:0] u0, u1;
    wire [3:0] sp;
    spine core(.p(sp));
    leaf_rack r0(.ups(u0));
    leaf_rack r1(.ups(u1));
    f200 c0(.a(u0[0]), .b(sp[0]));
    f200 c1(.a(u0[1]), .b(sp[1]));
    f200 c2(.a(u1[0]), .b(sp[2]));
    f200 c3(.a(u1[1]), .b(sp[3]));
endmodule
"""
    tcl = """
current_block leaf_rack {
    set down {}
    for {set d 0} {$d < 4} {incr d} {lappend down {*}[get_pins [format {sw/down[%d]} $d]]}
    set up {}
    for {set u 0} {$u < 2} {incr u} {lappend up {*}[get_pins [format {sw/up[%d]} $u]]}
    set_property RT_BANDWIDTH_DOWNLINKS $down [get_cells sw]
    set_property RT_BANDWIDTH_UPLINKS $up [get_cells sw]
    set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells sw]
}
"""
    with h.temp_workspace("f07_t1_01_") as tmp:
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
                },
            },
        )
        graph = tmp / "bw.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        h.check("bandwidth" in str(insp.get("producer_facts", {})).lower(), "expected bandwidth in producer_facts")

        # Also test non-unit integer ratio {3 2}: 3 x 100G downlinks vs 1 x 200G uplink (300G / 200G = 3:2)
        v_32 = """
(* blackbox, rt_spec = "bw.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "bw.leaf.v1" *) module leaf(inout wire [3:0] down, inout wire [1:0] up); endmodule
(* blackbox, rt_spec = "bw.spine.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "bw.f100.v1" *) module f100(inout wire a, b); endmodule
(* blackbox, rt_spec = "bw.f200.v1" *) module f200(inout wire a, b); endmodule
module design;
    wire [2:0] h;
    wire [3:0] d, sp;
    wire [1:0] u;
    leaf sw(.down(d), .up(u));
    spine core(.p(sp));
    genvar i;
    generate for (i = 0; i < 3; i = i + 1) begin : hosts
        srv s(.uplink(h[i]));
        f100 c(.a(h[i]), .b(d[i]));
    end endgenerate
    f200 up0(.a(u[0]), .b(sp[0]));
endmodule
"""
        tcl_32 = """
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {sw/down[0]}] [get_pins {sw/down[1]}] [get_pins {sw/down[2]}]] [get_cells sw]
set_property RT_BANDWIDTH_UPLINKS [get_pins {sw/up[0]}] [get_cells sw]
set_property RT_MAX_OVERSUBSCRIPTION {3 2} [get_cells sw]
"""
        src32 = tmp / "src32"
        h.write_project(
            src32,
            {
                "design.v": v_32,
                "specifications.json": specs,
                "constraints.tcl": tcl_32,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": ["constraints.tcl"],
                },
            },
        )
        g32 = tmp / "bw32.graph"
        _, insp32 = h.source_retire_roundtrip(src32, "design.json", g32)
        h.check("bandwidth" in str(insp32.get("producer_facts", {})).lower(), "expected {3 2} bandwidth in producer_facts")


@case(
    "F7-T1-02",
    tier=1,
    features=("F7",),
    title="Cell-membership aggregate bandwidth across repeated hierarchy (RT_BANDWIDTH_DOWNLINK_CELLS)",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t1_02_cell_membership_bandwidth_repeated_hierarchy() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("cm.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("cm.sw.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("cm.sp.v1", num_ports=3, switch_tier="spine", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("cm.fib.v1", length_mm=1500, modes=["eth100"], mode_defs=[m100]),
            h.make_rack_spec("cm.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "cm.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "cm.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "cm.sp.v1" *) module sp(inout wire [2:0] p); endmodule
(* blackbox, rt_spec = "cm.fib.v1" *) module fib(inout wire a, b); endmodule
module pod(inout wire [1:0] links);
    wire s0, s1;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    assign links = {s1, s0};
endmodule
module pod_fabric(inout wire [1:0] up);
    wire [1:0] hp_links;
    wire [3:0] sp_p;
    pod hp(.links(hp_links));
    sw spine(.p(sp_p));
    fib f0(.a(hp_links[0]), .b(sp_p[0]));
    fib f1(.a(hp_links[1]), .b(sp_p[1]));
    assign up = sp_p[3:2];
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
    fib r0(.a(u[0]), .b(rp[0]));
    fib r1(.a(u[1]), .b(rp[1]));
endmodule
module design;
    wire a, b;
    hall h0(.transit(a));
    hall h1(.transit(b));
    fib transit(.a(a), .b(b));
endmodule
"""
    tcl = """
current_block hall {
    set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells b0/fabric/hp] [get_cells b0]
    set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells b0/fabric] [get_cells b0]
    set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells b0]
}
"""
    with h.temp_workspace("f07_t1_02_") as tmp:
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
                },
            },
        )
        constraints = src / "constraints.tcl"
        constraints.write_text(tcl.replace("[get_cells b0/fabric]", "[get_cells b0/fabric/spine]"))
        h.assert_negative(
            h.run_cli(["validate", str(src / "design.json"), "--format", "json"]),
            expected_tokens=["aggregate downlink/uplink sets overlap one completed route"],
        )
        constraints.write_text(tcl)
        graph = tmp / "cm.graph"
        _, inspection = h.source_retire_roundtrip(src, "design.json", graph)
        groups = inspection["producer_facts"]["bandwidth_constraints"]
        h.check(len(groups) == 1 and groups[0]["count"] == "2", f"expected two hall placements: {groups}")
        cells = groups[0]["fact"]["membership"]["cells"]
        h.check(
            set(cells["b0/fabric"]["pins"]) == {"b0/fabric/spine/p[2]", "b0/fabric/spine/p[3]"},
            f"wrong saved uplink set: {cells}",
        )


@case(
    "F7-T1-03",
    tier=1,
    features=("F7",),
    title="Multi-cable passive path mode selection via RT_PREFERRED_MODE across repeated panels",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
    pending_milestone="M2",
    pending_reason="PassiveModes::NeedsOrder across repeated/exported multi-cable paths (RT-ARCH-1020)",
)
def test_f07_t1_03_passive_path_mode_selection() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    m200 = h.make_mode("eth200", "ethernet", 200_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pm.srv.v1", num_ports=1, modes=["eth100", "eth200"], mode_defs=[m100, m200]),
            h.make_switch_spec("pm.sw.v1", num_ports=4, modes=["eth100", "eth200"], mode_defs=[m100, m200]),
            h.make_cable_spec("pm.fib.v1", length_mm=1500, modes=["eth100", "eth200"], mode_defs=[m100, m200]),
            h.make_rack_spec("pm.rack.v1"),
            {
                "id": "pm.panel.v1",
                "revision": "1",
                "kind": "panel",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "front": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["f0", "f1"]}},
                    "back": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b0", "b1"]}},
                },
                "terminals": [
                    {"id": "f0", "modes": ["eth100", "eth200"], "connector": "LcDuplex"},
                    {"id": "f1", "modes": ["eth100", "eth200"], "connector": "LcDuplex"},
                    {"id": "b0", "modes": ["eth100", "eth200"], "connector": "LcDuplex"},
                    {"id": "b1", "modes": ["eth100", "eth200"], "connector": "LcDuplex"},
                ],
                "modes": [m100, m200],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
                "panel": {"front": ["f0", "f1"], "back": ["b0", "b1"], "wiring": "straight_through", "strand_continuity": "identity"},
            },
        ],
    }
    v = """
(* blackbox, rt_spec = "pm.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pm.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "pm.fib.v1" *) module fib(inout wire a, b); endmodule
(* blackbox, rt_spec = "pm.panel.v1" *) module pnl(inout wire [1:0] front, back); endmodule
(* rt_spec = "pm.rack.v1" *)
module bay(inout wire [1:0] back_bus);
    wire s0, s1;
    wire [1:0] pf;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    pnl p(.front(pf), .back(back_bus));
    fib c0(.a(s0), .b(pf[0]));
    fib c1(.a(s1), .b(pf[1]));
endmodule
module design;
    wire [1:0] b_a, b_b;
    wire [3:0] sp;
    bay x(.back_bus(b_a));
    bay y(.back_bus(b_b));
    sw leaf(.p(sp));
    fib t0(.a(b_a[0]), .b(sp[0]));
    fib t1(.a(b_a[1]), .b(sp[1]));
    fib t2(.a(b_b[0]), .b(sp[2]));
    fib t3(.a(b_b[1]), .b(sp[3]));
endmodule
"""
    with h.temp_workspace("f07_t1_03_") as tmp:
        for pref in ("{eth200 eth100}", "{eth100 eth200}"):
            src = tmp / f"s_{pref[1:7]}"
            tcl = f"set_property RT_PREFERRED_MODE {pref} [get_nets {{x/s0}}]\n"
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
                        "objectives": ["RT_PREFERRED_MODE"],
                    },
                },
            )
            h.assert_ok(h.run_cli(["validate", str(src / "design.json"), "--format", "json"]), f"pref {pref}")


@case(
    "F7-T1-04",
    tier=1,
    features=("F7",),
    title="Optical loss budget, reach by fiber grade (OM4), and polarity (type_a + crossed)",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t1_04_optical_loss_reach_by_grade_and_polarity() -> None:
    m_opt = {
        "id": "eth100_sr",
        "protocol": "ethernet",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 100_000_000_000},
        "fiber_type": "multimode",
        "max_channel_insertion_loss": {"value": {"literal": 2000}, "unit": "millidecibels"},
        "reach": {"by_grade": {"om3": {"value": {"literal": 70000}, "unit": "millimeters"}, "om4": {"value": {"literal": 100000}, "unit": "millimeters"}}},
    }
    specs = {
        "format": "computwin.specifications.v1",
        "connectors": [{
            "id": "TestMpo8",
            "kind": "optical",
            "positions": 2,
            "active_pairs": [{"tx_position": 0, "rx_position": 1}],
            "mated_pair_loss": {"millidecibels": 350, "source": h.CONFIGURED_SOURCE},
        }],
        "components": [
            h.make_server_spec("op.srv.v1", num_ports=1, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestMpo8"),
            h.make_switch_spec("op.sw.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestMpo8"),
            h.make_rack_spec("op.rack.v1"),
            h.make_cable_spec(
                "op.fib.v1",
                length_mm=10000,
                modes=["eth100_sr"],
                mode_defs=[m_opt],
                connector="TestMpo8",
                extra_cable={
                    "fiber_strands": {"literal": 2},
                    "positions": {"literal": 2},
                    "attenuation": {"value": {"literal": 3500}, "unit": "millidecibels_per_kilometer"},
                    "fiber": {"type": "multimode", "grade": "om4"},
                    "polarity": "type_a",
                },
            ),
            {
                "id": "op.panel.v1",
                "revision": "1",
                "kind": "panel",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "front": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["f0", "f1"]}},
                    "back": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b0", "b1"]}},
                },
                "terminals": [
                    {"id": "f0", "modes": ["eth100_sr"], "connector": "TestMpo8"},
                    {"id": "f1", "modes": ["eth100_sr"], "connector": "TestMpo8"},
                    {"id": "b0", "modes": ["eth100_sr"], "connector": "TestMpo8"},
                    {"id": "b1", "modes": ["eth100_sr"], "connector": "TestMpo8"},
                ],
                "modes": [m_opt],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
                "panel": {
                    "front": ["f0", "f1"],
                    "back": ["b0", "b1"],
                    "wiring": "straight_through",
                    "strand_continuity": "identity",
                    "mated_pairs": 2,
                    "internal_loss": {"value": {"literal": 200}, "unit": "millidecibels"},
                    "fiber": {"type": "multimode", "grade": "om4"},
                    "face_adapter": {"front": "key_up_key_down", "back": "key_up_key_down"},
                    "fiber_map": "crossed",
                },
            },
        ],
    }
    v = """
(* blackbox, rt_spec = "op.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "op.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "op.fib.v1" *) module fib(inout wire a, b); endmodule
(* blackbox, rt_spec = "op.panel.v1" *) module pnl(inout wire [1:0] front, back); endmodule
(* rt_spec = "op.rack.v1" *)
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
    with h.temp_workspace("f07_t1_04_") as tmp:
        src = tmp / "src"
        h.write_project(
            src,
            {
                "design.v": v,
                "specifications.json": specs,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": [],
                },
            },
        )
        graph = tmp / "opt.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        ob = insp.get("producer_facts", {}).get("optical_budgets", {})
        s_ob = str(ob)
        h.check("within_budget" in s_ob, f"expected within_budget in optical_budgets: {ob}")
        h.check("correct" in s_ob, f"expected polarity correct in optical_budgets: {ob}")


@case(
    "F7-T1-05",
    tier=1,
    features=("F7",),
    title="Optical --constraints warn populates optical_findings and unstated attenuation yields unknown",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #7",
)
def test_f07_t1_05_optical_warn_mode_and_unknown_state() -> None:
    def make_opt(root: Path, *, attenuation_mdb_km: int | None, loss_cap: int = 1000) -> Path:
        m_opt = {
            "id": "eth100_sr",
            "protocol": "ethernet",
            "lanes": {"literal": 4},
            "rate_bps": {"literal": 100_000_000_000},
            "fiber_type": "multimode",
            "max_channel_insertion_loss": {"value": {"literal": loss_cap}, "unit": "millidecibels"},
            "reach": {"value": {"literal": 100000}, "unit": "millimeters"},
        }
        extra_cable: dict = {
            "fiber_strands": {"literal": 8},
            "positions": {"literal": 8},
            "fiber": {"type": "multimode", "grade": "om4"},
            "polarity": "type_b",
        }
        if attenuation_mdb_km is not None:
            extra_cable["attenuation"] = {
                "value": {"literal": attenuation_mdb_km},
                "unit": "millidecibels_per_kilometer",
            }
        specs = {
            "format": "computwin.specifications.v1",
            "connectors": [_mpo_connector("TestMpo8")],
            "components": [
                h.make_server_spec("ow.srv.v1", num_ports=1, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestMpo8"),
                h.make_switch_spec("ow.sw.v1", num_ports=2, modes=["eth100_sr"], mode_defs=[m_opt], connector="TestMpo8"),
                h.make_cable_spec(
                    "ow.fib.v1",
                    length_mm=50000,
                    modes=["eth100_sr"],
                    mode_defs=[m_opt],
                    connector="TestMpo8",
                    extra_cable=extra_cable,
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
        h.write_project(
            root,
            {
                "design.v": v,
                "specifications.json": specs,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": [],
                },
            },
        )
        return root / "design.json"

    with h.temp_workspace("f07_t1_05_") as tmp:
        e_unk = make_opt(tmp / "unk", attenuation_mdb_km=None)
        h.assert_ok(h.run_cli(["validate", str(e_unk), "--format", "json"]), "unknown optical passes strict")
        insp_unk = h.parse_json_stdout(h.assert_ok(h.run_cli(["inspect", str(e_unk)]), "inspect unk"), "inspect unk")
        h.check("unknown" in str(insp_unk.get("producer_facts", {}).get("optical_budgets", {})).lower(), "expected unknown optical class")

        e_over = make_opt(tmp / "over", attenuation_mdb_km=25000, loss_cap=1000)
        h.assert_negative(h.run_cli(["validate", str(e_over), "--format", "json"]), context="over strict")
        w_res = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(e_over), "--constraints", "warn", "--format", "json"]), "warn optical"),
            "warn optical",
        )
        h.check(w_res["passed"] is True and len(w_res.get("optical_findings", [])) > 0, f"expected optical_findings in warn mode: {w_res}")


# ---------------------------------------------------------------------------
# Feature 8: R2 (1018, 1913) Isolation Plane Range & Exterior Switch Composition (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F8-T1-01",
    tier=1,
    features=("F8",),
    title="Derived dual-rail Clos planes & resilience contract pass and survive source retirement",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t1_01_derived_dual_rail_clos_planes() -> None:
    with h.temp_workspace("f08_t1_01_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/dual-rail-clos", src)
        graph = tmp / "drc.graph"
        val_json, insp_json = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        h.check(val_json["passed"] is True, "dual-rail-clos must pass")
        h.check(len(val_json.get("isolation_findings", [])) == 0, f"expected zero isolation findings: {val_json.get('isolation_findings')}")
        h.check("isolation_constraints" in insp_json.get("producer_facts", {}), "missing isolation_constraints in inspect")


@case(
    "F8-T1-02",
    tier=1,
    features=("F8",),
    title="Mixed derived + listed planes with current_block RT_PLANE_ELEMENTS and RT_CONTRACT_ALLOW_SHARED",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t1_02_mixed_derived_listed_planes_and_allow_shared() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("mp.srv.v1", num_ports=2),
            h.make_switch_spec("mp.sw.v1", num_ports=4, switch_tier="leaf"),
            h.make_cable_spec("mp.fib.v1", length_mm=1500),
            h.make_rack_spec("mp.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "mp.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "mp.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "mp.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "mp.rack.v1" *)
module pod(inout wire [1:0] up, inout wire a_up);
    wire [1:0] n0u, n1u;
    wire [3:0] lp;
    srv n0(.uplink(n0u));
    srv n1(.uplink(n1u));
    sw leaf_a(.p(lp));
    fib fa0(.a(n0u[0]), .b(lp[0]));
    fib fa1(.a(n1u[0]), .b(lp[1]));
    assign a_up = lp[2];
    assign up[0] = n0u[1];
    assign up[1] = n1u[1];
endmodule
module design;
    wire [1:0] up0, up1;
    wire a0, a1;
    wire [3:0] sp;
    sw shared_b(.p(sp));
    pod p0(.up(up0), .a_up(a0));
    pod p1(.up(up1), .a_up(a1));
    fib fa_link(.a(a0), .b(a1));
    fib fb0(.a(up0[0]), .b(sp[0]));
    fib fb1(.a(up0[1]), .b(sp[1]));
    fib fb2(.a(up1[0]), .b(sp[2]));
    fib fb3(.a(up1[1]), .b(sp[3]));
endmodule
"""
    tcl = r"""
create_network_domain dom_a
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {p0/n0/uplink[0]}] [get_pins {p0/n1/uplink[0]}] [get_pins {p1/n0/uplink[0]}] [get_pins {p1/n1/uplink[0]}]] [get_domains dom_a]
create_network_domain dom_b
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {p0/n0/uplink[1]}] [get_pins {p0/n1/uplink[1]}] [get_pins {p1/n0/uplink[1]}] [get_pins {p1/n1/uplink[1]}]] [get_domains dom_b]
create_plane plane_a
create_plane plane_b
set_property RT_PLANE_FROM_DOMAIN [get_domains dom_b] [get_planes plane_b]
current_block pod {
    set_property RT_PLANE_ELEMENTS [get_cells leaf_a] [get_planes plane_a]
}
set_property RT_PLANE_ELEMENTS [get_cells shared_b] [get_planes plane_a]
set c [create_contract iso]
set_property RT_CONTRACT_PLANES [concat [get_planes plane_a] [get_planes plane_b]] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
set_property RT_CONTRACT_ALLOW_SHARED [get_cells shared_b] $c
"""
    with h.temp_workspace("f08_t1_02_") as tmp:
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
                },
            },
        )
        graph = tmp / "mp.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph)
        h.check(val_json["passed"] is True, f"expected pass with RT_CONTRACT_ALLOW_SHARED: {val_json}")


@case(
    "F8-T1-03",
    tier=1,
    features=("F8",),
    title="Exterior switch group plane composition (RT-ARCH-1913) with transit cuts & simulate",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
    pending_milestone="M3",
    pending_reason="Exterior switch group composition & route reuse (RT-ARCH-1913)",
)
def test_f08_t1_03_exterior_switch_group_composition_1913() -> None:
    hdl = """
module pod(inout uplink, inout spare);
    wire [15:0] p;
    wire n, m;
    rt_leaf16 leaf(.p(p));
    assign spare = p[9];
    rt_server s(.uplink(n));
    rt_server t(.uplink(m));
    rt_fiber #(.LENGTH_MM(1000)) first(.a(n),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) second(.a(m),.b(p[1]));
    rt_fiber #(.LENGTH_MM(1000)) shared(.a(p[8]),.b(uplink));
endmodule
module design;
    wire [63:0] all_pins;
    rt_spine16 outside_0(.p(all_pins[0  +: 16]));
    rt_spine16 outside_1(.p(all_pins[16 +: 16]));
    rt_spine16 outside_2(.p(all_pins[32 +: 16]));
    rt_spine16 outside_3(.p(all_pins[48 +: 16]));
    wire [3:0] spares;
    genvar group;
    generate for (group=0; group<4; group=group+1) begin: groups
        pod a(.uplink(all_pins[16*group + 1]), .spare(spares[group]));
        if (group % 2 == 0) begin: extra
            pod b(.uplink(all_pins[16*group + 3]));
        end
    end endgenerate
    rt_fiber #(.LENGTH_MM(1000)) spare(.a(spares[1]), .b(all_pins[29]));
    genvar link;
    generate for (link=0; link<2; link=link+1) begin: bridges
        rt_fiber #(.LENGTH_MM(3000)) transit(.a(all_pins[32*link+15]), .b(all_pins[32*link+31]));
    end endgenerate
endmodule
"""
    tcl = """
set d [create_network_domain pair_0]
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^groups\\[(0|1)\\]/(a|extra/b)/[st]/uplink$}] $d
set d [create_network_domain pair_1]
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^groups\\[(2|3)\\]/(a|extra/b)/[st]/uplink$}] $d
create_plane routed
create_plane observer
set_property RT_PLANE_ELEMENTS [concat [get_cells -regexp {^bridges\\[[0-9]+\\]/transit$}] [get_cells spare]] [get_planes routed]
current_block pod {
    set_property RT_PLANE_ELEMENTS [concat [get_cells first] [get_cells second] [get_cells shared]] [get_planes routed]
    set_property RT_PLANE_ELEMENTS [get_cells leaf] [get_planes observer]
}
set c [create_contract complete]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
"""
    with h.temp_workspace("f08_t1_03_") as tmp:
        src = tmp / "src"
        h.write_project(
            src,
            {
                "design.v": hdl,
                "constraints.tcl": tcl,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "library_dirs": ["bundled:libraries/devices"],
                    "specifications": ["bundled:specifications/illustrative.json"],
                    "constraints": ["constraints.tcl"],
                },
            },
        )
        graph = tmp / "ext.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        sim = h.assert_ok(
            h.run_cli(["simulate", str(graph), "--fail-cable", "bridges[0]/transit"], source_compile=False),
            "simulate bridges[0]/transit",
        )
        h.check(
            "pairs that lose a plane: 8" in sim.stdout and "pairs left below min_planes 1: 8" in sim.stdout,
            f"unexpected simulate cut:\n{sim.stdout}",
        )


@case(
    "F8-T1-04",
    tier=1,
    features=("F8",),
    title="RT_CONTRACT_SEVERITY warning persists isolation_findings and --deny-warning fails",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t1_04_warning_isolation_findings_and_deny_warning() -> None:
    with h.temp_workspace("f08_t1_04_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("tests/fixtures/verilog/warning-disclosures", src)
        graph = tmp / "wd.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)]), "build warning-disclosures")
        h.verify_built_model_dir(graph)
        val_doc = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(graph), "--format", "json"], source_compile=False), "validate wd"),
            "validate wd",
        )
        h.check(val_doc["passed"] is True, "warning-disclosures should pass by default")
        h.check(len(val_doc.get("isolation_findings", [])) > 0, f"expected isolation_findings in JSON: {val_doc}")
        deny = h.run_cli(
            ["validate", str(graph), "--format", "json", "--deny-warning", "verify.IsolationIndependence"],
            source_compile=False,
        )
        h.assert_negative(deny, context="deny IsolationIndependence", expected_tokens=("IsolationIndependence",))


@case(
    "F8-T1-05",
    tier=1,
    features=("F8",),
    title="Wiring rules (full_bipartite, one_to_one, explicit) through passive panel pass",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #8",
)
def test_f08_t1_05_wiring_rules_through_panel() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("wr.srv.v1", num_ports=1),
            h.make_switch_spec("wr.leaf.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("wr.spine.v1", num_ports=4, switch_tier="spine"),
            h.make_cable_spec("wr.fib.v1", length_mm=1500),
            h.make_rack_spec("wr.rack.v1"),
            {
                "id": "wr.panel.v1",
                "revision": "1",
                "kind": "panel",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "front": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["f0", "f1", "f2", "f3"]}},
                    "back": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b0", "b1", "b2", "b3"]}},
                },
                "terminals": [
                    *[{"id": f"f{i}", "modes": ["eth100"], "connector": "LcDuplex"} for i in range(4)],
                    *[{"id": f"b{i}", "modes": ["eth100"], "connector": "LcDuplex"} for i in range(4)],
                ],
                "modes": [h.make_mode("eth100")],
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
                "panel": {"front": ["f0", "f1", "f2", "f3"], "back": ["b0", "b1", "b2", "b3"], "wiring": "straight_through", "strand_continuity": "identity"},
            },
        ],
    }
    v = """
(* blackbox, rt_spec = "wr.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "wr.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "wr.spine.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "wr.fib.v1" *) module fib(inout wire a, b); endmodule
(* blackbox, rt_spec = "wr.panel.v1" *) module pnl(inout wire [3:0] front, back); endmodule
(* rt_spec = "wr.rack.v1" *) module rk(inout wire [3:0] front, back);
    pnl pp(.front(front), .back(back));
endmodule
module design;
    wire s0, s1;
    wire [3:0] l0p, l1p, sp0p, sp1p, pf, pb;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    leaf l0(.p(l0p));
    leaf l1(.p(l1p));
    spine sp0(.p(sp0p));
    spine sp1(.p(sp1p));
    rk patch_rack(.front(pf), .back(pb));
    fib fs0(.a(s0), .b(l0p[0]));
    fib fs1(.a(s1), .b(l1p[0]));
    fib fl0(.a(l0p[2]), .b(pf[0]));
    fib fl1(.a(l0p[3]), .b(pf[1]));
    fib fl2(.a(l1p[2]), .b(pf[2]));
    fib fl3(.a(l1p[3]), .b(pf[3]));
    fib bs0(.a(pb[0]), .b(sp0p[0]));
    fib bs1(.a(pb[1]), .b(sp1p[0]));
    fib bs2(.a(pb[2]), .b(sp0p[1]));
    fib bs3(.a(pb[3]), .b(sp1p[1]));
endmodule
"""
    tcl = """
set r_fb [create_wiring_rule leaf_to_spine]
set_property RT_WIRING_FROM [list [get_pins {l0/p[2]}] [get_pins {l0/p[3]}] [get_pins {l1/p[2]}] [get_pins {l1/p[3]}]] $r_fb
set_property RT_WIRING_TO   [list [get_pins {sp0/p[0]}] [get_pins {sp0/p[1]}] [get_pins {sp1/p[0]}] [get_pins {sp1/p[1]}]] $r_fb
set_property RT_WIRING_PATTERN full_bipartite $r_fb
set_property RT_WIRING_MAP {p; d} $r_fb

set p_a0 [get_pins {l0/p[2]}]
set p_a1 [get_pins {l1/p[2]}]
set t_a0 [get_pins {sp0/p[0]}]
set t_a1 [get_pins {sp0/p[1]}]
set r_o2o [create_wiring_rule leaf_to_sp0_o2o]
set_property RT_WIRING_FROM [list {*}$p_a0 {*}$p_a1] $r_o2o
set_property RT_WIRING_TO   [list {*}$t_a0 {*}$t_a1] $r_o2o
set_property RT_WIRING_PATTERN one_to_one $r_o2o

set p_b0 [get_pins {l0/p[3]}]
set p_b1 [get_pins {l1/p[3]}]
set t_b0 [get_pins {sp1/p[0]}]
set t_b1 [get_pins {sp1/p[1]}]
set r_exp [create_wiring_rule leaf_to_sp1_explicit]
set_property RT_WIRING_FROM [list {*}$p_b0 {*}$p_b1] $r_exp
set_property RT_WIRING_TO   [list {*}$t_b0 {*}$t_b1] $r_exp
set_property RT_WIRING_PATTERN explicit $r_exp
set_property RT_WIRING_PAIRS [concat [list $p_b0 $t_b0] [list $p_b1 $t_b1]] $r_exp
"""
    with h.temp_workspace("f08_t1_05_") as tmp:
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
                },
            },
        )
        res = h.assert_ok(h.run_cli(["validate", str(src / "design.json"), "--format", "json"]), "validate wiring rules")
        doc = h.parse_json_stdout(res, "wiring rules")
        h.check(doc["passed"] is True, f"wiring rules failed: {doc}")


# ---------------------------------------------------------------------------
# Feature 9: R2 (1007) General Term Latency Fold (5 cases)
# ---------------------------------------------------------------------------


def _latency_specs(*, include_leaf_fwd: bool = True) -> dict:
    m_leaf = h.make_mode(
        "eth100",
        "ethernet",
        100_000_000_000,
        1,
        optic_latency={"value": {"literal": 1000}, "unit": "picoseconds"},
        **(
            {"forwarding_latency": {"value": {"literal": 50_000}, "unit": "picoseconds"}}
            if include_leaf_fwd
            else {}
        ),
    )
    m_spine = h.make_mode(
        "eth100",
        "ethernet",
        100_000_000_000,
        1,
        optic_latency={"value": {"literal": 1000}, "unit": "picoseconds"},
        forwarding_latency={"value": {"literal": 60_000}, "unit": "picoseconds"},
    )
    m_plain = h.make_mode(
        "eth100",
        "ethernet",
        100_000_000_000,
        1,
        optic_latency={"value": {"literal": 1000}, "unit": "picoseconds"},
    )
    return {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("lat.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m_plain]),
            h.make_switch_spec("lat.leaf.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m_leaf]),
            h.make_switch_spec("lat.spine.v1", num_ports=4, switch_tier="spine", modes=["eth100"], mode_defs=[m_spine]),
            h.make_cable_spec(
                "lat.fib.v1",
                length_mm=2000,
                modes=["eth100"],
                mode_defs=[m_plain],
                extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}},
            ),
        ],
    }


@case(
    "F9-T1-01",
    tier=1,
    features=("F9",),
    title="Exact latency bound + path spread + pair spread pass and persist in inspect",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t1_01_exact_latency_bound_and_spread_pass() -> None:
    specs = _latency_specs()
    v = """
(* blackbox, rt_spec = "lat.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "lat.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "lat.spine.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "lat.fib.v1" *) module fib(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [3:0] l0p, l1p, sp0p, sp1p;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    leaf l0(.p(l0p));
    leaf l1(.p(l1p));
    spine sp0(.p(sp0p));
    spine sp1(.p(sp1p));
    fib fs0(.a(s0), .b(l0p[0]));
    fib fs1(.a(s1), .b(l1p[0]));
    fib f00(.a(l0p[1]), .b(sp0p[0]));
    fib f01(.a(l0p[2]), .b(sp1p[0]));
    fib f10(.a(l1p[1]), .b(sp0p[1]));
    fib f11(.a(l1p[2]), .b(sp1p[1]));
endmodule
"""
    tcl = """
create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS [concat [get_pins h0/uplink] [get_pins h1/uplink]] [get_domains fabric]
set_property RT_MAX_LATENCY_PS 208000 [get_domains fabric]
set_property RT_MAX_LATENCY_PATH_SPREAD_PS 0 [get_domains fabric]
set_property RT_MAX_LATENCY_PAIR_SPREAD_PS 0 [get_domains fabric]
"""
    with h.temp_workspace("f09_t1_01_") as tmp:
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
                },
            },
        )
        graph = tmp / "lat.graph"
        _, insp = h.source_retire_roundtrip(src, "design.json", graph)
        lb = insp.get("producer_facts", {}).get("latency_bounds", {})
        h.check("208000" in str(lb), f"expected exact 208000 ps bound in inspect.latency_bounds: {lb}")


@case(
    "F9-T1-02",
    tier=1,
    features=("F9",),
    title="Unstated forwarding_latency yields state: unknown (passes strict)",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t1_02_unstated_latency_yields_unknown() -> None:
    specs = _latency_specs(include_leaf_fwd=False)
    v = """
(* blackbox, rt_spec = "lat.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "lat.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "lat.fib.v1" *) module fib(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [3:0] lp;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    leaf l(.p(lp));
    fib f0(.a(s0), .b(lp[0]));
    fib f1(.a(s1), .b(lp[1]));
endmodule
"""
    tcl = """
create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS [concat [get_pins h0/uplink] [get_pins h1/uplink]] [get_domains fabric]
set_property RT_MAX_LATENCY_PS 500000 [get_domains fabric]
"""
    with h.temp_workspace("f09_t1_02_") as tmp:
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
                },
            },
        )
        h.assert_ok(h.run_cli(["validate", str(src / "design.json"), "--format", "json"]), "validate unknown latency")
        insp = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["inspect", str(src / "design.json")]), "inspect unknown latency"), "inspect"
        )
        lb = insp.get("producer_facts", {}).get("latency_bounds", {})
        h.check("unknown" in str(lb).lower(), f"expected unknown state in latency_bounds: {lb}")


@case(
    "F9-T1-03",
    tier=1,
    features=("F9",),
    title="Composite multi-chip switch tray forwarding latency + internal_link handling",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t1_03_composite_switch_latency() -> None:
    with h.temp_workspace("f09_t1_03_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("tests/fixtures/verilog/composite-switch", src)
        graph = tmp / "cs.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph)
        h.check(val_json["passed"] is True, "composite-switch must pass")


@case(
    "F9-T1-04",
    tier=1,
    features=("F9",),
    title="Placement-dependent optic latency across identical repeated scopes",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t1_04_placement_dependent_optic_latency_repeated_scopes() -> None:
    m_fast = h.make_mode("eth_fast", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 1500}, "unit": "picoseconds"})
    m_slow = h.make_mode("eth_slow", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 40000}, "unit": "picoseconds"})
    m_sw_fast = h.make_mode("eth_fast", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 1500}, "unit": "picoseconds"}, forwarding_latency={"value": {"literal": 10000}, "unit": "picoseconds"})
    m_sw_slow = h.make_mode("eth_slow", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 40000}, "unit": "picoseconds"}, forwarding_latency={"value": {"literal": 10000}, "unit": "picoseconds"})
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pl.srv.v1", num_ports=1, modes=["eth_fast", "eth_slow"], mode_defs=[m_fast, m_slow]),
            h.make_switch_spec("pl.sw.v1", num_ports=4, switch_tier="leaf", modes=["eth_fast", "eth_slow"], mode_defs=[m_sw_fast, m_sw_slow]),
            h.make_cable_spec("pl.fib.v1", length_mm=2000, modes=["eth_fast", "eth_slow"], mode_defs=[m_fast, m_slow], extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}}),
        ],
    }
    v = """
(* blackbox, rt_spec = "pl.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pl.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "pl.fib.v1" *) module fib(inout wire a, b); endmodule
module island(inout wire up);
    wire s0, s1;
    wire [3:0] lp;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    sw leaf(.p(lp));
    fib f0(.a(s0), .b(lp[0]));
    fib f1(.a(s1), .b(lp[1]));
    assign up = lp[2];
endmodule
module design;
    wire ua, uz;
    island a_copy(.up(ua));
    island z_copy(.up(uz));
    fib bridge(.a(ua), .b(uz));
endmodule
"""
    tcl = """
create_network_domain d_a
set_property RT_REACHABILITY_TERMINALS [concat [get_pins a_copy/h0/uplink] [get_pins a_copy/h1/uplink]] [get_domains d_a]
set_property RT_MAX_LATENCY_PS 50000 [get_domains d_a]
create_network_domain d_z
set_property RT_REACHABILITY_TERMINALS [concat [get_pins z_copy/h0/uplink] [get_pins z_copy/h1/uplink]] [get_domains d_z]
set_property RT_MAX_LATENCY_PS 50000 [get_domains d_z]
set_property RT_REQUIRE_MODE eth_fast [get_nets a_copy/s0]
set_property RT_REQUIRE_MODE eth_fast [get_nets a_copy/s1]
set_property RT_REQUIRE_MODE eth_slow [get_nets z_copy/s0]
set_property RT_REQUIRE_MODE eth_slow [get_nets z_copy/s1]
"""
    with h.temp_workspace("f09_t1_04_") as tmp:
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
                },
            },
        )
        args = ["validate", str(src / "design.json"), "--format", "json"]
        h.assert_negative(h.run_cli(args), context="strict z_copy over",
                          expected_tokens=("d_z", "190000 ps", "50000 ps"))
        warn = [*args, "--constraints", "warn"]
        connected = h.parse_json_stdout(h.assert_negative(
            h.run_cli(warn), context="bridge shorts the two declared domains",
            expected_tokens=("graph.no_partitions", "short between declared reachability domains"),
        ))
        shorts = [c for c in connected["checks"] if c["check_name"] == "graph.no_partitions"]
        h.check(len(shorts) == 1 and shorts[0]["details"]["scope_alignment"] == "short",
                f"expected a short between d_a and d_z: {shorts}")

        (src / "design.v").write_text(v.replace("    fib bridge(.a(ua), .b(uz));", ""))
        isolated = h.parse_json_stdout(h.assert_ok(h.run_cli(warn), "isolated domains"))
        for report in (connected, isolated):
            findings = [(row["domain"], row["worst_ps"], row["state"])
                        for row in report["latency_findings"]]
            h.check(findings == [("domain:d_z", 190000, "over_bound")],
                    f"expected only the slow island to exceed the cap: {findings}")



@case(
    "F9-T1-05",
    tier=1,
    features=("F9",),
    title="Off-axis 3D frames (RT_ROTATION_DEG + RT_ORIENTATION_AXES golden-ratio) persist cleanly",
    requirement="ORIGINAL_REQUEST §R2, PROJECT.md #9",
)
def test_f09_t1_05_off_axis_3d_frames_oriented_frames() -> None:
    with h.temp_workspace("f09_t1_05_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/oriented-frames", src)
        graph = tmp / "of.graph"
        val_json, insp_json = h.source_retire_roundtrip(src, "design.json", graph)
        h.check(val_json["passed"] is True, "oriented-frames must pass")
        h.check("placement" in str(insp_json).lower() or "orientation" in str(insp_json).lower(), "expected placement frames in inspect")
