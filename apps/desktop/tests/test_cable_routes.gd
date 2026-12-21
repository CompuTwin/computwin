extends SceneTree

var assertions := 0
var failures: Array[String] = []

func _initialize() -> void:
	_run.call_deferred()

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func response(points: Array, kind := "assigned_pathway") -> Dictionary:
	return {"cables": [{"cable_id": "cable/exact", "ax": 0, "ay": 1, "az": 0,
		"bx": 3, "by": 1, "bz": 5, "routing": {"kind": kind, "points": points,
		"pathway_segments": ["detour/exact"], "reason": "Route blocked by column" if kind == "unavailable" else ""}}], "not_found": []}

func selected_device_routes(app: Node) -> void:
	var source := {"racks": [{"id": "r", "x": 0, "y": 0, "z": 0, "width": 0.6, "height": 2, "depth": 1}],
		"devices": [
			{"path": "device.1", "name": "Same label", "rack_id": "r", "node_kind": "compute", "x": 0, "y": 1, "z": 0, "height_u": 1, "bounds": {"center": {"x": 0, "y": (1) + 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}},
				"ports": [{"path": "opaque/port A"}], "nvlink_ports": []},
			{"path": "device.10", "name": "Same label", "rack_id": "r", "node_kind": "compute", "x": 0, "y": 1.1, "z": 0, "height_u": 1, "bounds": {"center": {"x": 0, "y": (1.1) + 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}},
				"ports": [{"path": "opaque/port B"}]}], "panels": [],
		"transceivers": [{"id": "transceiver/opaque", "device_path": "device.1", "bind_port": "opaque/port A", "connector_lane_ports": ["lane/opaque"]}]}
	app.model.ingest(source, source)
	app.scene.show_model(app.model)
	var inventory := {"connectors": [
		{"id": "direct", "bind_port": "opaque/port A"},
		{"id": "xcvr", "parent": "transceiver/opaque"},
		{"id": "lane", "bind_port": "lane/opaque"},
		{"id": "neighbor", "bind_port": "opaque/port B"},
		{"id": "misleading", "bind_port": "device.1.not-an-authored-port"},
		{"id": "conflict", "parent": "device.10", "bind_port": "opaque/port A"}], "cables": []}
	for connector in inventory.connectors:
		var id: String = connector.id
		inventory.cables.append({"id": id, "connector_a": "remote" if id == "xcvr" else id,
			"connector_b": "xcvr" if id == "xcvr" else "direct" if id == "lane" else "remote"})
	app.model.ingest_cables(inventory)
	for index in inventory.cables.size():
		var id: String = inventory.cables[index].id
		var document := response([[0, 1, 0], [0, 3, 0], [3, 3, 0], [3, 3, 5], [3, 1, 5]])
		document.cables[0].cable_id = id
		app.model.ingest_cable_positions(document)
	app.cable_loaded = true
	app.display_cables = false
	app._select_entity("device.1")
	await process_frame
	check(app.scene.displayed_cables == 3, "Selecting a device shows its direct, transceiver and breakout-lane cables with all runs off")
	check(app.scene.cable_geometry.get_child_count() == 1, "Only the selected device's runs are drawn")
	app.display_cables = true
	app.displayed_cable_ids.assign(["neighbor", "misleading", "conflict"])
	app._select_entity("device.1")
	await process_frame
	check(app.scene.displayed_cables == 6, "Selected device runs are included even outside the background display list")
	check(app.scene.cable_geometry.get_child_count() == 2, "Selected device cables and background cables use distinct materials")
	if app.scene.cable_geometry.get_child_count() == 2:
		var background: Material = app.scene.cable_geometry.get_child(0).mesh.surface_get_material(0)
		var highlight: Material = app.scene.cable_geometry.get_child(1).mesh.surface_get_material(0)
		check(background.albedo_color.a < 0.2 and highlight.albedo_color.r > 0.9, "Background dims while selected runs remain bright amber")
	app.display_cables = false
	app._select_entity("device.10")
	await process_frame
	check(app.scene.displayed_cables == 1, "Similar names and prefixes do not leak another device's cables or conflicting ownership")
	app._clear_selection()
	check(app.scene.displayed_cables == 0, "Clearing selection hides selection-only cable runs")
	app.model.ingest_cable_positions({"cables": [], "not_found": ["neighbor"]})
	# Cache an explicit unavailable route so selection cannot synthesize geometry.
	var unavailable := response([], "unavailable")
	unavailable.cables[0].cable_id = "neighbor"
	app.model.ingest_cable_positions(unavailable)
	app._select_entity("device.10")
	await process_frame
	check(app.scene.displayed_cables == 0, "A connected device with unavailable routing does not draw a fabricated run")
	check(app.selection_cable_label.text.contains("1 unavailable"), "Inspector reports the missing connected route")
	app._clear_selection()
	source.devices[1].ports.append({"path": "opaque/port A"})
	app.model.fabric = source
	app.model.ingest_cables(inventory)
	check(not app.model.cables_for_entity("device.1").has("direct"), "Ambiguous authored port ownership is not attributed to either device")

func _run() -> void:
	var app = load("res://main.tscn").instantiate()
	root.add_child(app)
	await process_frame
	var rows := [{"id": "rack/exact", "x": 0, "y": 0, "z": 0, "width": 0.6, "height": 2, "depth": 1}]
	app.model.ingest({}, {"racks": rows, "devices": [], "panels": []})
	app.scene.show_model(app.model)
	app.fabric_loaded = true
	app.model.ingest_cables({"cables": [{"id": "cable/exact", "length_m": 18, "strand_count": 2}]})
	app.cable_loaded = true
	var points := [[0, 1, 0], [0, 3, 0], [-4, 3, 0], [-4, 3, 5], [3, 3, 5], [3, 1, 5]]
	check(app.model.ingest_cable_positions(response(points)).is_empty(), "engine route document loads")
	var route: Dictionary = app.model.cable_positions["cable/exact"]
	check(route.get("points", []).size() == 6, "all engine bends are retained")
	if route.get("points", []).size() == 6:
		for index in points.size():
			check(route.points[index].is_equal_approx(Vector3(points[index][0], points[index][1], points[index][2])), "engine point %d is unchanged" % index)
	app._select_cable("cable/exact")
	check(app.scene.displayed_cables == 1, "selected route is one cable, not five cables")
	var box := AABB(Vector3(-4, 1, 0), Vector3(7, 2, 5))
	check(app.scene.cable_geometry.get_child_count() == 1, "selected run is drawn")
	if app.scene.cable_geometry.get_child_count() == 1:
		var mesh: Mesh = app.scene.cable_geometry.get_child(0).mesh
		check(mesh.get_aabb().is_equal_approx(box), "rendered geometry includes the detour and overhead bends")
	app._focus_selection()
	check(app.camera.goal_pivot.is_equal_approx(box.get_center()), "focus includes the entire run rather than only its endpoints")
	check(app.inspector_text.text.contains("Assigned pathway") and app.inspector_text.text.contains("detour/exact"), "inspector names the engine route source and exact segments")
	check(not app.inspector_text.text.contains("do not represent routed"), "route inspector no longer claims endpoint-only geometry")

	app.model.ingest_cable_positions(response(points, "layout_guidance"))
	app._select_cable("cable/exact")
	check(app.inspector_text.text.contains("Layout guidance"), "derived rack/row guidance is visibly distinguished from assigned pathways")
	app.model.ingest_cable_positions(response([], "unavailable"))
	app._select_cable("cable/exact")
	check(app.scene.displayed_cables == 0 and app.scene.cable_geometry.get_child_count() == 0, "unavailable routing does not render an endpoint diagonal or a stale route")
	check(app.inspector_text.text.contains("Route blocked by column"), "unavailable route preserves the engine reason")

	for invalid in [
		[[0, 1, 0], [INF, 3, 0], [3, 1, 5]],
		[[0, 1, 0], ["wrong", 3, 0], [3, 1, 5]],
		[[0, 1, 0], [0, 3], [3, 1, 5]],
		[[9, 1, 0], [0, 3, 0], [3, 1, 5]],
		[[0, 1, 0]],
	]:
		app.model.ingest_cable_positions(response(invalid))
		app._select_cable("cable/exact")
		check(app.scene.displayed_cables == 0, "invalid route geometry fails closed")
		check(app.inspector_text.text.contains("Routing unavailable"), "invalid route geometry is reported")
	var old_api := response(points)
	old_api.cables[0].erase("routing")
	app.model.ingest_cable_positions(old_api)
	app._select_cable("cable/exact")
	check(app.scene.displayed_cables == 0, "an older endpoint-only API cannot fabricate a route")
	check(app.inspector_text.text.contains("Routing unavailable"), "an older API reports missing routing")
	await selected_device_routes(app)
	app.queue_free()
	await process_frame
	if failures.is_empty():
		print("COMPUTWIN_DESKTOP_CABLE_ROUTES_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d cable route assertions failed" % [failures.size(), assertions])
		quit(1)
