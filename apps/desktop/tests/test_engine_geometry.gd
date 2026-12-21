extends SceneTree

var failures: Array[String] = []
func check(ok: bool, message: String) -> void:
	if not ok:
		failures.append(message)
		push_error(message)

func _initialize() -> void:
	_run.call_deferred()

func _run() -> void:
	var model := CompuTwinModel.new()
	var bounds := {"center": {"x": 1.1, "y": 2.2, "z": 3.3}, "size": {"x": 0.4, "y": 0.1, "z": 0.7}}
	var socket := {"kind": "connector", "parent_id": "optic/opaque", "index": 1, "connector_type": "Mpo8",
		"bounds": {"center": {"x": 1.234, "y": 2.219, "z": 3.651}, "size": {"x": 0.011, "y": 0.008, "z": 0.004}}}
	var layout := {"racks": [], "panels": [], "devices": [{"path": "switch/opaque", "node_kind": "switch", "name": "Test",
		"x": 1, "y": 2, "z": 3, "height_u": 2, "bounds": bounds, "surfaces": [socket]}]}
	check(model.ingest({}, layout).is_empty(), "Engine geometry loads")
	var box: AABB = model.entities["switch/opaque"].box
	check(box.get_center().is_equal_approx(Vector3(1.1, 2.2, 3.3)) and box.size.is_equal_approx(Vector3(0.4, 0.1, 0.7)), "Chassis copies exact engine bounds without a U or depth heuristic")
	var scene := CompuTwinScene.new()
	root.add_child(scene)
	scene.show_model(model)
	check(scene.geometry.get_node_or_null("Hardware_connector") != null, "Engine-supplied connector surface renders")
	var transform := CompuTwinScene.hardware_surface_transform(socket)
	check(transform.origin.is_equal_approx(Vector3(1.234, 2.219, 3.651)), "Connector position is passed through without recentering")
	check(transform.basis.get_scale().is_equal_approx(Vector3(0.011, 0.008, 0.004)), "Connector dimensions are passed through")
	scene.free()
	layout.devices[0].erase("bounds")
	model.ingest({}, layout)
	check(not model.entities.has("switch/opaque") and model.errors.size() == 1, "Missing engine geometry remains unavailable")
	if failures.is_empty():
		print("COMPUTWIN_ENGINE_GEOMETRY_TEST_PASS")
		quit(0)
	else: quit(1)
