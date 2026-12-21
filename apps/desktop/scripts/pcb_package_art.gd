extends RefCounted

# Blender assets are authored in millimetres, with the long axis along local X.
const SHAPES := {
	"cmod": ["cmod", 70.0, 20.0],
	"sidecar": ["sidecar", 23.0, 18.0],
	"s3_bmc": ["sidecar", 23.0, 18.0],
	"pico2_bmc": ["pico", 51.0, 21.0],
	"axial_resistor": ["resistor", 7.62],
	"diode": ["diode", 7.62],
}
static var scenes: Dictionary = {}

static func create(part: Dictionary, scale_factor: float) -> Node3D:
	var spec: Array = SHAPES.get(part.get("kind", ""), [])
	if spec.is_empty():
		return null
	var name_key := str(spec[0])
	if not scenes.has(name_key):
		scenes[name_key] = load("res://assets/models/pcb/%s.glb" % name_key)
	var scene := scenes[name_key] as PackedScene
	if scene == null:
		return null
	var package := Node3D.new()
	var model := scene.instantiate() as Node3D
	package.add_child(model)
	if spec.size() == 2 and part.pins.size() == 2:
		var a: Dictionary = part.pins[0]
		var b: Dictionary = part.pins[1]
		var direction := Vector2(float(b.xMm) - float(a.xMm), float(b.yMm) - float(a.yMm))
		package.rotation.y = -direction.angle()
		model.scale = Vector3(direction.length() / float(spec[1]), 1.0, 1.0) * scale_factor
	else:
		var along_x := float(part.widthMm) > float(part.heightMm)
		var length_mm := maxf(float(part.widthMm), float(part.heightMm))
		var width_mm := minf(float(part.widthMm), float(part.heightMm))
		package.rotation.y = deg_to_rad(90.0 - float(part.get("rotation", 90 if along_x else 0)))
		model.scale = Vector3(length_mm / float(spec[1]), 1.0, width_mm / float(spec[2])) * scale_factor
	return package

# Two instanced annular pad fields register the protoboard holes on both faces.
static func hole_field(board: Dictionary, factor: float, thickness: float) -> Node3D:
	var field: Dictionary = board.get("holeField", {})
	var cols := int(field.get("columns", 0))
	var rows := int(field.get("rows", 0))
	if cols <= 0 or rows <= 0 or cols * rows > 1000000:
		return null
	var pitch := float(board.pitchMm) * factor
	var ring := ImmediateMesh.new()
	var metal := StandardMaterial3D.new()
	metal.albedo_color = Color("86a995")
	metal.cull_mode = BaseMaterial3D.CULL_DISABLED
	metal.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	ring.surface_begin(Mesh.PRIMITIVE_TRIANGLE_STRIP, metal)
	for i in range(13):
		var angle := float(i) * TAU / 12.0
		var ray := Vector3(cos(angle), 0, sin(angle)) * pitch
		ring.surface_add_vertex(ray * 0.31)
		ring.surface_add_vertex(ray * 0.18)
	ring.surface_end()
	var placement := MultiMesh.new()
	placement.transform_format = MultiMesh.TRANSFORM_3D
	placement.mesh = ring
	placement.instance_count = cols * rows
	for row in range(rows):
		for col in range(cols):
			var pos := Vector3(col - (cols - 1) * 0.5, 0, row - (rows - 1) * 0.5) * pitch
			placement.set_instance_transform(row * cols + col, Transform3D(Basis.IDENTITY, pos))
	var result := Node3D.new()
	for face in [-1, 1]:
		var pads := MultiMeshInstance3D.new()
		pads.multimesh = placement
		pads.position.y = face * (thickness * 0.5 + 0.0003)
		result.add_child(pads)
	return result

static func termination_field(board: Dictionary, factor: float, thickness: float) -> Node3D:
	var result := Node3D.new()
	var transforms := {"wrap": [], "solder": []}
	var basis := Basis(Vector3.RIGHT, PI) * Basis.from_scale(Vector3.ONE * factor)
	for part in board.parts:
		for pin in part.pins:
			var kind := str(pin.get("termination", "unused"))
			if not transforms.has(kind) or not pin.get("carrier", true):
				continue
			var x := (float(pin.xMm) - float(board.widthMm) * 0.5) * factor
			var z := (float(pin.yMm) - float(board.heightMm) * 0.5) * factor
			transforms[kind].append(Transform3D(basis, Vector3(x, -thickness * 0.5, z)))
	for kind in transforms:
		if transforms[kind].is_empty():
			continue
		var asset := "wrap_post" if kind == "wrap" else "solder_joint"
		var scene := load("res://assets/models/pcb/%s.glb" % asset) as PackedScene
		if scene == null:
			continue
		var root := scene.instantiate()
		var mesh_node := root as MeshInstance3D
		if mesh_node == null:
			var meshes := root.find_children("*", "MeshInstance3D", true, false)
			if not meshes.is_empty():
				mesh_node = meshes[0]
		if mesh_node != null:
			var placement := MultiMesh.new()
			placement.transform_format = MultiMesh.TRANSFORM_3D
			placement.mesh = mesh_node.mesh
			placement.instance_count = transforms[kind].size()
			for i in range(placement.instance_count):
				placement.set_instance_transform(i, transforms[kind][i])
			var instances := MultiMeshInstance3D.new()
			instances.multimesh = placement
			result.add_child(instances)
		root.free()
	return result
