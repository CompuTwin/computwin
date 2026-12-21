"""Render the exported NVIDIA reference rack assemblies and save an editable scene."""
import argparse
from pathlib import Path
import sys
import bpy
sys.path.insert(0, str(Path(__file__).resolve().parent))
from preview_assets import load_model, aim, light, surface, platform
from nvidia_racks import PROFILES

ROOT = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", type=Path, default=ROOT / "apps/desktop/assets/models")
    parser.add_argument("--output", type=Path, default=Path("/tmp/racktwin-nvidia-racks-20260927"))
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else [])
    args.output.mkdir(parents=True, exist_ok=True)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 40
    scene.cycles.use_denoising = True
    scene.render.resolution_x, scene.render.resolution_y = 1920, 1280
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.world = bpy.data.worlds.new("Reference studio")
    scene.world.use_nodes = True
    scene.world.node_tree.nodes["Background"].inputs[0].default_value = (0.24, 0.26, 0.30, 1)
    scene.world.node_tree.nodes["Background"].inputs[1].default_value = 0.5
    scene.view_settings.view_transform = "AgX"
    floor = surface("Studio floor", (0.022, 0.028, 0.038), 0.1)
    plinth = surface("Display bases", (0.055, 0.067, 0.082), 0.3)
    lettering = surface("Display lettering", (0.8, 0.85, 0.9))
    platform((0, 0, -0.07), (200, 200, 0.1), floor)
    labels = []
    for index, (family, profile) in enumerate(PROFILES.items()):
        x = (index - 1) * 1.22
        platform((x, 0, 0), (0.76, 1.34, 0.04), plinth)
        load_model(args.models / ("rack_" + family + "_nvl72.glb"), (x, 0, 0.02))
        curve = bpy.data.curves.new("Label", type="FONT")
        curve.body, curve.size, curve.align_x = profile["label"], 0.085, "CENTER"
        obj = bpy.data.objects.new(profile["label"], curve)
        bpy.context.collection.objects.link(obj)
        obj.data.materials.append(lettering)
        labels.append((obj, x))
    light("Front key", (0, -4, 4.2), 1800, (1, 0.93, 0.83), 5, (0, 0, 1.2))
    light("Back key", (0, 4, 4.4), 1700, (0.75, 0.87, 1), 5, (0, 0, 1.2))
    light("Side key", (-4, 0, 3), 950, (1, 1, 1), 3, (0, 0, 1.2))
    data = bpy.data.cameras.new("Reference camera")
    camera = bpy.data.objects.new("Reference camera", data)
    bpy.context.collection.objects.link(camera)
    data.type, data.ortho_scale = "ORTHO", 4.35
    scene.camera = camera
    for view, sign in [("front", -1), ("rear", 1)]:
        camera.location = (0.65 if sign < 0 else -0.65, sign * 9, 3.0)
        aim(camera, (0, 0, 1.05))
        for obj, x in labels:
            obj.location = (x, sign * 0.83, -0.025)
            obj.rotation_euler = camera.rotation_euler
        scene.render.filepath = str(args.output / ("nvidia-racks-" + view + ".png"))
        bpy.ops.render.render(write_still=True)
    camera.location = (0.65, -9, 3.0)
    aim(camera, (0, 0, 1.05))
    for obj, x in labels:
        obj.location = (x, -0.83, -0.025)
        obj.rotation_euler = camera.rotation_euler
    bpy.ops.wm.save_as_mainfile(filepath=str(args.output / "nvidia-reference-racks.blend"))
    print("REFERENCE_REVIEW " + str(args.output))

if __name__ == "__main__":
    main()
