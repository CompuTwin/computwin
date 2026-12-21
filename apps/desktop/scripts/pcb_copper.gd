extends RefCounted

# Inspect a single copper layer from either face. Coordinates are board-local mm.
static func build(board: Dictionary, layer: int, mm: float, y: float) -> MeshInstance3D:
	var mesh := ImmediateMesh.new()
	var ox := float(board.widthMm) / 2.0
	var oz := float(board.heightMm) / 2.0
	var vertices := PackedVector3Array()
	var colors := PackedColorArray()
	for t in board.copper.tracks:
		if int(t[5]) != layer: continue
		var a := Vector3(float(t[0])-ox, 0, float(t[1])-oz) * mm
		var b := Vector3(float(t[2])-ox, 0, float(t[3])-oz) * mm
		var edge := (b-a).normalized().cross(Vector3.UP) * float(t[4]) * mm * 0.5
		for pt in [a-edge, b-edge, b+edge, a-edge, b+edge, a+edge]:
			vertices.append(pt)
			colors.append(Color("e4a259"))
	for via in board.copper.vias:
		var pt := Vector3(float(via[0])-ox, 0, float(via[1])-oz) * mm
		for n in range(8):
			var r := float(via[2]) * mm * 0.5
			var a := Vector3(cos(n*TAU/8), 0, sin(n*TAU/8)) * r
			var b := Vector3(cos((n+1)*TAU/8), 0, sin((n+1)*TAU/8)) * r
			for v in [pt, pt+a, pt+b]:
				vertices.append(v)
				colors.append(Color("b8c7b7"))
	var mat := StandardMaterial3D.new()
	mat.vertex_color_use_as_albedo = true
	mat.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	mat.cull_mode = BaseMaterial3D.CULL_DISABLED
	if not vertices.is_empty():
		mesh.surface_begin(Mesh.PRIMITIVE_TRIANGLES, mat)
		for i in vertices.size():
			mesh.surface_set_color(colors[i])
			mesh.surface_add_vertex(vertices[i])
		mesh.surface_end()
	var lines := PackedVector3Array()
	for zone in board.copper.zones:
		if int(zone.layer) != layer: continue
		for i in zone.pts.size():
			for pt in [zone.pts[i], zone.pts[(i+1)%zone.pts.size()]]:
				lines.append(Vector3(float(pt[0])-ox, 0, float(pt[1])-oz)*mm)
	if not lines.is_empty():
		mesh.surface_begin(Mesh.PRIMITIVE_LINES, mat)
		mesh.surface_set_color(Color("8fb8b0"))
		for v in lines: mesh.surface_add_vertex(v)
		mesh.surface_end()
	var result := MeshInstance3D.new()
	result.mesh = mesh
	result.position.y = y
	return result
