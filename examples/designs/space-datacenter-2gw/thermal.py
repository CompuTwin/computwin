#!/usr/bin/env python3
"""First-order shell balance from computwin inspect. All distances below are meters."""

import argparse
from collections import Counter
from itertools import combinations
import json
import math
from pathlib import Path
import subprocess
import sys

PHI = (1 + math.sqrt(5)) / 2
SIGMA = 5.670374419e-8  # W m^-2 K^-4, NIST 2022 CODATA
SOLAR = 1361.0  # W m^-2, nominal 1 AU
EMISSIVITY = 0.90
ACTIVE = 0.90
ABSORPTANCE = 0.10
PV_EFFICIENCY = 0.30
DELIVERY = 0.90


def dot(a, b):
    return sum(i * j for i, j in zip(a, b))


def cross(a, b):
    x, y, z = a
    u, v, w = b
    return y*w - z*v, z*u - x*w, x*v - y*u


def unit(v):
    length = math.hypot(*v)
    if not math.isfinite(length) or not length:
        raise ValueError("direction must be nonzero and finite")
    return tuple(x / length for x in v)


def axis(pairs):
    return unit([a + b*PHI for a, b in pairs])


def placed(origin, axes, point):
    return tuple(o + dot(row, point) for o, row in zip(origin, zip(*axes)))


def shell(model):
    """Walk placed children of the shared definitions, using their local frames."""
    terms = model["terms"]
    facts = model["producer_facts"]
    blocks = facts["constraint_evaluation"]["blocks"]
    budget, = facts["power_budgets"]["assessments"]
    members = budget["members"]
    power = {m["specification"]: m["power_milliwatts"] for m in members}
    counts = Counter()

    def children(term, module):
        # The frame and plane indices in the design are named, even if the
        # serialized cells arrive in another order. Slot indices are 0..9.
        cells = terms["definitions"][str(term)]["cells"]
        return sorted((c for c in cells if c["module"] == module), key=lambda c: c["name"])

    def frames(term):
        return {(o["target"], o["property"]): o["value"]
                for row in blocks[str(term)]["obligations"] for o in [row["obligation"]]}

    def position(frame, cell):
        return tuple(x/1000 for x in frame[cell["name"], "PositionMm"]["coordinates"])

    def load(cells):
        counts.update(c["specification"] for c in cells)
        return sum(power[c["specification"]] for c in cells)

    site, = children(terms["root_term"], "space_shell")
    layout = frames(site["term"])
    cores = []
    for core in children(site["term"], "space_core"):
        origin = position(layout, core)
        angle = layout.get((core["name"], "RotationDeg"), {}).get("rotation_udeg", 0)
        if angle not in (0, 180000000):
            raise ValueError("expected the two core frames to differ by a half turn")
        sign = -1 if angle else 1
        spines = children(core["term"], "space_spine_rack")
        frame = frames(core["term"])
        axes = ((sign, 0, 0), (0, 1, 0), (0, 0, sign))
        cores.append(dict(path=core["name"], center=origin, mw=load(spines) / 1e9,
                          spines=[placed(origin, axes, position(frame, c)) for c in spines]))

    faces = []
    pods = children(site["term"], "space_pod")
    for pod in pods:
        name, term = pod["name"], pod["term"]
        origin = position(layout, pod)
        orientation = layout[name, "OrientationAxes"]
        x, y = axis(orientation["x_axis"]), axis(orientation["y_axis"])
        axes = (x, y, cross(x, y))
        surface, = children(term, "space_radiator")
        sides = len(children(surface["term"], "space_sector"))
        banks = children(term, "space_bank_rack")
        leaves = children(term, "space_edge_rack")
        frame = frames(term)
        faces.append(dict(index=int(name.split("[")[1].split("]")[0]), path=name,
                          center=origin, normal=y, tangent=x, sides=sides,
                          local_mw=load(banks + leaves) / 1e9,
                          banks=[placed(origin, axes, position(frame, c)) for c in banks],
                          leaves=[placed(origin, axes, position(frame, c)) for c in leaves]))
    if len(cores) != 2 or any(len(c["spines"]) != 4 for c in cores):
        raise ValueError("expected two four-spine core frames")
    if any(len(f["leaves"]) != len(cores) for f in faces):
        raise ValueError("expected one leaf per plane in each pod")
    if counts != {m["specification"]: m["count"] for m in members} or (
            sum(power[k]*v for k, v in counts.items()) != budget["used_milliwatts"]):
        raise ValueError("placed loads disagree with the shell power budget")
    return sorted(faces, key=lambda f: f["index"]), cores, budget


def polygons(faces):
    """Intersect triples of actual face planes, retaining only points inside the shell."""
    if Counter(f["sides"] for f in faces) != {5: 12, 6: 20}:
        raise ValueError("expected twelve five-sector and twenty six-sector radiators")
    planes = [(f["normal"], dot(f["center"], f["normal"])) for f in faces]
    corners = [[] for f in faces]
    vertices = []
    for triple in combinations(range(len(faces)), 3):
        (a, u), (b, v), (c, w) = (planes[i] for i in triple)
        determinant = dot(a, cross(b, c))
        if abs(determinant) < 1e-10:
            continue
        point = tuple((u*i + v*j + w*k)/determinant
                      for i, j, k in zip(cross(b, c), cross(c, a), cross(a, b)))
        if all(dot(point, n) <= h + 1e-7 for n, h in planes):
            for i in triple:
                corners[i].append(len(vertices))
            vertices.append(point)

    edges = Counter()
    for face, ids in zip(faces, corners):
        x, y = face["tangent"], face["normal"]
        z = cross(y, x)
        ids.sort(key=lambda i: math.atan2(dot(vertices[i], z), dot(vertices[i], x)))
        if len(ids) != face["sides"]:
            raise ValueError(f"sector count disagrees with geometry on {face['path']}")
        face["corners"] = ids
        area = 0
        for i, j in zip(ids, ids[1:] + ids[:1]):
            edges[tuple(sorted((i, j)))] += 1
            area += dot(cross(vertices[i], vertices[j]), y) / 2
        face["area_m2"] = area
    if len(vertices) != 60 or len(edges) != 90 or set(edges.values()) != {2}:
        raise ValueError("radiator surface does not close")
    if any(abs(math.dist(vertices[i], vertices[j]) - 260) > 0.005 for i, j in edges):
        raise ValueError("expected 260 m edges within the rounding of the face centers")
    return vertices


def analyze(model, kelvin, sun):
    faces, cores, budget = shell(model)
    vertices = polygons(faces)
    sun = unit(sun)
    core_mw = sum(core["mw"] for core in cores)
    flux = EMISSIVITY * ACTIVE * SIGMA * kelvin**4
    for f in faces:
        f["load_mw"] = f["local_mw"] + core_mw/len(faces)
        incident = SOLAR * ABSORPTANCE * max(0, dot(sun, f["normal"]))
        f["absorbed_mw"] = f["area_m2"] * incident / 1e6
        f["margin_mw"] = flux * f["area_m2"]/1e6 - f["load_mw"] - f["absorbed_mw"]
        worst = f["load_mw"] * 1e6/f["area_m2"] + SOLAR*ABSORPTANCE
        f["normal_incidence_k"] = (worst / (EMISSIVITY*ACTIVE*SIGMA))**0.25

    used = budget["used_milliwatts"] / 1e9
    area = sum(f["area_m2"] for f in faces)
    local = [math.dist(b, l) for f in faces for b in f["banks"] for l in f["leaves"]]
    radial = [math.dist(f["leaves"][p], s) for f in faces
              for p, core in enumerate(cores) for s in core["spines"]]
    return dict(model_id=model["model_id"], used_mw=used,
                electrical_headroom_mw=budget["effective_cap_milliwatts"]/1e9 - used,
                kelvin=kelvin, sun=sun, shell_m2=area, vertex_radius_m=max(math.hypot(*v) for v in vertices),
                pv_m2=used*1e6/(SOLAR*PV_EFFICIENCY*DELIVERY),
                absorbed_mw=sum(f["absorbed_mw"] for f in faces),
                emitted_mw=area*flux/1e6,
                min_margin_mw=min(f["margin_mw"] for f in faces),
                overloaded=[f["index"] for f in faces if f["margin_mw"] < 0],
                normal_incidence_k=max(f["normal_incidence_k"] for f in faces),
                max_drop_chord_m=max(local), max_radial_chord_m=max(radial),
                vertices=vertices, faces=faces, cores=cores)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("graph", help="built graph directory, or '-' for computwin inspect JSON on stdin")
    parser.add_argument("--kelvin", type=float, default=340.0)
    parser.add_argument("--sun", nargs=3, type=float, default=(1, 0, 0), metavar=("X", "Y", "Z"))
    parser.add_argument("--json", action="store_true", help="include all faces and 3D positions in meters")
    parser.add_argument("--html", type=Path, metavar="PATH", help="write an offline 3D view")
    args = parser.parse_args()
    if not math.isfinite(args.kelvin) or args.kelvin <= 0:
        parser.error("temperature must be positive and finite")
    try:
        model = json.load(sys.stdin) if args.graph == "-" else json.loads(
            subprocess.check_output(["computwin", "inspect", args.graph]))
        result = analyze(model, args.kelvin, args.sun)
        if args.html:
            template = Path(__file__).with_name("shell.html").read_text(encoding="utf-8")
            payload = json.dumps(result, allow_nan=False).replace("<", r"\u003c")
            args.html.write_text(template.replace("__SHELL_MODEL__", payload), encoding="utf-8")
    except (KeyError, IndexError, TypeError, ValueError, OverflowError, OSError,
            subprocess.CalledProcessError) as error:
        parser.error(f"cannot analyze the spherical design: {error}")
    if args.json:
        print(json.dumps(result, indent=2, allow_nan=False))
    else:
        print(f"{result['used_mw']:,.2f} MW system load at {args.kelvin:g} K")
        print(f"{result['shell_m2']:,.0f} m² shell, {result['pv_m2']:,.0f} m² off-shell solar cells")
        print(f"{result['emitted_mw']:,.2f} MW emitted, {result['absorbed_mw']:,.2f} MW absorbed sunlight")
        print(f"{result['min_margin_mw']:.2f} MW minimum face margin for this sun direction")
        print(f"{result['normal_incidence_k']:.2f} K required to cover any face at normal incidence")
        print(f"{len(result['overloaded'])} overloaded faces out of {len(result['faces'])}")
    return int(bool(result["overloaded"]))


if __name__ == "__main__":
    sys.exit(main())
