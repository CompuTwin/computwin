"""Generate original CompuTwin equipment meshes. Run with Blender's --python.

Geometry is authored in Blender meters, Z-up, front -Y; the standard glTF
exporter converts it to Y-up, front +Z. No external assets or textures are used.
"""

import argparse
from collections import defaultdict
import hashlib
import json
import math
from pathlib import Path
import sys

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
from nvidia_racks import asset_specs


ROOT = Path(__file__).resolve().parents[2]
DEFAULT_OUTPUT = ROOT / "apps/desktop/assets/models"
U = 0.04445
VERSION = 1


def srgb(value):
    return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4


def material(name, rgb, metallic, roughness, emission=0.0):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    color = tuple(srgb(c) for c in rgb) + (1.0,)
    mat.diffuse_color = color
    shader = mat.node_tree.nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = color
    shader.inputs["Metallic"].default_value = metallic
    shader.inputs["Roughness"].default_value = roughness
    if emission:
        shader.inputs["Emission Color"].default_value = color
        shader.inputs["Emission Strength"].default_value = emission
    return mat


def palette(nvidia=False):
    result = {
        "frame": material("Graphite powder-coated steel", (0.20, 0.23, 0.26), 0.62, 0.36),
        "case": material("Satin anodized chassis", (0.39, 0.43, 0.48), 0.80, 0.29),
        "face": material("Dark anodized faceplate", (0.25, 0.28, 0.32), 0.72, 0.31),
        "edge": material("Machined brushed aluminum", (0.67, 0.71, 0.75), 0.86, 0.26),
        "socket": material("Recessed black polymer", (0.042, 0.050, 0.063), 0.0, 0.56),
        "rubber": material("Matte elastomer", (0.095, 0.11, 0.125), 0.0, 0.73),
        "contact": material("Connector contacts", (0.62, 0.49, 0.25), 0.85, 0.32),
        "led": material("Live indicator jade", (0.19, 0.91, 0.64), 0.0, 0.28, 1.5),
        "blue": material("Management indicator ice", (0.27, 0.69, 0.95), 0.0, 0.26, 0.7),
    }
    if nvidia:
        result.update({
            "frame": material("MGX black powder-coated frame", (0.08, 0.085, 0.09), 0.22, 0.47),
            "champagne": material("Champagne anodized reference bezel", (0.58, 0.53, 0.40), 0.82, 0.33),
            "cool": material("Supply coupling blue", (0.12, 0.30, 0.46), 0.55, 0.38),
            "warm": material("Return coupling red", (0.46, 0.16, 0.12), 0.55, 0.38),
        })
    return result



class Geometry:
    """Accumulate components into semantic meshes to keep draw calls bounded."""

    def __init__(self, materials):
        self.materials = materials
        self.groups = defaultdict(lambda: {"vertices": [], "faces": []})

    def shape(self, group, mat, vertices, faces, bevel=0):
        data = self.groups[(group, mat, bevel)]
        offset = len(data["vertices"])
        data["vertices"].extend(vertices)
        data["faces"].extend(tuple(offset + i for i in face) for face in faces)

    def box(self, group, mat, center, size, bevel=0):
        x, y, z = center
        a, b, c = (dimension / 2 for dimension in size)
        vertices = [(x - a, y - b, z - c), (x + a, y - b, z - c),
                    (x + a, y + b, z - c), (x - a, y + b, z - c),
                    (x - a, y - b, z + c), (x + a, y - b, z + c),
                    (x + a, y + b, z + c), (x - a, y + b, z + c)]
        faces = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4),
                 (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]
        self.shape(group, mat, vertices, faces, bevel)

    def cylinder(self, group, mat, center, radius, depth, axis="Y", segments=12):
        def orient(a, b, c):
            return (a, c, b) if axis == "Y" else (a, b, c)
        vertices = []
        for sign in (-1, 1):
            for i in range(segments):
                angle = 2 * math.pi * i / segments
                local = orient(math.cos(angle) * radius, math.sin(angle) * radius, sign * depth / 2)
                vertices.append(tuple(c + v for c, v in zip(center, local)))
        faces = [tuple(reversed(range(segments))), tuple(range(segments, segments * 2))]
        for i in range(segments):
            j = (i + 1) % segments
            faces.append((i, j, j + segments, i + segments))
        # Swapping local Y/Z to aim along Y changes handedness.
        if axis == "Y":
            faces = [tuple(reversed(face)) for face in faces]
        self.shape(group, mat, vertices, faces)

    def finish(self, asset_id, dimensions, extra):
        root = bpy.data.objects.new(asset_id, None)
        bpy.context.collection.objects.link(root)
        root["asset_id"] = asset_id
        root["source_license"] = "Apache-2.0"
        root["generator_version"] = VERSION
        root["width_m"], root["height_m"], root["depth_m"] = dimensions
        for key, value in extra.items():
            root[key] = value
        semantic_roots = {}
        for (group, mat, bevel), data in sorted(self.groups.items()):
            mesh = bpy.data.meshes.new(group)
            mesh.from_pydata(data["vertices"], [], data["faces"])
            mesh.update()
            obj = bpy.data.objects.new(group, mesh)
            bpy.context.collection.objects.link(obj)
            parent = root
            for prefix, semantic_name in (("Ports.", "illustrative_ports"),
                                          ("Drives.", "illustrative_drives"),
                                          ("Front.Accelerator", "illustrative_accelerators"),
                                          ("Reference.", "reference_population")):
                if group.startswith(prefix):
                    if semantic_name not in semantic_roots:
                        semantic = bpy.data.objects.new(semantic_name, None)
                        semantic["illustrative_hardware"] = True
                        bpy.context.collection.objects.link(semantic)
                        semantic.parent = root
                        semantic_roots[semantic_name] = semantic
                    parent = semantic_roots[semantic_name]
                    break
            obj.parent = parent
            obj.data.materials.append(self.materials[mat])
            bpy.context.view_layer.objects.active = obj
            obj.select_set(True)
            if bevel:
                modifier = obj.modifiers.new("Manufactured edge radius", "BEVEL")
                modifier.width = bevel
                modifier.segments = 2
                modifier.affect = "EDGES"
                bpy.ops.object.modifier_apply(modifier=modifier.name)
                for face in obj.data.polygons:
                    face.use_smooth = True
                modifier = obj.modifiers.new("Weighted face normals", "WEIGHTED_NORMAL")
                modifier.keep_sharp = True
                bpy.ops.object.modifier_apply(modifier=modifier.name)
            obj.select_set(False)
        for name, location in getattr(self, "reference_slots", []):
            anchor = bpy.data.objects.new(name, None)
            bpy.context.collection.objects.link(anchor)
            anchor.parent = semantic_roots["reference_population"]
            anchor.location = location
            anchor["reference_slot"] = True
        return root


def rack(geo):
    # 42 U occupy 1.8669 m starting 0.155 m above the floor.
    geo.box("Cabinet.Plinth", "frame", (0, 0, 0.045), (0.60, 1.10, 0.09), 0.005)
    geo.box("Cabinet.Crown", "frame", (0, 0, 2.065), (0.60, 1.10, 0.07), 0.005)
    for x in (-0.276, 0.276):
        for y in (-0.52, 0.52):
            geo.box("Frame.Uprights", "frame", (x, y, 1.07), (0.044, 0.048, 1.98), 0.003)
        for z in (0.115, 1.065, 2.015):
            geo.box("Frame.SideBraces", "frame", (x, 0, z), (0.024, 1.015, 0.032), 0.002)
    for y in (-0.454, 0.454):
        for x in (-0.2326, 0.2326):
            geo.box("Rails.MountingSteel", "edge", (x, y, 1.08845), (0.0152, 0.012, 1.8669), 0.0007)
            # Three square mounting apertures per U; dark inset geometry avoids
            # hundreds of tiny boolean meshes while preserving front readability.
            for unit in range(42):
                for offset in (0.00635, 0.022225, 0.03810):
                    geo.box("Rails.MountingApertures", "socket",
                            (x, y - 0.0062, 0.155 + unit * U + offset), (0.008, 0.0006, 0.008))
    for x in (-0.265, 0.265):
        geo.box("CableManagement.RearChannels", "socket", (x, 0.38, 1.09), (0.036, 0.065, 1.79), 0.001)
        for z in (0.30, 0.60, 0.90, 1.20, 1.50, 1.80):
            geo.box("CableManagement.Retainers", "frame", (x, 0.34, z), (0.043, 0.028, 0.021), 0.002)
    geo.box("Power.RearDistribution", "face", (-0.19, 0.49, 1.08), (0.045, 0.055, 1.65), 0.002)
    for n in range(18):
        geo.box("Power.Outlets", "socket", (-0.19, 0.456, 0.33 + n * 0.084), (0.027, 0.011, 0.045), 0.001)
    geo.box("Power.StatusIndicator", "led", (-0.19, 0.459, 1.91), (0.014, 0.008, 0.008), 0.0005)
    for n in range(12):
        geo.box("Cabinet.TopVentilation", "socket", (-0.165 + n * 0.03, 0, 2.10002), (0.012, 0.67, 0.00004))
    # Front header and badge are separate for future equipment labels.
    geo.box("Cabinet.HeaderInset", "socket", (0, -0.5501, 2.061), (0.39, 0.0008, 0.035))
    geo.box("Cabinet.IdentificationPlate", "edge", (-0.22, -0.5501, 2.061), (0.051, 0.0008, 0.022), 0.0005)
    # Maintain nominal 1.10 m depth with label surfaces inside the cabinet face.
    for (group, _, _), data in geo.groups.items():
        if group in ("Cabinet.HeaderInset", "Cabinet.IdentificationPlate"):
            data["vertices"] = [(x, y + 0.0005, z) for x, y, z in data["vertices"]]


def chassis(geo, height, depth):
    geo.box("Chassis.Shell", "case", (0, 0.0175, height / 2), (0.444, depth - 0.035, height), 0.0013)
    front = -depth / 2 + 0.019
    geo.box("Front.Faceplate", "face", (0, front, height / 2), (0.4826, 0.012, height - 0.003), 0.0009)
    for x in (-0.233, 0.233):
        geo.box("Mounting.Ears", "edge", (x, front - 0.002, height / 2), (0.0166, 0.013, height - 0.004), 0.0008)
        for z in (0.011, height - 0.011):
            geo.cylinder("Mounting.Screws", "socket", (x, front - 0.009, z), 0.0038, 0.002)
            geo.box("Mounting.ScrewSlots", "edge", (x, front - 0.0101, z), (0.0035, 0.0003, 0.0007))
    # Grab handles project toward the defined front bound (no hidden offsets).
    for x in (-0.216, 0.216):
        geo.box("Handles.Grip", "rubber", (x, -depth / 2 + 0.0035, height / 2),
                (0.007, 0.007, max(0.020, height - 0.021)), 0.0018)
        for z in (0.0105, height - 0.0105):
            geo.box("Handles.Standoffs", "edge", (x, front - 0.006, z), (0.009, 0.016, 0.006), 0.001)
    # Lid seams and fasteners catch light at normal inspection distances.
    for x in (-0.210, 0.210):
        geo.box("Chassis.LidSeams", "socket", (x, 0.021, height + 0.00002), (0.0009, depth - 0.055, 0.00004))
        for y in (-depth / 2 + 0.055, depth / 2 - 0.035):
            geo.cylinder("Chassis.LidFasteners", "edge", (x, y, height - 0.0003), 0.0025, 0.0005, axis="Z")
    return front - 0.008


def fan(geo, x, y, z, radius):
    geo.cylinder("Fans.MachinedRims", "edge", (x, y, z), radius, 0.004, segments=24)
    geo.cylinder("Fans.Recesses", "socket", (x, y - 0.0025, z), radius * 0.88, 0.002, segments=24)
    for index in range(7):
        angle = index * 2 * math.pi / 7
        points = []
        for r, a in ((0.22, 0.0), (0.82, 0.20), (0.82, 0.62), (0.32, 0.50)):
            points.append((x + math.cos(angle + a) * r * radius,
                           y - 0.004, z + math.sin(angle + a) * r * radius))
        geo.shape("Fans.Blades", "face", points, [(0, 1, 2, 3)])
    geo.cylinder("Fans.Hubs", "rubber", (x, y - 0.0045, z), radius * 0.25, 0.001, segments=16)
    for offset in (-0.60, -0.30, 0.0, 0.30, 0.60):
        width = 2 * math.sqrt(1 - offset * offset) * radius * 0.88
        geo.box("Fans.Guards", "face", (x, y - 0.0055, z + offset * radius), (width, 0.0012, 0.0015))


def switch(geo):
    height, depth = U, 0.46
    front = chassis(geo, height, depth)
    for row in range(2):
        for col in range(16):
            x, z = -0.186 + col * 0.0248, 0.0122 + row * 0.0198
            geo.box("Ports.Cages", "edge", (x, front, z), (0.0220, 0.0030, 0.0141), 0.00035)
            geo.box("Ports.SocketInteriors", "socket", (x, front - 0.002, z), (0.0193, 0.0015, 0.0100))
            geo.box("Ports.ContactTongues", "contact", (x, front - 0.003, z - 0.0028), (0.0145, 0.0006, 0.0010))
            geo.box("Ports.LinkIndicators", "led" if (col + row) % 3 else "blue",
                    (x + 0.008, front - 0.0023, z + 0.0075), (0.0015, 0.0012, 0.0012))
    for x in (-0.17, -0.055, 0.055, 0.17):
        # Rear fans point outward (+Y); the chassis protects their back faces.
        geo.cylinder("Rear.FanRims", "edge", (x, depth / 2 - 0.0008, height / 2), 0.0165, 0.0014, segments=20)
        geo.cylinder("Rear.FanCenters", "socket", (x, depth / 2 - 0.0001, height / 2), 0.0135, 0.0002, segments=20)
    for n in range(14):
        geo.box("Chassis.AirIntake", "socket", (0, 0.025 + n * 0.01, height + 0.00002), (0.28, 0.003, 0.00004))


def drive(geo, x, front, z, width, height):
    geo.box("Drives.BayRecesses", "socket", (x, front, z), (width, 0.003, height), 0.0005)
    geo.box("Drives.CaddyFaces", "case", (x, front - 0.0022, z), (width - 0.004, 0.002, height - 0.003), 0.0006)
    geo.box("Drives.Latches", "face", (x + width * 0.31, front - 0.0036, z), (width * 0.19, 0.0014, height - 0.004), 0.0004)
    for offset in (-0.23, 0.0, 0.23):
        geo.box("Drives.VentSlots", "socket", (x - width * 0.06, front - 0.0036, z + height * offset),
                (width * 0.60, 0.0009, 0.0013))
    geo.box("Drives.ActivityIndicators", "led", (x + width * 0.38, front - 0.0046, z + height * 0.26),
            (0.0012, 0.0006, 0.0015))


def server(geo, gpu=False):
    height, depth = (4 * U, 0.80) if gpu else (2 * U, 0.65)
    front = chassis(geo, height, depth)
    if gpu:
        for row in range(4):
            drive(geo, -0.155, front, 0.023 + row * 0.039, 0.077, 0.029)
        for row in range(2):
            for col in range(3):
                fan(geo, -0.065 + col * 0.098, front, 0.047 + row * 0.083, 0.036)
        geo.box("Front.AcceleratorStatusStrip", "socket", (0.035, front - 0.001, 0.171), (0.300, 0.002, 0.005))
        for n in range(8):
            geo.box("Front.AcceleratorIndicators", "blue" if n == 7 else "led",
                    (-0.060 + n * 0.027, front - 0.0022, 0.171), (0.010, 0.001, 0.0015))
    else:
        for row in range(2):
            for col in range(8):
                drive(geo, -0.177 + col * 0.0506, front, 0.024 + row * 0.038, 0.046, 0.030)
    # Power/service controls and rear PSU/network silhouettes.
    geo.cylinder("Front.PowerButton", "edge", (0.205, front, height - 0.010), 0.0035, 0.002)
    geo.cylinder("Front.PowerIndicator", "blue", (0.205, front - 0.0015, height - 0.010), 0.0019, 0.001)
    for x in (-0.135, 0.135):
        geo.box("Rear.PSURecesses", "socket", (x, depth / 2 - 0.0008, height / 2), (0.075, 0.0015, height - 0.012), 0.001)
        geo.box("Rear.PSUHandles", "edge", (x, depth / 2 - 0.0001, 0.013), (0.040, 0.0002, 0.003))
    for x in (-0.030, 0.0, 0.030):
        geo.box("Rear.InterfaceSockets", "socket", (x, depth / 2 - 0.0002, height * 0.65), (0.020, 0.0003, 0.011))
    for n in range(12):
        geo.box("Chassis.AirIntake", "socket", (0, depth / 2 - 0.060 - n * 0.011, height + 0.00002),
                (0.30, 0.003, 0.00004))


ASSETS = {
    "rack_cabinet": {"dimensions": (0.60, 2.10, 1.10), "build": rack,
                     "extra": {"rack_units": 42, "unit_height_m": U, "first_unit_base_m": 0.155,
                               "device_front_z_m": 0.4705, "clear_width_m": 0.450,
                               "open_front": True, "illustrative_hardware": True}},
    "switch_1u": {"dimensions": (0.4826, U, 0.46), "build": switch,
                  "extra": {"rack_units": 1, "modeled_port_count": 32, "illustrative_hardware": True}},
    "server_2u": {"dimensions": (0.4826, 2 * U, 0.65), "build": server,
                  "extra": {"rack_units": 2, "illustrative_drive_bays": 16, "illustrative_hardware": True}},
    "gpu_server_4u": {"dimensions": (0.4826, 4 * U, 0.80), "build": lambda geo: server(geo, gpu=True),
                      "extra": {"rack_units": 4, "illustrative_accelerator_indicators": 8, "illustrative_hardware": True}},
}


ASSETS.update(asset_specs())

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--blend-output", type=Path, help="Also save editable Blender source scenes")
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else [])
    args.output.mkdir(parents=True, exist_ok=True)
    manifest = {"schema_version": 1, "generator_version": VERSION, "blender_version": bpy.app.version_string,
                "license": "Apache-2.0", "provenance": "Original geometry and materials generated by graphics/blender/generate_assets.py",
                "units": "meters", "up_axis": "+Y", "front_axis": "+Z", "origin": "bottom center",
                "assets": {}}
    for asset_id, spec in ASSETS.items():
        bpy.ops.wm.read_factory_settings(use_empty=True)
        geo = Geometry(palette(nvidia="hardware_family" in spec["extra"]))
        spec["build"](geo)
        root = geo.finish(asset_id, spec["dimensions"], spec["extra"])
        bpy.context.view_layer.update()
        if args.blend_output and "hardware_family" in spec["extra"]:
            args.blend_output.mkdir(parents=True, exist_ok=True)
            bpy.ops.wm.save_as_mainfile(filepath=str(args.blend_output / f"{asset_id}.blend"))
        triangles = 0
        for obj in root.children_recursive:
            if obj.type == "MESH":
                obj.data.calc_loop_triangles()
                triangles += len(obj.data.loop_triangles)
        path = args.output / f"{asset_id}.glb"
        bpy.ops.export_scene.gltf(filepath=str(path), export_format="GLB", export_yup=True,
                                  export_extras=True, export_animations=False, export_cameras=False,
                                  export_lights=False, export_texcoords=False, export_normals=True,
                                  export_tangents=False, export_materials="EXPORT", export_apply=True)
        manifest["assets"][asset_id] = {"file": path.name, "dimensions_m": dict(zip(("width", "height", "depth"), spec["dimensions"])),
                                       "triangles": triangles, "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                                       "illustrative_hardware": True, "placement": spec["extra"]}
        if "modeled_port_count" in spec["extra"]:
            manifest["assets"][asset_id]["modeled_port_count"] = spec["extra"]["modeled_port_count"]
        print(f"GENERATED {path.name}: {triangles} triangles, {path.stat().st_size} bytes")
    (args.output / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
