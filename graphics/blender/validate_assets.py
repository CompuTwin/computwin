#!/usr/bin/env python3
"""Inspect actual exported GLB geometry using only Python's standard library."""

import argparse
import hashlib
import json
import math
from pathlib import Path
import struct
import sys

from nvidia_racks import asset_specs, COMPUTE_UNITS, NVLINK_UNITS, POWER_UNITS, MANAGEMENT_UNITS, FIRST_U, U


ROOT = Path(__file__).resolve().parents[2]
DEFAULT_MODELS = ROOT / "apps/desktop/assets/models"
EXPECTED = {
    "rack_cabinet": (0.6000, 2.1000, 1.1000),
    "switch_1u": (0.4826, 0.04445, 0.4600),
    "server_2u": (0.4826, 0.08890, 0.6500),
    "gpu_server_4u": (0.4826, 0.17780, 0.8000),
}

EXPECTED.update({name: spec["dimensions"] for name, spec in asset_specs().items()})

def require(condition, message):
    if not condition:
        raise ValueError(message)


def read_glb(path):
    data = path.read_bytes()
    require(len(data) >= 20, f"{path.name}: truncated GLB")
    magic, version, length = struct.unpack_from("<III", data)
    require((magic, version, length) == (0x46546C67, 2, len(data)),
            f"{path.name}: invalid GLB header")
    chunks = {}
    offset = 12
    while offset < len(data):
        size, kind = struct.unpack_from("<II", data, offset)
        offset += 8
        require(offset + size <= len(data), f"{path.name}: truncated chunk")
        chunks[kind] = data[offset:offset + size]
        offset += size
    return json.loads(chunks[0x4E4F534A]), chunks[0x004E4942]


def accessor_values(doc, binary, index):
    accessor = doc["accessors"][index]
    require("sparse" not in accessor, "Sparse geometry is outside this asset contract")
    view = doc["bufferViews"][accessor["bufferView"]]
    require(view.get("buffer", 0) == 0, "Only embedded GLB geometry is supported")
    components = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}[accessor["type"]]
    fmt = {5121: "B", 5123: "H", 5125: "I", 5126: "f"}[accessor["componentType"]]
    layout = struct.Struct("<" + fmt * components)
    stride = view.get("byteStride", layout.size)
    offset = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
    end = view.get("byteOffset", 0) + view["byteLength"]
    require(stride >= layout.size, "Invalid geometry stride")
    require(offset + max(0, accessor["count"] - 1) * stride + layout.size <= end <= len(binary),
            "Geometry accessor exceeds its embedded buffer")
    return [layout.unpack_from(binary, offset + n * stride) for n in range(accessor["count"])]


def transform(point, node):
    if "matrix" in node:
        m = node["matrix"]
        return tuple(sum(m[c * 4 + r] * point[c] for c in range(3)) + m[12 + r]
                     for r in range(3))
    p = [a * b for a, b in zip(point, node.get("scale", [1, 1, 1]))]
    x, y, z, w = node.get("rotation", [0, 0, 0, 1])
    # Quaternion-vector rotation, followed by translation.
    uv = (y * p[2] - z * p[1], z * p[0] - x * p[2], x * p[1] - y * p[0])
    uuv = (y * uv[2] - z * uv[1], z * uv[0] - x * uv[2], x * uv[1] - y * uv[0])
    return tuple(p[i] + 2 * (w * uv[i] + uuv[i]) + node.get("translation", [0, 0, 0])[i]
                 for i in range(3))


def inspect_asset(path, expected, manifest_entry):
    doc, binary = read_glb(path)
    require(not doc.get("images") and not doc.get("textures"), f"{path.name}: unexpected textures")
    require(all("uri" not in buffer for buffer in doc["buffers"]), "External geometry reference")
    require(4 <= len(doc["materials"]) <= 16, f"{path.name}: material budget/variety")
    for material in doc["materials"]:
        pbr = material["pbrMetallicRoughness"]
        require(0 <= pbr.get("metallicFactor", 1) <= 1, "Invalid metallic factor")
        require(0.1 <= pbr.get("roughnessFactor", 1) <= 1, "Invalid roughness factor")
        require(material.get("alphaMode", "OPAQUE") == "OPAQUE", "Unexpected transparency")
    roots = doc["scenes"][doc.get("scene", 0)]["nodes"]
    require(len(roots) == 1, f"{path.name}: expected one asset root")
    root = doc["nodes"][roots[0]]
    require(root.get("extras", {}).get("asset_id") == path.stem, "Missing asset identity")
    require(root["extras"].get("source_license") == "Apache-2.0", "Missing asset provenance")
    require(root["extras"].get("illustrative_hardware") is True
            and manifest_entry.get("illustrative_hardware") is True,
            f"{path.name}: illustrative hardware must not claim catalog accuracy")
    if path.stem in asset_specs():
        spec = asset_specs()[path.stem]
        for key in ["hardware_family", "reference_url", "elevation_basis", "dimension_basis"]:
            require(root["extras"].get(key) == spec["extra"][key], f"{path.name}: missing source basis {key}")
        if path.stem.startswith("rack_"):
            population = [doc["nodes"][i] for i in root.get("children", [])
                          if doc["nodes"][i].get("name") == "reference_population"]
            require(len(population) == 1, "Reference equipment cannot be omitted independently")
            slots = [doc["nodes"][i] for i in population[0].get("children", [])
                     if doc["nodes"][i].get("extras", {}).get("reference_slot")]
            for role, units in [("Compute", COMPUTE_UNITS), ("NVLink", NVLINK_UNITS),
                                ("Power", POWER_UNITS), ("Management", MANAGEMENT_UNITS)]:
                selected = sorted([n for n in slots if n["name"].startswith("Reference." + role + ".")], key=lambda n: n["name"])
                require(len(selected) == len(units), f"{path.name}: wrong {role} slot population")
                for node, unit in zip(selected, units):
                    require(abs(node["translation"][1] - (FIRST_U + (unit - 1) * U)) < 0.00001,
                            f"{path.name}: {node['name']} lost its reference elevation")
    if path.stem == "switch_1u":
        require(root["extras"].get("modeled_port_count") == manifest_entry.get("modeled_port_count") == 32,
                "Switch illustrative port count is not declared")
        illustrative_roots = [i for i in root.get("children", [])
                              if doc["nodes"][i].get("name") == "illustrative_ports"]
        require(len(illustrative_roots) == 1, "Switch port assembly cannot be independently hidden")
        require(doc["nodes"][illustrative_roots[0]].get("children"), "Empty illustrative port assembly")
    points, triangle_count, primitive_count, mesh_names = [], 0, 0, []

    def visit(index, ancestors):
        nonlocal triangle_count, primitive_count
        node = doc["nodes"][index]
        chain = [node] + ancestors
        if "mesh" in node:
            require(bool(node.get("name")), "Unnamed model component")
            mesh_names.append(node["name"])
            for primitive in doc["meshes"][node["mesh"]]["primitives"]:
                require(primitive.get("mode", 4) == 4, "Non-triangle geometry")
                local_points = accessor_values(doc, binary, primitive["attributes"]["POSITION"])
                indices = accessor_values(doc, binary, primitive["indices"])
                require(len(indices) % 3 == 0 and all(i[0] < len(local_points) for i in indices),
                        "Invalid triangle indices")
                require(all(math.isfinite(v) for p in local_points for v in p), "Non-finite geometry")
                triangle_count += len(indices) // 3
                primitive_count += 1
                for point in local_points:
                    for parent in chain:
                        point = transform(point, parent)
                    points.append(point)
        for child in node.get("children", []):
            visit(child, chain)

    visit(roots[0], [])
    require((100 if path.stem.endswith("_nvlink_tray") else 500) <= triangle_count <= 40000,
            f"{path.name}: triangle budget/detail ({triangle_count})")
    require(primitive_count <= (64 if path.stem.startswith("rack_") and path.stem != "rack_cabinet" else 40), f"{path.name}: excessive draw primitives ({primitive_count})")
    require(len(mesh_names) >= 4, f"{path.name}: semantic components missing")
    low = tuple(min(point[i] for point in points) for i in range(3))
    high = tuple(max(point[i] for point in points) for i in range(3))
    size = tuple(hi - lo for lo, hi in zip(low, high))
    require(all(abs(a - b) < 0.0002 for a, b in zip(size, expected)),
            f"{path.name}: bounds {size}, expected {expected} (X/Y/Z meters)")
    require(abs(low[1]) < 0.0002 and abs(high[0] + low[0]) < 0.0002
            and abs(high[2] + low[2]) < 0.0002, f"{path.name}: origin is not bottom-centered")
    require(manifest_entry["sha256"] == hashlib.sha256(path.read_bytes()).hexdigest(),
            f"{path.name}: manifest hash mismatch")
    require(manifest_entry["triangles"] == triangle_count, f"{path.name}: triangle metadata mismatch")
    require(manifest_entry["dimensions_m"] == dict(zip(("width", "height", "depth"), expected)),
            f"{path.name}: dimensions metadata mismatch")
    print(f"PASS {path.name}: {triangle_count:,} triangles, {primitive_count} primitives, "
          f"{path.stat().st_size:,} bytes, bounds {tuple(round(s, 5) for s in size)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", type=Path, default=DEFAULT_MODELS)
    parser.add_argument("--compare", type=Path, help="Compare a second independently regenerated asset set")
    args = parser.parse_args()
    required = [args.models / f"{asset}.glb" for asset in EXPECTED] + [args.models / "manifest.json"]
    require(all(path.is_file() for path in required),
            "Missing production assets: " + ", ".join(path.name for path in required if not path.is_file()))
    manifest = json.loads((args.models / "manifest.json").read_text())
    require(manifest["units"] == "meters" and manifest["up_axis"] == "+Y"
            and manifest["front_axis"] == "+Z", "Invalid coordinate contract")
    require(set(manifest["assets"]) == set(EXPECTED), "Incomplete asset manifest")
    for asset, dimensions in EXPECTED.items():
        inspect_asset(args.models / f"{asset}.glb", dimensions, manifest["assets"][asset])
    require(sum(path.stat().st_size for path in required) < 10_000_000, "Asset collection exceeds 10 MB")
    if args.compare:
        for path in required:
            require(path.read_bytes() == (args.compare / path.name).read_bytes(),
                    f"Non-reproducible output: {path.name}")
        print("PASS independent regeneration is byte-for-byte identical")
    print(f"PASS asset contract; {len(EXPECTED)} original texture-free models below the 10 MB collection budget")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, FileNotFoundError, struct.error) as error:
        print(f"FAIL {error}", file=sys.stderr)
        sys.exit(1)
