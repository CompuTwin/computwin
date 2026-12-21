"""End-to-end survivability checks with the pinned Lean installed on PATH."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
EXAMPLE = ROOT / "examples/proofs/survivable-hypercube"
FILE = Path("trust/survivability.json")


def cli(binary, *args, ok=True, env=None):
    p = subprocess.run([binary, *args], capture_output=True, text=True, env=env)
    assert (p.returncode == 0) == ok, (args, p.stdout, p.stderr)
    return p.stdout if ok else p.stdout + p.stderr


def requirement(members, budget=1):
    pins = " ".join(f"[get_pins {{{p}}}]" for p in members)
    return (f"create_network_domain fabric\n"
            f"set_property RT_REACHABILITY_TERMINALS [concat {pins}] [get_domains fabric]\n"
            f"set_property RT_PROVE_CABLE_FAILURES {budget} [get_domains fabric]\n")


def run(binary, tmp):
    root = tmp / "ring"
    shutil.copytree(EXAMPLE, root)
    project = root / "design.v"
    saved = tmp / "ring.graph"
    pins = [name + "/p[0]" for name in ("left", "middle", "right")]
    rules = root / "constraints.tcl"
    rules.write_text(requirement(pins))

    # Three switches with two routes between every pair. The two identical
    # segment modules put different physical cables at their local name "cord".
    wire = """module segment(inout wire a,b);
      rt_fiber #(.LENGTH_MM(2000)) cord(.a(a),.b(b)); endmodule
    module design;
      wire [15:0] a,b,c;
      rt_leaf16 left(.p(a)); rt_leaf16 middle(.p(b)); rt_leaf16 right(.p(c));
      segment first(.a(a[0]),.b(b[0]));
      segment second(.a(b[1]),.b(c[0]));
      segment third(.a(c[1]),.b(a[1]));
    endmodule
    """
    project.write_text(wire)
    cli(binary, "build", project, "-o", saved)
    result, = json.loads(cli(binary, "inspect", saved))["survivability_proofs"]
    facade = ROOT / "physical/computwin"
    facade_env = dict(os.environ, COMPUTWIN_BIN=str(binary))
    rows = json.loads(cli(facade, "validate", saved, env=facade_env))
    assert [r["outcome"] for r in rows if r["rule"] == "RT_PROVE_CABLE_FAILURES"] == ["satisfied"]

    assert (result["status"], result["terminals"], result["physical_cables"]) == ("proved", 3, 3)
    print(f"Ring: {result['status']}, {result['terminals']} terminals, {result['physical_cables']} cables")
    original = (saved / FILE).read_bytes()

    hidden = tmp / "hidden.graph"
    shutil.copytree(saved, hidden)
    (hidden / FILE).unlink()
    with contextlib.closing(sqlite3.connect(hidden / "model.sqlite")) as db:
        with db:
            assert db.execute("update collection set present=0 where name='domain_decls'").rowcount == 1
    seal = hidden / "trust/model.sqlite.json"
    metadata = json.loads(seal.read_bytes())
    digest = hashlib.sha256((hidden / "model.sqlite").read_bytes()).hexdigest()
    metadata.update(sha256=digest, model_id="sha256:" + digest)
    seal.write_text(json.dumps(metadata))
    for command in ("inspect", "validate"):
        assert "required proof domains absent" in cli(binary, command, hidden, ok=False)

    def refuse_replay():
        (saved / FILE).write_bytes(original)
        assert "stale survivability" in cli(binary, "inspect", saved, ok=False)
        assert "stale survivability" in cli(facade, "validate", saved, ok=False, env=facade_env)

    project.write_text(wire.replace(".a(c[1]),.b(a[1])", ".a(c[2]),.b(a[2])"))
    cli(binary, "build", project, "-o", saved)
    refuse_replay()
    project.write_text(wire)
    rules.write_text(requirement(pins[:2]))
    cli(binary, "build", project, "-o", saved)
    refuse_replay()
    rules.write_text(requirement(pins))

    # An edited numeric route must pass the kernel again on every inspect.
    cli(binary, "build", project, "-o", saved)
    proof = json.loads((saved / FILE).read_bytes())
    proof[0]["witness"]["routes"][1][0] = proof[0]["witness"]["routes"][1][1]
    (saved / FILE).write_text(json.dumps(proof))
    assert "Lean checker failed" in cli(binary, "inspect", saved, ok=False)

    # Certificates are typed data. An externally supplied Lean expression is never loaded.
    proof[0]["witness"]["routes"][1][0] = "by sorry"
    (saved / FILE).write_text(json.dumps(proof))
    assert "invalid type" in cli(binary, "inspect", saved, ok=False)

    # Two edges of a tree are individually bridges. The checker names the
    # placed failed cable, including the instance owning its local name.
    project.write_text(wire.replace("segment third(.a(c[1]),.b(a[1]));", ""))
    text = cli(binary, "build", project, "-o", tmp / "bridge.graph", ok=False)
    assert "verified disconnecting failure set" in text and "/cord" in text, text
    print(text.strip())

    # A scoped request must be discharged at both placements, with separate cable names.
    project.write_text(wire.replace("module design;", "module ring;") +
                       "module design; ring east(); ring west(); endmodule\n")
    rules.write_text("current_block ring {\n" + requirement(pins) + "}\n")
    double = tmp / "double.graph"
    cli(binary, "build", project, "-o", double)
    rows = json.loads(cli(binary, "inspect", double))["survivability_proofs"]
    assert len(rows) == 2 and {r["physical_cables"] for r in rows} == {3}, rows
    assert {r["members"][0].split("/")[0] for r in rows} == {"east", "west"}, rows

    # Two stock MPO8 assemblies have four logical lanes each. One physical
    # cut leaves four usable lanes, and two physical cuts remove all eight.
    # Domain terminals are switch access ports so no single-homed endpoint
    # can provide an unrelated cut. The auxiliary access peers have the same
    # bidirectional LC interface as the original servers.
    lanes = tmp / "lanes"
    lanes.mkdir()
    data = {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
            "library_dirs": ["bundled:libraries/devices"],
            "specifications": ["bundled:specifications/illustrative.json",
                               "bundled:specifications/configured/binary-shuffle-part.json",
                               "bundled:specifications/configured/binary-shuffle-support.json"],
            "constraints": ["constraints.tcl"]}
    (lanes / "design.json").write_text(json.dumps(data))
    (lanes / "design.v").write_text("""module design;
      wire [3:0] a0,a1,b0,b1;
      wire [15:0] peer_a,peer_b;
      wire access_a_port,access_b_port;
      binary_shuffle_leaf left(.f0(a0),.f1(a1),.uplink(access_a_port));
      binary_shuffle_leaf right(.f0(b0),.f1(b1),.uplink(access_b_port));
      binary_shuffle_part z_forward(.zeta(a0),.alpha(b0));
      binary_shuffle_part a_reverse(.zeta(b1),.alpha(a1));
      rt_leaf16 peer_left(.p(peer_a)); rt_leaf16 peer_right(.p(peer_b));
      binary_shuffle_patch access_a(.a(peer_a[0]),.b(access_a_port));
      binary_shuffle_patch access_b(.a(peer_b[0]),.b(access_b_port));
    endmodule
    """)
    switches = ["left/uplink", "right/uplink"]
    (lanes / "constraints.tcl").write_text(requirement(switches, 1))
    saved_lanes = tmp / "lanes.graph"
    cli(binary, "build", lanes / "design.v", "-o", saved_lanes)
    lanes_proof, = json.loads(cli(binary, "inspect", saved_lanes))["survivability_proofs"]
    assert lanes_proof["status"] == "proved" and lanes_proof["physical_cables"] == 4, lanes_proof
    (lanes / "constraints.tcl").write_text(requirement(switches, 2))
    text = cli(binary, "build", lanes / "design.v", "-o", saved_lanes, ok=False)
    assert "verified disconnecting failure set" in text and '"z_forward"' in text and '"a_reverse"' in text, text
    print(text.strip())

    # With one physical assembly left, all four logical paths between the two
    # switches disappear together in a single failure.
    # Make the unused auxiliary connector optional in this illustrative SKU.
    support = json.loads((ROOT / "specifications/configured/binary-shuffle-support.json").read_text())
    leaf = next(c for c in support["components"] if c["id"] == "configured.binary-shuffle-leaf.v1")
    leaf["interfaces"]["f1"]["required"] = False
    (lanes / "support.json").write_text(json.dumps(support))
    data["specifications"][-1] = "support.json"
    (lanes / "design.json").write_text(json.dumps(data))
    design = lanes / "design.v"
    design.write_text(design.read_text().replace(
        "binary_shuffle_part a_reverse(.zeta(b1),.alpha(a1));", ""))
    (lanes / "constraints.tcl").write_text(requirement(switches, 1))
    text = cli(binary, "build", design, "-o", saved_lanes, ok=False)
    assert '["z_forward"]' in text and "verified disconnecting failure set" in text, text
    print(text.strip())

    cube = tmp / "cube.graph"
    cli(binary, "build", EXAMPLE / "design.v", "-o", cube)
    proof, = json.loads(cli(binary, "inspect", cube))["survivability_proofs"]
    assert (proof["status"], proof["failure_budget"], proof["terminals"], proof["physical_cables"]
            ) == ("proved", 3, 16, 32), proof
    print(json.dumps(proof, indent=2))

    check_panel_trunk_survivability(binary, tmp, facade, facade_env)
    check_normalized_models(binary, tmp, cube)


def check_panel_trunk_survivability(binary, tmp, facade, facade_env):
    panel = tmp / "panel_trunk"
    panel.mkdir()
    manifest = {
        "format": "computwin.design.v1",
        "top": "design",
        "sources": ["design.v"],
        "library_dirs": ["bundled:libraries/devices"],
        "specifications": ["bundled:specifications/configured/minimal-structured-cabling.json"],
        "constraints": ["constraints.tcl"],
    }
    (panel / "design.json").write_text(json.dumps(manifest))
    panel_wire = """(* rt_spec="configured.minimal.structured.leaf_rack2.v1" *)
    module panel_rack #(parameter PORTS=2)(inout wire [1:0] trunk_port);
      wire [1:0] front;
      wire [31:0] p;
      rt_minimal_structured_panel2 panel(.front(front), .back(trunk_port));
      rt_minimal_structured_leaf sw(.p(p));
      rt_minimal_structured_fiber #(.LENGTH_MM(1000)) patch0(.a(p[0]), .b(front[0]));
      if (PORTS > 1) begin : second
        rt_minimal_structured_fiber #(.LENGTH_MM(1000)) patch1(.a(p[1]), .b(front[1]));
      end
    endmodule
    module design;
      wire [1:0] a, b, c;
      panel_rack left(.trunk_port(a));
      panel_rack middle(.trunk_port(b));
      panel_rack right(.trunk_port(c));
      rt_minimal_structured_fiber #(.LENGTH_MM(5000)) trunk_ab(.a(a[0]), .b(b[0]));
      rt_minimal_structured_fiber #(.LENGTH_MM(5000)) trunk_bc(.a(b[1]), .b(c[0]));
      rt_minimal_structured_fiber #(.LENGTH_MM(5000)) trunk_ca(.a(c[1]), .b(a[1]));
    endmodule
    """
    rack_u = (
        "current_block panel_rack {\n"
        "  set_property RT_RACK_U 42 [get_cells panel]\n"
        "  set_property RT_RACK_U 41 [get_cells sw]\n"
        "}\n"
    )
    pins = [name + "/sw/p[0]" for name in ("left", "middle", "right")]
    (panel / "design.v").write_text(panel_wire)
    (panel / "constraints.tcl").write_text(rack_u + requirement(pins, 1))
    saved_panel = tmp / "panel_ring.graph"
    cli(binary, "build", panel / "design.v", "-o", saved_panel)
    panel_proof, = json.loads(cli(binary, "inspect", saved_panel))["survivability_proofs"]
    assert (
        panel_proof["status"],
        panel_proof["failure_budget"],
        panel_proof["terminals"],
        panel_proof["physical_cables"],
    ) == ("proved", 1, 3, 9), panel_proof
    rows = json.loads(cli(facade, "validate", saved_panel, env=facade_env))
    assert [r["outcome"] for r in rows if r["rule"] == "RT_PROVE_CABLE_FAILURES"] == ["satisfied"]
    print(
        f"Panel/trunk ring: {panel_proof['status']}, "
        f"{panel_proof['terminals']} terminals, {panel_proof['physical_cables']} physical cables"
    )

    # Tamper & stale replay checks on multi-segment witness certificates.
    original_cert = (saved_panel / FILE).read_bytes()
    tampered = json.loads(original_cert)
    tampered[0]["witness"]["routes"][1][0] = tampered[0]["witness"]["routes"][1][1]
    (saved_panel / FILE).write_text(json.dumps(tampered))
    assert "Lean checker failed" in cli(binary, "inspect", saved_panel, ok=False)

    (panel / "design.v").write_text(
        panel_wire.replace("patch1(.a(p[1]), .b(front[1]))", "patch1(.a(p[2]), .b(front[1]))")
    )
    cli(binary, "build", panel / "design.v", "-o", saved_panel)
    (saved_panel / FILE).write_bytes(original_cert)
    assert "stale survivability" in cli(binary, "inspect", saved_panel, ok=False)
    assert "stale survivability" in cli(facade, "validate", saved_panel, ok=False, env=facade_env)

    # Two cable failures disconnect a 2-connected 3-segment-per-link panel/trunk ring.
    (panel / "design.v").write_text(panel_wire)
    (panel / "constraints.tcl").write_text(rack_u + requirement(pins, 2))
    cut2 = cli(binary, "build", panel / "design.v", "-o", tmp / "panel_cut2.graph", ok=False)
    assert "verified disconnecting failure set" in cut2, cut2
    print(cut2.strip())

    # Removing one trunk cable (and its panel patch cords) leaves a single 3-segment route chain
    # whose 1-cable cut is certified in Lean.
    tree_wire = (
        panel_wire.replace("panel_rack left(.trunk_port(a));", "panel_rack #(.PORTS(1)) left(.trunk_port(a));")
        .replace("panel_rack right(.trunk_port(c));", "panel_rack #(.PORTS(1)) right(.trunk_port(c));")
        .replace("rt_minimal_structured_fiber #(.LENGTH_MM(5000)) trunk_ca(.a(c[1]), .b(a[1]));", "")
    )
    (panel / "design.v").write_text(tree_wire)
    (panel / "constraints.tcl").write_text(rack_u + requirement(pins, 1))
    cut1 = cli(binary, "build", panel / "design.v", "-o", tmp / "panel_cut1.graph", ok=False)
    assert "verified disconnecting failure set" in cut1, cut1
    assert any(seg in cut1 for seg in ("/patch0", "/patch1", "trunk_ab", "trunk_bc")), cut1
    print(cut1.strip())


LEAN_RELEASE = "4.19.0"
LEAN_REVISION = "6caaee842e9495688c1567e78c0e68dbb96942aa"
NORMALIZED_LEAN = ROOT / "formal/lean/NormalizedModel.lean"


def extract_normalized_snapshot(sqlite_path):
    with contextlib.closing(sqlite3.connect(sqlite_path)) as db:
        fmt, top, _ = db.execute("select format, top, components_indexed from snapshot").fetchone()
        assert fmt == "computwin.physical-snapshot.v1", fmt
        term_rows = db.execute(
            "select id, definition, base, placements from physical_term order by id"
        ).fetchall()
        n = len(term_rows)
        assert [r[0] for r in term_rows] == list(range(n)), term_rows
        roots = [tid for tid, defn, base, _ in term_rows if defn == top and base is None]
        assert len(roots) == 1, roots
        root = roots[0]
        terms = [(base, int(placements)) for _, _, base, placements in term_rows]

        cells = [[] for _ in range(n)]
        for p_id, ordinal, k_id in db.execute(
            """select p.id, c.ordinal, k.id
               from cell c
               join physical_term p on p.definition = c.owner and p.base is null
               join physical_term k on k.definition = c.child and k.base is null
               order by p.id, c.ordinal"""
        ).fetchall():
            assert ordinal == len(cells[p_id]), (p_id, ordinal, len(cells[p_id]))
            cells[p_id].append(k_id)

        indeg = [0] * n
        for p_id in range(n):
            for c_id in cells[p_id]:
                indeg[c_id] += 1
        rank = [0] * n
        queue = [t for t in range(n) if indeg[t] == 0]
        while queue:
            u = queue.pop(0)
            for v in cells[u]:
                if rank[v] <= rank[u]:
                    rank[v] = rank[u] + 1
                indeg[v] -= 1
                if indeg[v] == 0:
                    queue.append(v)

        contexts = [[] for _ in range(n)]
        for term, ordinal, weight in db.execute(
            "select term, ordinal, weight from placement_context order by term, ordinal"
        ).fetchall():
            assert ordinal == len(contexts[term]), (term, ordinal, len(contexts[term]))
            contexts[term].append(int(weight))

        edges = db.execute(
            """select parent, parent_context, child, first, until, context
               from context_edge
               order by parent, parent_context, child, first"""
        ).fetchall()

        variants = db.execute(
            "select base, context, term from variant order by base, context"
        ).fetchall()

        fact_keys = {}
        overrides = []
        for term, context, collection, key, pointer in db.execute(
            """select term, context, collection, key, pointer
               from fact_override
               order by term, context, collection, key, pointer"""
        ).fetchall():
            fk = fact_keys.setdefault((collection, key, pointer), len(fact_keys))
            overrides.append((term, context, fk))

    return {
        "root": root,
        "terms": terms,
        "cells": cells,
        "rank": rank,
        "contexts": contexts,
        "edges": [list(e) for e in edges],
        "variants": [list(v) for v in variants],
        "overrides": [list(o) for o in overrides],
    }


def render_normalized_instance(snap):
    library = NORMALIZED_LEAN.read_text()
    terms_lit = ", ".join(
        f"⟨{'none' if b is None else f'some {b}'}, {pl}⟩" for b, pl in snap["terms"]
    )
    cells_lit = ", ".join("[" + ", ".join(map(str, cs)) + "]" for cs in snap["cells"])
    rank_lit = ", ".join(map(str, snap["rank"]))
    ctxs_lit = ", ".join("[" + ", ".join(map(str, ws)) + "]" for ws in snap["contexts"])
    edges_lit = ", ".join(
        f"⟨{p}, {pc}, {c}, {f}, {u}, {cc}⟩" for p, pc, c, f, u, cc in snap["edges"]
    )
    vars_lit = ", ".join(f"⟨{b}, {c}, {t}⟩" for b, c, t in snap["variants"])
    ovs_lit = ", ".join(f"⟨{t}, {c}, {fk}⟩" for t, c, fk in snap["overrides"])
    return (
        f"{library}\n"
        f"namespace Instance\n"
        f"open CompuTwin.NormalizedModel\n"
        f"set_option maxRecDepth 65536\n"
        f"set_option maxHeartbeats 16000000\n"
        f"def snapshot : Snapshot := {{\n"
        f"  root := {snap['root']}\n"
        f"  terms := [{terms_lit}]\n"
        f"  cells := [{cells_lit}]\n"
        f"  rank := [{rank_lit}]\n"
        f"  contexts := [{ctxs_lit}]\n"
        f"  edges := [{edges_lit}]\n"
        f"  variants := [{vars_lit}]\n"
        f"  overrides := [{ovs_lit}]\n"
        f"}}\n"
        f"theorem valid : ConservationCertificate snapshot := conserved snapshot (by decide)\n"
        f"#print axioms Instance.valid\n"
        f"end Instance\n"
    )


def verify_normalized_in_lean(snap, tmp, ok=True):
    env = dict(os.environ)
    env.pop("LEAN_SYSROOT", None)
    env.pop("LEAN_SRC_PATH", None)
    with tempfile.TemporaryDirectory(dir=tmp) as d:
        work = Path(d)
        env["LEAN_PATH"] = str(work)
        ver = subprocess.run(
            ["lean", "--short-version"], cwd=work, env=env, capture_output=True, text=True, check=True
        ).stdout.strip()
        rev = subprocess.run(
            ["lean", "--githash"], cwd=work, env=env, capture_output=True, text=True, check=True
        ).stdout.strip()
        assert (ver, rev) == (LEAN_RELEASE, LEAN_REVISION), (ver, rev)
        inst = work / "Instance.lean"
        inst.write_text(render_normalized_instance(snap))
        res = subprocess.run(
            ["lean", "--trust=0", "-j", "1", "-DwarningAsError=true", "Instance.lean"],
            cwd=work,
            env=env,
            capture_output=True,
            text=True,
        )
        assert (res.returncode == 0) == ok, (ok, res.stdout, res.stderr)
        if ok:
            out = res.stdout.strip()
            if out != "'Instance.valid' does not depend on any axioms":
                prefix = "'Instance.valid' depends on axioms: ["
                assert out.startswith(prefix) and out.endswith("]"), out
                axioms = set(out[len(prefix):-1].split(", "))
                assert axioms <= {"propext", "Quot.sound", "Classical.choice"}, axioms


def check_normalized_models(binary, tmp, cube_graph):
    msc_graph = tmp / "msc_norm.graph"
    cli(binary, "build", ROOT / "examples/designs/minimal-structured-cabling/design.v", "-o", msc_graph)
    bcs_graph = tmp / "bcs_norm.graph"
    cli(binary, "build", ROOT / "examples/designs/binary-cable-shuffle/design.v", "-o", bcs_graph)

    # Also build a design exercising non-empty `variant` and `fact_override` tables.
    vo_proj = tmp / "var_override_proj"
    vo_proj.mkdir()
    (vo_proj / "design.json").write_text(json.dumps({
        "format": "computwin.design.v1",
        "top": "design",
        "sources": ["design.v"],
        "library_dirs": ["bundled:libraries/devices"],
        "specifications": ["bundled:specifications/configured/minimal-structured-cabling.json"],
        "constraints": ["constraints.tcl"],
    }))
    (vo_proj / "design.v").write_text("""module design;
      wire [1:0] p0, p1, p2;
      wire [31:0] s;
      rt_minimal_structured_compute_rack r0(.p(p0));
      rt_minimal_structured_compute_rack r1(.p(p1));
      rt_minimal_structured_compute_rack r2(.p(p2));
      rt_minimal_structured_leaf sw(.p(s));
      rt_minimal_structured_fiber f0(.a(p0[0]), .b(s[0]));
      rt_minimal_structured_fiber f1(.a(p0[1]), .b(s[1]));
      rt_minimal_structured_fiber f2(.a(p1[0]), .b(s[2]));
      rt_minimal_structured_fiber f3(.a(p1[1]), .b(s[3]));
      rt_minimal_structured_fiber f4(.a(p2[0]), .b(s[4]));
      rt_minimal_structured_fiber f5(.a(p2[1]), .b(s[5]));
    endmodule
    """)
    (vo_proj / "constraints.tcl").write_text("""
    set_property RT_RACK_U 1 [get_cells {r0/panel}]
    set_property RT_RACK_U 10 [get_cells {r0/nodes[0]/node}]
    set_property RT_RACK_U 11 [get_cells {r0/nodes[1]/node}]
    set_property RT_RACK_U 2 [get_cells {r1/panel}]
    set_property RT_RACK_U 20 [get_cells {r1/nodes[0]/node}]
    set_property RT_RACK_U 21 [get_cells {r1/nodes[1]/node}]
    set_property RT_RACK_U 1 [get_cells {r2/panel}]
    set_property RT_RACK_U 10 [get_cells {r2/nodes[0]/node}]
    """)
    vo_graph = tmp / "vo_norm.graph"
    cli(binary, "build", vo_proj / "design.v", "-o", vo_graph)

    snapshots = {}
    for label, gdir in (
        ("survivable-hypercube", cube_graph),
        ("minimal-structured-cabling", msc_graph),
        ("binary-cable-shuffle", bcs_graph),
        ("variant-and-override", vo_graph),
    ):
        snap = extract_normalized_snapshot(gdir / "model.sqlite")
        verify_normalized_in_lean(snap, tmp, ok=True)
        snapshots[label] = snap
        print(
            f"NormalizedModel certified: {label} "
            f"({len(snap['terms'])} terms, {len(snap['edges'])} edges, "
            f"{len(snap['variants'])} variants, {len(snap['overrides'])} overrides)"
        )

    assert snapshots["variant-and-override"]["variants"], "expected non-empty variant rows"
    assert snapshots["variant-and-override"]["overrides"], "expected non-empty fact_override rows"

    # Negative tamper 1: context_edge interval overlap.
    vo = snapshots["variant-and-override"]
    overlap = json.loads(json.dumps(vo))
    # Find two edges sharing (parent, parentCtx) and make the first overlap the second.
    by_parent = {}
    for idx, e in enumerate(overlap["edges"]):
        by_parent.setdefault((e[0], e[1]), []).append(idx)
    pair = next(idxs for idxs in by_parent.values() if len(idxs) >= 2)
    i0, i1 = pair[0], pair[1]
    if overlap["edges"][i0][3] > overlap["edges"][i1][3]:
        i0, i1 = i1, i0
    overlap["edges"][i0][4] = overlap["edges"][i1][4]
    verify_normalized_in_lean(overlap, tmp, ok=False)

    # Negative tamper 2: context_edge interval gap (uncovered cell ordinal).
    msc = snapshots["minimal-structured-cabling"]
    gap = json.loads(json.dumps(msc))
    wide_idx = next(i for i, e in enumerate(gap["edges"]) if e[4] - e[3] >= 2)
    gap["edges"][wide_idx][4] -= 1
    verify_normalized_in_lean(gap, tmp, ok=False)

    # Negative tamper 3: corrupting physical_term.placements (base term & variant term).
    bad_base_pl = json.loads(json.dumps(snapshots["survivable-hypercube"]))
    non_root = next(i for i in range(len(bad_base_pl["terms"])) if i != bad_base_pl["root"])
    b_opt, pl = bad_base_pl["terms"][non_root]
    bad_base_pl["terms"][non_root] = [b_opt, pl + 1]
    verify_normalized_in_lean(bad_base_pl, tmp, ok=False)

    bad_unconstrained_pl = json.loads(json.dumps(snapshots["binary-cable-shuffle"]))
    non_root_u = next(
        i for i in range(len(bad_unconstrained_pl["terms"])) if i != bad_unconstrained_pl["root"]
    )
    b_opt_u, pl_u = bad_unconstrained_pl["terms"][non_root_u]
    bad_unconstrained_pl["terms"][non_root_u] = [b_opt_u, pl_u + 1]
    verify_normalized_in_lean(bad_unconstrained_pl, tmp, ok=False)

    bad_var_pl = json.loads(json.dumps(vo))
    var_tid = bad_var_pl["variants"][0][2]
    vb_opt, vpl = bad_var_pl["terms"][var_tid]
    bad_var_pl["terms"][var_tid] = [vb_opt, vpl + 1]
    verify_normalized_in_lean(bad_var_pl, tmp, ok=False)

    # Negative tamper 4: duplicating an override in fact_override.
    dup_ov = json.loads(json.dumps(vo))
    dup_ov["overrides"].append(list(dup_ov["overrides"][0]))
    verify_normalized_in_lean(dup_ov, tmp, ok=False)

    # Negative tamper 5: variant referencing an invalid context ordinal.
    bad_var_ctx = json.loads(json.dumps(vo))
    bad_var_ctx["variants"][0][1] = 999
    verify_normalized_in_lean(bad_var_ctx, tmp, ok=False)


def check_unavailable(binary, tmp):
    project = tmp / "unavailable"
    shutil.copytree(EXAMPLE, project)
    tools = tmp / "bin"
    tools.mkdir()
    (tools / "lean").write_text("#!/bin/sh\nexit 7\n")
    (tools / "lean").chmod(0o755)
    env = dict(os.environ, PATH=str(tools) + os.pathsep + os.environ["PATH"])
    saved = tmp / "unavailable.graph"
    text = cli(binary, "build", project / "design.v", "-o", saved, env=env, ok=False)
    assert "Lean checker failed" in text, text
    assert not saved.exists()
    rules = project / "constraints.tcl"
    rules.write_text(rules.read_text().split("set_property RT_PROVE_")[0])
    cli(binary, "build", project / "design.v", "-o", saved, env=env)
    assert "survivability_proofs" not in json.loads(cli(binary, "inspect", saved, env=env))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--computwin", default="computwin")
    parser.add_argument("--unavailable-only", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        check_unavailable(args.computwin, Path(work))
        if not args.unavailable_only:
            run(args.computwin, Path(work))
