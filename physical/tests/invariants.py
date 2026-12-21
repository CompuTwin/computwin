"""Closed-form analytical invariants for computwin.physical-snapshot.v1 SQLite models."""
from collections import defaultdict
from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3

SNAPSHOT_FORMAT = "computwin.physical-snapshot.v1"


def verify_physical_invariants(db_path: Path, *, check_seal: bool = True) -> None:
    """Verify structural, multiplicity, wire-bound, and clause/validation laws on model.sqlite."""
    db_path = Path(db_path)
    if db_path.is_dir():
        db_path = db_path / "model.sqlite"
    if not db_path.is_file():
        raise AssertionError(f"missing physical snapshot: {db_path}")

    if check_seal:
        seal_path = db_path.parent / "trust/model.sqlite.json"
        if seal_path.is_file():
            seal = json.loads(seal_path.read_bytes())
            digest = hashlib.sha256(db_path.read_bytes()).hexdigest()
            if seal.get("sha256") != digest:
                raise AssertionError(f"seal sha256 {seal.get('sha256')} != {digest}")
            if seal.get("model_id") != f"sha256:{digest}":
                raise AssertionError(f"seal model_id {seal.get('model_id')} != sha256:{digest}")

    with closing(sqlite3.connect(db_path.as_uri() + "?mode=ro", uri=True)) as db:
        # 1. Schema & Seal Format
        tables = {
            name
            for (name,) in db.execute(
                "select name from sqlite_schema where type in ('table', 'view')"
            )
        }
        required_tables = {
            "snapshot",
            "compiler",
            "definition",
            "cell",
            "wire_shape",
            "wire_binding",
            "wire_run",
            "physical_term",
            "placement_context",
            "context_edge",
            "variant",
            "authored_clause",
            "validation",
        }
        missing = required_tables - tables
        if missing:
            raise AssertionError(f"snapshot missing required schema objects: {sorted(missing)}")

        snap_rows = db.execute("select format, top, components_indexed from snapshot").fetchall()
        if len(snap_rows) != 1:
            raise AssertionError(f"expected exactly 1 snapshot row, got {snap_rows}")
        fmt, top, comp_idx = snap_rows[0]
        if fmt != SNAPSHOT_FORMAT:
            raise AssertionError(f"unexpected snapshot format {fmt!r}")
        if comp_idx not in (0, 1):
            raise AssertionError(f"unexpected components_indexed {comp_idx!r}")

        comp_rows = db.execute(
            "select profile, frontend, version, constraints_profile from compiler"
        ).fetchall()
        if len(comp_rows) != 1 or not all(isinstance(v, str) and v for v in comp_rows[0]):
            raise AssertionError(f"invalid compiler metadata rows: {comp_rows}")

        defs = {r[0] for r in db.execute("select id from definition")}
        if top not in defs:
            raise AssertionError(f"snapshot top {top!r} missing from definition table")

        terms = db.execute(
            "select id, definition, base, placements from physical_term"
        ).fetchall()
        if not terms:
            raise AssertionError("physical_term is empty")

        base_by_id = {}
        base_by_def = {}
        total_by_def = defaultdict(int)
        variants = []
        for tid, defn, base, placements in terms:
            if defn not in defs:
                raise AssertionError(f"physical_term {tid} references unknown definition {defn!r}")
            count = int(placements)
            if str(count) != placements or count < 0:
                raise AssertionError(f"invalid placements encoding {placements!r} on term {tid}")
            total_by_def[defn] += count
            if base is None:
                if tid in base_by_id or defn in base_by_def:
                    raise AssertionError(f"duplicate base physical_term for {defn!r} ({tid})")
                base_by_id[tid] = (defn, count)
                base_by_def[defn] = (tid, count)
            else:
                variants.append((tid, defn, base, count))

        if set(base_by_def) != defs:
            raise AssertionError("base physical_term rows must cover definition 1-to-1")

        variant_by_id = {}
        for tid, defn, base, count in variants:
            if base not in base_by_id:
                raise AssertionError(f"variant term {tid} references missing base term {base}")
            if defn != base_by_id[base][0]:
                raise AssertionError(
                    f"variant term {tid} definition {defn!r} != base definition {base_by_id[base][0]!r}"
                )
            variant_by_id[tid] = (base, count)

        cells_by_owner = defaultdict(list)
        child_counts = defaultdict(lambda: defaultdict(int))
        for owner, name, child, ordinal in db.execute(
            "select owner, name, child, ordinal from cell order by owner, ordinal"
        ):
            if owner not in defs or child not in defs:
                raise AssertionError(f"cell {owner}.{name} -> {child} references unknown definition")
            if ordinal != len(cells_by_owner[owner]):
                raise AssertionError(
                    f"non-contiguous cell ordinal in {owner}: got {ordinal}, expected {len(cells_by_owner[owner])}"
                )
            cells_by_owner[owner].append((name, child))
            child_counts[child][owner] += 1

        roots = [
            (tid, defn, base_count, total_by_def[defn])
            for tid, (defn, base_count) in base_by_id.items()
            if defn not in child_counts
        ]
        if len(roots) != 1:
            raise AssertionError(f"expected exactly 1 root base physical_term, found {roots}")
        root_id, root_def, root_base_count, root_total_count = roots[0]
        if root_def != top or root_base_count != 1 or root_total_count != 1:
            raise AssertionError(
                f"invalid root physical_term: {(root_id, root_def, root_base_count, root_total_count)} vs top={top!r}"
            )

        # 2. Multiplicity & Placement Conservation Law
        for tid, (defn, _) in base_by_id.items():
            if tid == root_id:
                continue
            conserved = sum(
                total_by_def[parent_def] * mult
                for parent_def, mult in child_counts[defn].items()
            )
            if total_by_def[defn] != conserved:
                raise AssertionError(
                    f"placement conservation violated for {defn} (term {tid}): "
                    f"stored {total_by_def[defn]} != conserved {conserved}"
                )

        pc_by_term = defaultdict(list)
        pc_weights = {}
        for term, ordinal, weight, first, facts in db.execute(
            "select term, ordinal, weight, first, facts from placement_context order by term, ordinal"
        ):
            if term not in base_by_id:
                raise AssertionError(f"placement_context references non-base term {term}")
            if ordinal != len(pc_by_term[term]):
                raise AssertionError(
                    f"non-contiguous placement_context ordinal on term {term}: {ordinal}"
                )
            w = int(weight)
            if str(w) != weight or w <= 0:
                raise AssertionError(
                    f"placement_context weight must be positive integer string, got {weight!r}"
                )
            json.loads(first)
            json.loads(facts)
            pc_by_term[term].append(w)
            pc_weights[(term, ordinal)] = w

        for term, weights in pc_by_term.items():
            defn = base_by_id[term][0]
            if sum(weights) != total_by_def[defn]:
                raise AssertionError(
                    f"placement_context weights sum {sum(weights)} != placements {total_by_def[defn]} on {defn}"
                )

        variant_weight_sums = defaultdict(int)
        mapped_contexts = set()
        for base, ctx, vterm in db.execute("select base, context, term from variant"):
            if vterm not in variant_by_id or variant_by_id[vterm][0] != base:
                raise AssertionError(f"invalid variant mapping {(base, ctx, vterm)}")
            if (base, ctx) not in pc_weights:
                raise AssertionError(f"variant {(base, ctx, vterm)} missing placement_context")
            variant_weight_sums[vterm] += pc_weights[(base, ctx)]
            mapped_contexts.add((base, ctx))

        for vterm, (_, count) in variant_by_id.items():
            if variant_weight_sums[vterm] != count:
                raise AssertionError(
                    f"variant {vterm} placements {count} != context weight sum {variant_weight_sums[vterm]}"
                )

        for term, weights in pc_by_term.items():
            unmapped_weight = sum(
                w for ordinal, w in enumerate(weights) if (term, ordinal) not in mapped_contexts
            )
            if unmapped_weight != base_by_id[term][1]:
                raise AssertionError(
                    f"base term {term} placements {base_by_id[term][1]} != unmapped context weight {unmapped_weight}"
                )

        # 3. Wire-Run & Bounds Law (including context_edge cell-run bounds and weight conservation)
        edges_by_target = defaultdict(list)
        for parent, pctx, child, first, until, ctx, ordinal in db.execute(
            "select parent, parent_context, child, first, until, context, ordinal "
            "from context_edge order by child, context, ordinal"
        ):
            if (parent, pctx) not in pc_weights or (child, ctx) not in pc_weights:
                raise AssertionError(
                    f"context_edge references unknown context: parent={(parent, pctx)}, child={(child, ctx)}"
                )
            parent_def = base_by_id[parent][0]
            child_def = base_by_id[child][0]
            parent_cells = cells_by_owner[parent_def]
            if not (0 <= first < until <= len(parent_cells)):
                raise AssertionError(
                    f"invalid context_edge bounds [{first}, {until}) for {len(parent_cells)} cells in {parent_def}"
                )
            for idx in range(first, until):
                if parent_cells[idx][1] != child_def:
                    raise AssertionError(
                        f"context_edge cell {parent_def}[{idx}] places {parent_cells[idx][1]}, expected {child_def}"
                    )
            if ordinal != len(edges_by_target[(child, ctx)]):
                raise AssertionError(f"non-contiguous context_edge ordinal on {(child, ctx)}")
            edges_by_target[(child, ctx)].append(pc_weights[(parent, pctx)] * (until - first))

        for (child, ctx), incoming in edges_by_target.items():
            if child != root_id and sum(incoming) != pc_weights[(child, ctx)]:
                raise AssertionError(
                    f"context_edge flow {sum(incoming)} != context weight {pc_weights[(child, ctx)]} on {(child, ctx)}"
                )

        shapes = defaultdict(list)
        for shape, pos, delta, width in db.execute(
            "select shape, position, delta, width from wire_shape order by shape, position"
        ):
            if width <= 0 or pos < 0:
                raise AssertionError(f"invalid wire_shape row {(shape, pos, delta, width)}")
            shapes[shape].append((pos, delta, width))

        shape_bounds = {}
        for shape, segs in shapes.items():
            cursor = 0
            min_d = None
            max_d = None
            for pos, delta, width in segs:
                if pos != cursor:
                    raise AssertionError(f"non-contiguous wire_shape {shape} position {pos} != {cursor}")
                cursor += width
                min_d = delta if min_d is None else min(min_d, delta)
                max_d = (delta + width) if max_d is None else max(max_d, delta + width)
            shape_bounds[shape] = (cursor, min_d, max_d)

        cell_pairs = {(owner, name) for owner, rows in cells_by_owner.items() for name, _ in rows}
        for owner, cell, pin, shape, first, step, net, least, past in db.execute(
            "select owner, cell, pin, shape, first, step, net, least, past from wire_binding"
        ):
            if owner not in defs:
                raise AssertionError(f"wire_binding references unknown owner {owner!r}")
            if cell != "" and (owner, cell) not in cell_pairs:
                raise AssertionError(f"wire_binding references unknown cell {owner}.{cell}")
            if shape not in shape_bounds:
                raise AssertionError(f"wire_binding {owner}.{cell}:{pin} references missing wire_shape {shape}")
            total_w, min_d, max_d = shape_bounds[shape]
            if step not in (-1, 0, 1) or (total_w > 1 and step not in (-1, 1)):
                raise AssertionError(f"invalid wire_binding step {step} for width {total_w}")
            if not (0 <= least < past):
                raise AssertionError(f"invalid wire_binding bounds [{least}, {past}) on {owner}.{cell}:{pin}")
            if least != net + min_d or past != net + max_d:
                raise AssertionError(
                    f"wire_binding bounds [{least}, {past}) != shape span [{net + min_d}, {net + max_d})"
                )

        # 4. Authored Clause & Validation Integrity
        val_rows = db.execute("select position, result from validation order by position").fetchall()
        if not val_rows:
            raise AssertionError("validation table must be non-empty")
        for idx, (pos, res) in enumerate(val_rows):
            if pos != idx:
                raise AssertionError(f"non-contiguous validation position {pos} != {idx}")
            if not isinstance(json.loads(res), dict):
                raise AssertionError("validation result must decode to a JSON object")

        clause_rows = db.execute(
            "select rowid - 1, owner, target, rule, value, sets from authored_clause order by rowid"
        ).fetchall()
        for idx, (ordinal, owner, target, rule, value, sets) in enumerate(clause_rows):
            if ordinal != idx:
                raise AssertionError(f"non-contiguous authored_clause ordinal {ordinal} != {idx}")
            if owner not in defs:
                raise AssertionError(f"authored_clause references unknown owner {owner!r}")
            if not isinstance(target, str) or not isinstance(rule, str) or not rule:
                raise AssertionError(f"invalid authored_clause target/rule: {(target, rule)}")
            json.loads(value)
            if not isinstance(json.loads(sets), list):
                raise AssertionError("authored_clause sets must decode to a JSON list")
