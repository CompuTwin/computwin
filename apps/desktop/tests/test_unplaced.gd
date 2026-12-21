extends SceneTree

func _initialize() -> void:
	var model := CompuTwinModel.new()
	var devices := [{"path":"left", "name":"left", "node_kind":"compute", "device_type":"server", "num_ports":1}, {"path":"right", "name":"right", "node_kind":"compute", "device_type":"server", "num_ports":1}]
	var inventory := {"racks":[], "devices":devices, "panels":[]}
	var layout := {"racks":[], "devices":[], "panels":[], "unplaced_devices":devices}
	var error := model.ingest(inventory, layout)
	if not error.is_empty():
		push_error("Unplaced native inventory must remain inspectable: " + error)
		quit(1)
		return
	assert(model.entities.size() == 2)
	assert(model.racks.is_empty())
	assert(model.positioned_counts.devices == 0)
	assert(model.unplaced_count == 2)
	assert(model.entities.left.unplaced)
	assert(model.entities.left.label.contains("unplaced"))
	assert(not model.entities.left.data.has("x"))
	assert(not model.entities.left.data.has("rack_id"))
	assert(model.errors.is_empty())
	var cable_data := {"connectors": [
		{"id": "cable/a", "parent": "left", "bind_port": "left/nic0", "position": null},
		{"id": "cable/b", "parent": "right", "bind_port": "right/nic0", "position": null}],
		"cables": [{"id": "cable", "connector_a": "cable/a", "connector_b": "cable/b", "length_m": 1.0}]}
	assert(model.ingest_cables(cable_data).is_empty())
	assert(model.cables_for_entity("left") == ["cable"])
	assert(model.cables_for_entity("right") == ["cable"])
	assert(model.ingest_cable_positions({"cables": [], "not_found": ["cable"]}).is_empty())
	assert(model.cable_by_id.has("cable"))
	assert(model.cable_positions.is_empty())
	assert(model.cable_missing_positions.has("cable"))
	assert(inventory == {"racks":[], "devices":devices, "panels":[]})
	var scene := CompuTwinScene.new()
	scene._ready()
	assert(scene._asset_for(model.entities.left) == "unplaced_diagram")
	scene.free()
	var bad_layout := layout.duplicate(true)
	bad_layout.unplaced_devices[0].rack_id = "invented-rack"
	assert(not model.ingest(inventory, bad_layout).is_empty())
	bad_layout = layout.duplicate(true)
	bad_layout.unplaced_devices[0].x = 0.0
	assert(not model.ingest(inventory, bad_layout).is_empty())
	assert(model.ingest(inventory, layout).is_empty())
	assert(model.unplaced_count == 2)
	var rack := {"id": "rack", "x": 10.0, "y": 0.0, "z": 0.0, "width": 0.6, "height": 2.0, "depth": 1.0, "position_kind": "diagram"}
	var diagram_layout := layout.duplicate(true)
	diagram_layout.racks = [rack]
	assert(model.ingest(inventory, diagram_layout).is_empty())
	assert(model.diagram_count == 1)
	assert(model.entities.rack.diagram)
	assert(model.entities.rack.label.contains("diagram placement"))
	assert(model.unplaced_count == 2)
	rack.position_kind = "model"
	assert(model.ingest(inventory, diagram_layout).is_empty())
	assert(model.diagram_count == 0)
	print("PASS explicit unplaced device inventory and display-only layout")
	quit(0)
