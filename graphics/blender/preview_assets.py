"""Import the shipped GLBs and render a studio review sheet with Blender."""

import argparse
from pathlib import Path
import sys

import bpy
from mathutils import Vector


ROOT = Path(__file__).resolve().parents[2]


def load_model(path, location, scale=1.0):
    existing = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=str(path))
    added = set(bpy.data.objects) - existing
    roots = [obj for obj in added if obj.parent not in added]
    parent = bpy.data.objects.new("Display." + path.stem, None)
    bpy.context.collection.objects.link(parent)
    for root in roots:
        root.parent = parent
    parent.location = location
    parent.scale = (scale,) * 3
    return parent


def aim(obj, point):
    obj.rotation_euler = (Vector(point) - obj.location).to_track_quat("-Z", "Y").to_euler()


def light(name, location, power, color, size, target):
    data = bpy.data.lights.new(name, type="AREA")
    data.energy, data.color, data.shape, data.size = power, color, "DISK", size
    obj = bpy.data.objects.new(name, data)
    bpy.context.collection.objects.link(obj)
    obj.location = location
    aim(obj, target)


def surface(name, color, metallic=0.0):
    material = bpy.data.materials.new(name)
    material.diffuse_color = (*color, 1)
    material.use_nodes = True
    shader = material.node_tree.nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (*color, 1)
    shader.inputs["Roughness"].default_value = 0.42
    shader.inputs["Metallic"].default_value = metallic
    return material


def platform(location, size, material):
    bpy.ops.mesh.primitive_cube_add(size=1, location=location)
    obj = bpy.context.object
    obj.name = "Review plinth"
    obj.dimensions = size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    obj.data.materials.append(material)
    modifier = obj.modifiers.new("Rounded edge", "BEVEL")
    modifier.width, modifier.segments = 0.01, 3


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", type=Path, default=ROOT / "apps/desktop/assets/models")
    parser.add_argument("--output", type=Path, default=Path("/tmp/racktwin-blender-contact-sheet.png"))
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else [])
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 40
    scene.cycles.use_denoising = True
    scene.render.resolution_x, scene.render.resolution_y = 1600, 1120
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = str(args.output)
    scene.world = bpy.data.worlds.new("Studio environment")
    scene.world.use_nodes = True
    scene.world.node_tree.nodes["Background"].inputs[0].default_value = (0.16, 0.20, 0.26, 1)
    scene.world.node_tree.nodes["Background"].inputs[1].default_value = 0.34
    scene.view_settings.view_transform = "AgX"
    floor = surface("Studio graphite floor", (0.025, 0.034, 0.047), 0.18)
    plinth = surface("Brushed display base", (0.072, 0.090, 0.115), 0.36)
    platform((0, 0, -0.06), (200, 200, 0.1), floor)
    rack_x, rack_y, rack_z = -0.72, 0.18, 0.035
    platform((rack_x, rack_y, 0.010), (0.72, 1.22, 0.050), plinth)
    load_model(args.models / "rack_cabinet.glb", (rack_x, rack_y, rack_z))
    for model, unit, depth in (("server_2u", 1, 0.65), ("server_2u", 4, 0.65),
                               ("gpu_server_4u", 9, 0.80), ("gpu_server_4u", 14, 0.80),
                               ("gpu_server_4u", 19, 0.80), ("server_2u", 26, 0.65),
                               ("switch_1u", 34, 0.46), ("switch_1u", 37, 0.46)):
        load_model(args.models / f"{model}.glb",
                   (rack_x, rack_y - 0.4705 + depth / 2, rack_z + 0.155 + (unit - 1) * 0.04445))
    # Magnified standalone devices retain their true proportions and materials.
    for model, z, depth in (("switch_1u", 1.64, 0.46), ("server_2u", 0.96, 0.65),
                            ("gpu_server_4u", 0.24, 0.80)):
        scale, x, y = 1.85, 0.69, -0.02
        platform((x, y, z - 0.025), (1.02, depth * scale + 0.08, 0.035), plinth)
        load_model(args.models / f"{model}.glb", (x, y, z), scale)
    light("Key broad softbox", (0.1, -4.1, 5.4), 1150, (0.87, 0.93, 1.0), 4, (0, 0, 1))
    light("Warm edge strip", (-3.2, 0.8, 4.0), 1300, (1.0, 0.84, 0.67), 2, (-0.4, 0, 1))
    light("Cool rim strip", (3.1, 2.0, 3.8), 1550, (0.58, 0.79, 1.0), 2.2, (0, 0, 1))
    light("Front fill", (0.2, -2.8, 1.8), 190, (0.7, 0.85, 1.0), 3, (0, 0, 1.1))
    data = bpy.data.cameras.new("Review camera")
    camera = bpy.data.objects.new("Review camera", data)
    bpy.context.collection.objects.link(camera)
    camera.location = (3.3, -6.8, 3.9)
    aim(camera, (0.0, 0.05, 1.12))
    data.type, data.ortho_scale = "ORTHO", 4.5
    scene.camera = camera
    args.output.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.render.render(write_still=True)
    print(f"REVIEW_IMAGE {args.output}")


if __name__ == "__main__":
    main()
