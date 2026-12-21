"""Regenerate illustrative component meshes for the native PCB inspector with Blender."""
import math
from pathlib import Path

import bpy

DEST = Path(__file__).resolve().parents[2] / "apps/desktop/assets/models/pcb"
DEST.mkdir(parents=True, exist_ok=True)


def material(name, rgb, metal=0):
    mat = bpy.data.materials.new(name)
    mat.diffuse_color = (*rgb, 1)
    mat.use_nodes = True
    shader = mat.node_tree.nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = mat.diffuse_color
    shader.inputs["Metallic"].default_value = metal
    shader.inputs["Roughness"].default_value = 0.37
    return mat


def box(name, point, size, mat):
    bpy.ops.mesh.primitive_cube_add(size=1, location=point)
    obj = bpy.context.object
    obj.name, obj.dimensions = name, size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    obj.data.materials.append(mat)


def cylinder(name, x, z, length, radius, mat):
    bpy.ops.mesh.primitive_cylinder_add(vertices=20, radius=radius, depth=length,
                                        location=(x, 0, z), rotation=(0, math.pi / 2, 0))
    obj = bpy.context.object
    obj.name = name
    obj.data.materials.append(mat)


def save(name):
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.join()
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    bpy.context.object.name = name
    bpy.ops.export_scene.gltf(filepath=str(DEST / (name + ".glb")), export_format="GLB",
                              use_selection=True, export_yup=True)
    bpy.ops.object.delete()


bpy.ops.object.select_all(action="SELECT")
bpy.ops.object.delete()
black = material("Molded body", (.032, .045, .053))
tin = material("Tinned lead", (.67, .72, .73), .65)
blue = material("Blue solder mask", (.025, .15, .29))
green = material("Green solder mask", (.032, .21, .125))
ochre = material("Resistor coating", (.72, .48, .22))
silver = material("Cathode marking", (.82, .80, .73))
gold = material("Gold contacts", (.76, .51, .14), .5)

# Axial models span 7.62 units between the centers of the two carrier lands.
# The orientation of the banded end is set from the actual cathode coordinate.
for name, coat in [("diode", black), ("resistor", ochre)]:
    cylinder("Axial lead", 0, 1.25, 7.62, .16, tin)
    cylinder("Body", 0, 1.25, 4.1 if name == "diode" else 5.5, 1.1, coat)
    if name == "diode":
        cylinder("Cathode band", 1.32, 1.25, .54, 1.115, silver)
    save(name)

# Package outlines use nominal drawing units. Height and device details serve
# identification in the inspector; installed clearances require measured parts.
for name, length, width, mask in [("cmod", 70, 20, blue), ("sidecar", 23, 18, green), ("pico", 51, 21, green)]:
    box("PCB", (0, 0, .7), (length, width, 1.4), mask)
    body_x = 0 if name != "sidecar" else -2
    box("Controller", (body_x, 0, 1.9), (width * .45, width * .45, 1), black)
    usb_x = (length / 2 - 2.4) * (-1 if name == "cmod" else 1)
    box("USB shell", (usb_x, 0, 2.6), (4.8, 8.4, 2.4), tin)
    face_x = usb_x + (2.42 if usb_x > 0 else -2.42)
    box("USB opening", (face_x, 0, 2.65), (.12, 6.9, 1.45), black)
    if name == "cmod":
        box("Factory Pmod socket", (length / 2 - 2.8, 0, 3.2), (5.4, 15.2, 3.6), black)
        for x in (length / 2 - 4.05, length / 2 - 1.51):
            for row in range(6):
                box("Socket opening", (x, (row - 2.5) * 2.54, 5.03), (1.1, 1.1, .1), gold)
    save(name)

# One reusable mesh per underside termination. Renderers instance these at full pitch.
box("Square post", (0, 0, .98), (.62, .62, 1.96), tin)
curve = bpy.data.curves.new("Copper wrap", "CURVE")
curve.dimensions = "3D"
curve.bevel_depth = .1
curve.bevel_resolution = 1
spline = curve.splines.new("POLY")
spline.points.add(23)
corners = ((.39, .39), (-.39, .39), (-.39, -.39), (.39, -.39))
for i, point in enumerate(spline.points):
    x, y = corners[i % 4]
    point.co = (x, y, .24 + .055 * i, 1)
coil = bpy.data.objects.new("Wrapped conductor", curve)
bpy.context.collection.objects.link(coil)
coil.data.materials.append(material("Copper", (.68, .33, .10), .55))
bpy.context.view_layer.objects.active = coil
coil.select_set(True)
bpy.ops.object.convert(target="MESH")
save("wrap_post")

bpy.ops.mesh.primitive_cone_add(vertices=18, radius1=.68, radius2=.20, depth=.65,
                                location=(0, 0, .325))
bpy.context.object.data.materials.append(tin)
save("solder_joint")
