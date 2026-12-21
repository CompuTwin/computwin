extends SceneTree

var failures: Array[String] = []
func check(ok: bool, message: String) -> void:
	if not ok:
		failures.append(message)
		push_error(message)

func _initialize() -> void:
	_run.call_deferred()

func _run() -> void:
	var rack := {"id": "rack/opaque", "x": 3, "y": 2, "z": 5, "width": 0.6, "height": 2, "depth": 1}
	var equipment: Array = []
	for role in ["cooling", "power"]:
		var height := 2 if role == "cooling" else 1
		var start := 9 if role == "cooling" else 8
		var y := 2.0 + (start - 1) * 0.044
		equipment.append({"path": "opaque/" + role, "name": role, "node_kind": "rack_equipment", "role": role,
			"rack_id": "rack/opaque", "start_u": start, "height_u": height, "x": 3, "y": y, "z": 5,
			"position_kind": "diagram", "surfaces": [], "bounds": {"center": {"x": 3, "y": y + height * 0.022, "z": 5}, "size": {"x": 0.4826, "y": height * 0.044, "z": 0.375}}})
	var layout := {"racks": [rack], "devices": [], "panels": [], "rack_equipment": equipment}
	var model := CompuTwinModel.new()
	check(model.ingest({}, layout).is_empty(), "Passive layout loads")
	check(model.inventory_counts.rack_equipment == 2 and model.inventory_counts.devices == 0, "Passive inventory remains separate")
	check(model.positioned_counts.rack_equipment == 2, "Both envelopes are positioned")
	var scene := CompuTwinScene.new()
	root.add_child(scene)
	for role in ["cooling", "power"]:
		var id: String = "opaque/" + role
		check(model.entities.has(id), "Exact passive identity retained")
		if not model.entities.has(id): continue
		var entry: Dictionary = model.entities[id]
		check(entry.kind == "rack_equipment" and entry.data.role == role, "Typed purpose retained")
		check(entry.surfaces.is_empty() and entry.hardware_profile.is_empty(), "No inferred active hardware")
		check(scene._asset_for(entry) == "passive_envelope", "Passive equipment never selects a server asset")
	scene.show_model(model)
	check(scene.geometry.get_node_or_null("Hardware_port") == null, "No fabricated network surfaces")
	scene.free()
	layout.rack_equipment[0].role = "compute"
	model.ingest({}, layout)
	check(not model.entities.has("opaque/cooling"), "Unsupported purpose is rejected")
	if failures.is_empty():
		print("COMPUTWIN_PASSIVE_EQUIPMENT_TEST_PASS")
		quit(0)
	else: quit(1)
