"""Runs only in the Unreal Editor Python commandlet, before launching the app."""

import json
from pathlib import Path

import unreal


project = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_dir()))
tools = unreal.AssetToolsHelpers.get_asset_tools()
assets = unreal.get_editor_subsystem(unreal.EditorAssetSubsystem)
materials = unreal.MaterialEditingLibrary
usage = unreal.MaterialUsage.MATUSAGE_INSTANCED_STATIC_MESHES

# The procedural interior meshes share one lit, tintable surface. Create it
# inside the staged project so no engine material or source mesh is modified.
paint = assets.load_asset("/Game/Bodies/BoardSurface") if assets.does_asset_exist(
    "/Game/Bodies/BoardSurface") else tools.create_asset(
        "BoardSurface", "/Game/Bodies", unreal.Material, unreal.MaterialFactoryNew())
materials.delete_all_material_expressions(paint)
tint = materials.create_material_expression(paint, unreal.MaterialExpressionVectorParameter, -400, 0)
tint.set_editor_property("parameter_name", "Tint")
tint.set_editor_property("default_value", unreal.LinearColor(0.1, 0.2, 0.2, 1))
materials.connect_material_property(tint, "", unreal.MaterialProperty.MP_BASE_COLOR)
for prop, amount, pos in ((unreal.MaterialProperty.MP_ROUGHNESS, 0.37, 150),
                          (unreal.MaterialProperty.MP_METALLIC, 0.28, 230)):
    constant = materials.create_material_expression(paint, unreal.MaterialExpressionConstant, -250, pos)
    constant.set_editor_property("r", amount)
    materials.connect_material_property(constant, "", prop)
materials.set_base_material_usage(paint, usage, True)
materials.recompile_material(paint)
if not assets.save_loaded_asset(paint, only_if_is_dirty=False):
    raise RuntimeError("Could not save the component material")

paths = {}
for body in sorted((project / "SourceBodies").glob("*.glb")):
    task = unreal.AssetImportTask()
    task.set_editor_property("automated", True)
    task.set_editor_property("replace_existing", True)
    task.set_editor_property("save", True)
    task.set_editor_property("filename", str(body))
    task.set_editor_property("destination_path", "/Game/Bodies/" + body.stem)
    tools.import_asset_tasks([task])
    meshes = [obj for obj in task.get_objects() if isinstance(obj, unreal.StaticMesh)]
    if len(meshes) != 1:
        raise RuntimeError(f"Expected one mesh for {body.name}, got {len(meshes)}")
    mesh = meshes[0]
    if not mesh.get_editor_property("static_materials"):
        raise RuntimeError(f"Missing material slots for {body.name}")
    # Set usage on the imported instance only. The Interchange parent lives
    # in the user's engine installation and is shared with other projects.
    for slot in mesh.get_editor_property("static_materials"):
        material = slot.get_editor_property("material_interface")
        if not material or not material.get_path_name().startswith("/Game/Bodies/"):
            raise RuntimeError(f"Unexpected material for {body.name}")
        if isinstance(material, unreal.MaterialInstanceConstant):
            materials.set_material_usage_override(material, usage, True, True)
        else:
            materials.set_base_material_usage(material, usage, True)
        if not assets.save_loaded_asset(material, only_if_is_dirty=False):
            raise RuntimeError(f"Failed to save {material.get_path_name()}")
    paths[body.stem] = mesh.get_path_name()
(project / "ImportedBodies.json").write_text(json.dumps(paths, indent=2))
