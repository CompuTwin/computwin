class_name CompuTwinScene
extends Node3D

var model: CompuTwinModel
var visible_ids: Array[String] = []
var geometry := Node3D.new()
var cable_geometry := Node3D.new()
var selection := Node3D.new()
var path_marks := Node3D.new()
var path_dimmed := false
var asset_cache: Dictionary = {}
var material_cache: Dictionary = {}
var generation := 0
var rendered_models := 0
var rendered_fallbacks := 0
var displayed_cables := 0

func _ready() -> void:
	add_child(geometry)
	add_child(cable_geometry)
	add_child(selection)
	add_child(path_marks)

func show_model(next_model: CompuTwinModel, hall: String = "*", rack: String = "") -> void:
	generation += 1
	model = next_model
	for child in selection.get_children():
		child.free()
	clear_path()
	visible_ids = model.filtered_ids("", hall, rack)
	for child in geometry.get_children():
		child.free()
	for child in cable_geometry.get_children():
		child.free()
	var groups: Dictionary = {}
	for id in visible_ids:
		var entry: Dictionary = model.entities[id]
		var asset := _asset_for(entry)
		if not groups.has(asset):
			groups[asset] = []
		groups[asset].append(entry)
	rendered_models = 0
	rendered_fallbacks = 0
	for asset in groups:
		_build_group(asset, groups[asset])
	_build_hardware_surfaces()
	_build_floor()

func _asset_for(entry: Dictionary) -> String:
	if entry.get("unplaced", false): return "unplaced_diagram"
	var family := str(entry.get("hardware_profile", ""))
	if entry.kind == "rack":
		return "rack_" + family + "_nvl72" if CompuTwinHardware.LABELS.has(family) else "rack_cabinet"
	if entry.kind == "panel":
		return "panel"
	if entry.kind == "rack_equipment":
		return "passive_envelope"
	var kind := str(entry.data.get("node_kind", "")).to_lower()
	if kind in ["nv_switch", "nvswitch"]:
		return family + "_nvlink_tray" if CompuTwinHardware.LABELS.has(family) else "switch_1u"
	if kind == "switch":
		return "switch_1u"
	if kind == "compute" and CompuTwinHardware.LABELS.has(family):
		return family + "_compute_tray"
	return "gpu_server_4u" if float(entry.data.height_u) >= 4 else "server_2u"

func _load_asset(name: String) -> Dictionary:
	if asset_cache.has(name):
		return asset_cache[name]
	var path := "res://assets/models/%s.glb" % name
	if not ResourceLoader.exists(path):
		asset_cache[name] = {}
		return {}
	var packed := load(path) as PackedScene
	if packed == null:
		return {}
	var root := packed.instantiate() as Node3D
	var parts: Array = []
	_collect_parts(root, Transform3D.IDENTITY, parts)
	root.free()
	if parts.is_empty():
		return {}
	var bounds: AABB = parts[0].transform * parts[0].mesh.get_aabb()
	for part in parts:
		bounds = bounds.merge(part.transform * part.mesh.get_aabb())
	var asset := {"parts": parts, "bounds": bounds}
	asset_cache[name] = asset
	return asset

func _collect_parts(node: Node, parent_transform: Transform3D, parts: Array) -> void:
	# Populated reference assemblies are for Blender review. Live equipment and
	# ports always come from the fabric, never from decorative rack geometry.
	if str(node.name).begins_with("illustrative_ports") or str(node.name) == "reference_population":
		return
	var transform := parent_transform
	if node is Node3D:
		transform *= node.transform
	if node is MeshInstance3D and node.mesh != null:
		parts.append({"mesh": node.mesh, "transform": transform, "material": node.material_override, "name": str(node.name)})
	for child in node.get_children():
		_collect_parts(child, transform, parts)

func _build_group(name: String, entries: Array) -> void:
	var asset := _load_asset(name)
	if not asset.is_empty():
		for part in asset.parts:
			var transforms: Array[Transform3D] = []
			for entry in entries:
				var box: AABB = entry.box
				var authored: AABB = asset.bounds
				var scale := box.size / authored.size
				var normalized := Transform3D(Basis.from_scale(scale), box.position - authored.position * scale)
				transforms.append(normalized * part.transform)
			_add_multimesh(geometry, part.mesh, transforms, part.material)
		rendered_models += entries.size()
		return
	var box_mesh := BoxMesh.new()
	box_mesh.size = Vector3.ONE
	var transforms: Array[Transform3D] = []
	var color := Color("426c78") if name == "switch_1u" else Color("303b47")
	for entry in entries:
		var box: AABB = entry.box
		if str(entry.kind) == "rack":
			for x in [-1.0, 1.0]:
				for z in [-1.0, 1.0]:
					var center := box.get_center() + Vector3(x * (box.size.x / 2 - 0.015), 0, z * (box.size.z / 2 - 0.015))
					transforms.append(Transform3D(Basis.from_scale(Vector3(0.03, box.size.y, 0.03)), center))
			for y in [0.015, box.size.y - 0.015]:
				transforms.append(Transform3D(Basis.from_scale(Vector3(box.size.x, 0.03, box.size.z)), Vector3(box.get_center().x, box.position.y + y, box.get_center().z)))
		else:
			transforms.append(Transform3D(Basis.from_scale(box.size), box.get_center()))
	_add_multimesh(geometry, box_mesh, transforms, _material(color, 0.62, 0.3))
	if name not in ["panel", "unplaced_diagram"]:
		rendered_fallbacks += entries.size()

func _add_multimesh(parent: Node3D, mesh: Mesh, transforms: Array[Transform3D], material: Material = null) -> void:
	if transforms.is_empty():
		return
	var multi := MultiMesh.new()
	multi.transform_format = MultiMesh.TRANSFORM_3D
	multi.mesh = mesh
	multi.instance_count = transforms.size()
	for index in transforms.size():
		multi.set_instance_transform(index, transforms[index])
	var instance := MultiMeshInstance3D.new()
	instance.multimesh = multi
	instance.material_override = material
	parent.add_child(instance)

func _build_hardware_surfaces() -> void:
	var groups: Dictionary = {}
	for id in visible_ids:
		var entry: Dictionary = model.entities[id]
		for surface in entry.get("surfaces", []):
			var kind := str(surface.get("kind", ""))
			if kind not in ["port", "transceiver", "connector"]: continue
			if not groups.has(kind): groups[kind] = [] as Array[Transform3D]
			groups[kind].append(hardware_surface_transform(surface))
	for kind in groups:
		var mesh := BoxMesh.new()
		mesh.size = Vector3.ONE
		var color := Color("7896a5") if kind == "port" else (Color("444f55") if kind == "transceiver" else Color("082932"))
		_add_multimesh(geometry, mesh, groups[kind], _material(color, 0.2, 0.7))
		geometry.get_child(-1).name = "Hardware_" + kind

static func hardware_surface_transform(surface: Dictionary) -> Transform3D:
	# The engine owns every position and dimension, including connector nesting.
	var box := CompuTwinModel.geometry_box(surface.bounds)
	return Transform3D(Basis.from_scale(box.size), box.get_center())

func _build_floor() -> void:
	var box := visible_bounds()
	var plane := PlaneMesh.new()
	plane.size = Vector2(maxf(12, box.size.x + 10), maxf(12, box.size.z + 10))
	var floor_instance := MeshInstance3D.new()
	floor_instance.mesh = plane
	floor_instance.position = Vector3(box.get_center().x, minf(0, box.position.y) - 0.02, box.get_center().z)
	var material := ShaderMaterial.new()
	material.shader = load("res://shaders/floor.gdshader")
	floor_instance.material_override = material
	geometry.add_child(floor_instance)

func visible_bounds() -> AABB:
	if visible_ids.is_empty():
		return model.bounds
	var box: AABB = model.entities[visible_ids[0]].box
	for id in visible_ids:
		box = box.merge(model.entities[id].box)
	return box

func highlight(id: String) -> void:
	for child in selection.get_children():
		child.free()
	if model == null or not model.entities.has(id):
		return
	var box: AABB = model.entities[id].box
	box = box.grow(0.012)
	var corners: Array[Vector3] = []
	for i in 8:
		corners.append(box.position + Vector3(box.size.x if i & 1 else 0, box.size.y if i & 2 else 0, box.size.z if i & 4 else 0))
	var mesh := ImmediateMesh.new()
	mesh.surface_begin(Mesh.PRIMITIVE_LINES, _material(Color("8ff5ec"), 0, 1, true))
	for i in 8:
		for bit in [1, 2, 4]:
			if not i & bit:
				mesh.surface_add_vertex(corners[i])
				mesh.surface_add_vertex(corners[i | bit])
	mesh.surface_end()
	var instance := MeshInstance3D.new()
	instance.mesh = mesh
	instance.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	selection.add_child(instance)

## Mark the entities a path touches and the failed units, and dim everything else the way "All
## cable runs" dims the other runs. An empty path and no failures restores the scene.
func show_path(on_path: Array[String], failed: Array[String]) -> void:
	for child in path_marks.get_children():
		child.free()
	_dim_geometry(not on_path.is_empty())
	for id in on_path:
		_add_box(id, Color("7dffb2"), 0.02)
	for id in failed:
		_add_box(id, Color("ff6b6b"), 0.03)

func clear_path() -> void:
	for child in path_marks.get_children():
		child.free()
	_dim_geometry(false)

func _dim_geometry(dim: bool) -> void:
	path_dimmed = dim
	for child in geometry.get_children():
		if child is MultiMeshInstance3D:
			child.transparency = 0.72 if dim else 0.0

func _add_box(id: String, color: Color, grow: float) -> void:
	if model == null or not model.entities.has(id):
		return
	var box: AABB = model.entities[id].box.grow(grow)
	var corners: Array[Vector3] = []
	for i in 8:
		corners.append(box.position + Vector3(box.size.x if i & 1 else 0, box.size.y if i & 2 else 0, box.size.z if i & 4 else 0))
	var mesh := ImmediateMesh.new()
	var material := _material(color, 0, 1, true)
	material.no_depth_test = true
	mesh.surface_begin(Mesh.PRIMITIVE_LINES, material)
	for i in 8:
		for bit in [1, 2, 4]:
			if not i & bit:
				mesh.surface_add_vertex(corners[i])
				mesh.surface_add_vertex(corners[i | bit])
	mesh.surface_end()
	var instance := MeshInstance3D.new()
	instance.mesh = mesh
	instance.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	path_marks.add_child(instance)

func show_cables(ids: Array[String], selected: String = "", highlighted: Array[String] = [], failed: Array[String] = []) -> void:
	for child in cable_geometry.get_children():
		child.free()
	var lines := ImmediateMesh.new()
	var selected_lines := ImmediateMesh.new()
	var line_count := 0
	var selection_count := 0
	var highlighted_ids: Dictionary = {}
	for id in highlighted: highlighted_ids[id] = true
	if not selected.is_empty(): highlighted_ids[selected] = true
	var failed_ids: Dictionary = {}
	for id in failed: failed_ids[id] = true
	var opacity := 0.12 if not highlighted_ids.is_empty() or not failed_ids.is_empty() else 0.48
	lines.surface_begin(Mesh.PRIMITIVE_LINES, _material(Color(0.3, 0.7, 0.74, opacity), 0, 1, true))
	var highlight_material := _material(Color("ffce78"), 0, 1, true)
	highlight_material.no_depth_test = true
	highlight_material.render_priority = 1
	selected_lines.surface_begin(Mesh.PRIMITIVE_LINES, highlight_material)
	var failed_material := _material(Color("ff6b6b"), 0, 1, true)
	failed_material.no_depth_test = true
	failed_material.render_priority = 2
	var failed_lines := ImmediateMesh.new()
	failed_lines.surface_begin(Mesh.PRIMITIVE_LINES, failed_material)
	var failed_count := 0
	for id in ids:
		if not model.cable_positions.has(id):
			continue
		var points: PackedVector3Array = model.cable_positions[id].get("points", PackedVector3Array())
		if points.size() < 2:
			continue
		var is_failed := failed_ids.has(id)
		var is_highlighted := highlighted_ids.has(id) and not is_failed
		var mesh := failed_lines if is_failed else (selected_lines if is_highlighted else lines)
		for index in range(1, points.size()):
			mesh.surface_add_vertex(points[index - 1])
			mesh.surface_add_vertex(points[index])
		if is_failed:
			failed_count += 1
		elif is_highlighted:
			selection_count += 1
		else:
			line_count += 1
	# Godot does not accept an empty ImmediateMesh surface.
	if line_count:
		lines.surface_end()
		_add_lines(lines)
	if selection_count:
		selected_lines.surface_end()
		_add_lines(selected_lines)
	if failed_count:
		failed_lines.surface_end()
		_add_lines(failed_lines)
	displayed_cables = line_count + selection_count + failed_count

func _add_lines(mesh: ImmediateMesh) -> void:
	var instance := MeshInstance3D.new()
	instance.mesh = mesh
	instance.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	cable_geometry.add_child(instance)

func _material(color: Color, metallic: float = 0, roughness: float = 0.8, unshaded: bool = false) -> StandardMaterial3D:
	var key := "%s/%s/%s/%s" % [color, metallic, roughness, unshaded]
	if material_cache.has(key):
		return material_cache[key]
	var material := StandardMaterial3D.new()
	material.albedo_color = color
	material.metallic = metallic
	material.roughness = roughness
	if unshaded:
		material.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	if color.a < 1:
		material.transparency = BaseMaterial3D.TRANSPARENCY_ALPHA
	material_cache[key] = material
	return material
