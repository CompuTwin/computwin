extends SceneTree

var failures: Array[String] = []
var assertions := 0

func _initialize() -> void:
	_run.call_deferred()

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func fixture() -> Dictionary:
	return {
		"racks": [
			{"id": "rack/opaque.1", "hall_id": "hall/arbitrary.7", "row": "row.3", "x": 10, "y": 1, "z": -4, "width": 0.6, "height": 2.3, "depth": 1.0},
			{"id": "other", "hall_id": "second", "x": 11, "y": 1, "z": -4, "width": 0.6, "height": 2, "depth": 1.0}],
		"devices": [{"path": "device/with spaces & punctuation", "name": "Compute one", "node_kind": "compute", "device_type": "server", "tier": null, "rack_id": "rack/opaque.1", "x": 10, "y": 1.4, "z": -4, "height_u": 4, "bounds": {"center": {"x": 10, "y": (1.4) + 0.088, "z": -4}, "size": {"x": 0.4826, "y": 0.176, "z": 0.75}}, "num_ports": 2}],
		"panels": [{"id": "panel:one", "rack_id": "rack/opaque.1", "x": 10, "y": 2, "z": -4, "height_u": 2, "bounds": {"center": {"x": 10, "y": (2) + 0.044, "z": -4}, "size": {"x": 0.4826, "y": 0.088, "z": 0.08}}, "positions": 24}]}

func _run() -> void:
	var model := CompuTwinModel.new()
	check(model.ingest({"cable_count": 7}, fixture()).is_empty(), "valid engine layout accepted")
	check(model.entities.size() == 4, "all positioned entities preserved")
	check(model.entities.has("device/with spaces & punctuation"), "opaque device identity remains exact")
	var box: AABB = model.entities["device/with spaces & punctuation"].box
	check(is_equal_approx(box.size.y, 4 * 0.044), "device height uses backend U units")
	check(is_equal_approx(box.position.y, 1.4), "bottom placement retains engine Y")
	check(is_equal_approx(box.get_center().x, 10) and is_equal_approx(box.get_center().z, -4), "horizontal center preserves engine coordinates")
	check(is_equal_approx(model.entities["panel:one"].box.size.y, 0.088), "panel height is not assumed one U")
	check(is_equal_approx(model.racks["rack/opaque.1"].box.size.y, 2.3), "extended rack height preserved")
	check(model.filtered_ids("", "hall/arbitrary.7").size() == 3, "hall filtering uses exact metadata")
	check(model.filtered_ids("COMPUTE").size() == 1, "search case folds label")
	check(model.filtered_ids("", "*", "rack/opaque.1").size() == 3, "rack filtering includes its contents")
	check(model.pick(Vector3(10, 1.45, 0), Vector3(0, 0, -1), model.ordered_ids) == "device/with spaces & punctuation", "device selected inside rack bounding volume")
	check(model.pick(Vector3(10, 2.04, 0), Vector3(0, 0, -1), model.ordered_ids) == "panel:one", "panel selected precisely")
	check(model.pick(Vector3(10, 3, 0), Vector3(0, 0, -1), model.ordered_ids) == "rack/opaque.1", "empty rack area selects cabinet")
	check(model.pick(Vector3(50, 50, 0), Vector3(0, 0, -1), model.ordered_ids).is_empty(), "empty space selects nothing")
	check(model.pick(Vector3(10, 1.45, 0), Vector3(0, 0, -1), model.filtered_ids("", "second")).is_empty(), "hidden objects cannot be selected")
	var invalid := fixture()
	invalid.devices.append({"path": "missing-position", "height_u": 1})
	invalid.devices.append({"path": "nan-height", "x": 0, "y": 0, "z": 0, "height_u": NAN})
	invalid.devices.append({"path": "text-position", "x": "not a coordinate", "y": 0, "z": 0, "height_u": 1, "bounds": {"center": {"x": "not a coordinate", "y": (0) + 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}}})
	var invalid_model := CompuTwinModel.new()
	check(invalid_model.ingest({}, invalid).is_empty(), "valid entities survive malformed neighbor")
	check(not invalid_model.entities.has("missing-position") and invalid_model.errors.size() == 3, "missing coordinates omitted with explicit warning")
	var partial := CompuTwinModel.new()
	partial.ingest({"racks": fixture().racks, "devices": fixture().devices + [{"path": "engine-skipped-device"}], "panels": fixture().panels}, fixture())
	check(partial.inventory_counts.devices == 2 and partial.positioned_counts.devices == 1, "inventory count remains distinct from positioned subset")
	check(partial.errors.size() == 1 and partial.errors[0].contains("engine-skipped-device"), "backend-omitted geometry is reported by exact inventory identity")
	check(not CompuTwinModel.new().ingest({}, {}).is_empty(), "malformed layout fails explicitly")
	check(not CompuTwinModel.new().ingest({}, {"racks": [], "devices": [], "panels": []}).is_empty(), "empty layout not falsely declared ready")
	check(model.ingest_cables({"connectors": [{"id": "opaque-hash", "bind_port": "rack/leaf.p3", "parent": "rack/leaf.xcvr3"}], "cables": [{"id": "cable/42", "length_m": 3, "connector_a": "opaque-hash"}]}).is_empty(), "real cable metadata accepted")
	check(model.cable_search_text(model.cable_by_id["cable/42"]).contains("rack/leaf.p3"), "cable search resolves opaque connector to exact bound port")
	check(CompuTwinDetail.cable(model.cable_by_id["cable/42"], model.connector_by_id).contains("rack/leaf.p3"), "cable inspector shows authoritative endpoint binding")
	check(model.ingest_cable_positions({"cables": [{"cable_id": "cable/42", "ax": 1, "ay": 2, "az": 3, "bx": 4, "by": 5, "bz": 6,
		"routing": {"kind": "assigned_pathway", "pathway_segments": ["exact/segment"], "points": [[1, 2, 3], [1, 5, 3], [4, 5, 3], [4, 5, 6]]}}], "not_found": []}).is_empty(), "exact endpoint response accepted")
	check(model.cable_positions["cable/42"].a == Vector3(1, 2, 3), "cable endpoint A is engine coordinate")
	check(model.cable_positions["cable/42"].b == Vector3(4, 5, 6), "cable endpoint B is engine coordinate")
	check(model.ingest_cable_positions({"cables": [], "not_found": ["missing"]}).is_empty() and not model.cable_positions.has("missing"), "missing cable endpoints never synthesized")
	check(not CompuTwinAPI.decode_response(HTTPRequest.RESULT_SUCCESS, 200, "[]").ok, "wrong JSON root type rejected before state ingestion")
	check(CompuTwinAPI.decode_response(HTTPRequest.RESULT_SUCCESS, 200, "{}").ok, "valid API JSON accepted")
	check(not CompuTwinAPI.decode_response(HTTPRequest.RESULT_SUCCESS, 200, "<html>broken</html>").ok, "invalid API JSON rejected")
	check(not CompuTwinAPI.decode_response(HTTPRequest.RESULT_SUCCESS, 503, "").ok, "unavailable analysis is not successful zero impact")
	check(CompuTwinAPI.decode_response(HTTPRequest.RESULT_SUCCESS, 500, '{"error":"graph build failed"}').error == "graph build failed", "engine error preserved")
	check(not CompuTwinAPI.decode_response(HTTPRequest.RESULT_CANT_CONNECT, 0, "").ok, "network errors remain failures")
	check(CompuTwinDetail.cable({"id": "x", "strand_count": 2, "length_m": 1}).contains("2\n"), "discrete cable count has no decimal suffix")
	check(CompuTwinDetail.detail({"path": "s", "ports": []}).contains("no exact catalog geometry"), "missing faceplate remains visibly unavailable")
	check(CompuTwinDetail.logical({"connections": [{"physical_path": [{"cable_id": "opaque/cable"}]}]}).contains("[url=cable:opaque%2Fcable]"), "logical path links exact physical cable identity")
	check(not CompuTwinAPI.document_error("logical", {}).is_empty(), "empty logical document is not a successful topology")
	check(not CompuTwinAPI.document_error("drift", {}).is_empty(), "empty drift document is not an absent observation report")
	check(CompuTwinAPI.document_error("drift", {"available": false, "diffs": []}).is_empty(), "explicit unavailable drift is valid")
	check(not CompuTwinAPI.document_error("failure", {}).is_empty(), "empty failure response is not zero impact")
	var scene := CompuTwinScene.new()
	root.add_child(scene)
	scene.show_model(model)
	check(scene.visible_ids.size() == 4, "scene renders every valid inventory entity")
	check(scene.rendered_models == 3 and scene.rendered_fallbacks == 0, "imported rack/server hardware used; panel intentionally procedural")
	scene.show_model(model, "second")
	check(scene.visible_ids == ["other"], "scene scope matches model scope")
	scene.show_cables(["cable/42"])
	check(scene.displayed_cables == 1, "exact cable geometry produces one guide")
	scene.show_cables([])
	check(scene.displayed_cables == 0, "hiding guides removes geometry")
	var camera := CompuTwinCamera.new()
	root.add_child(camera)
	camera.frame(box, true)
	check(camera.pivot.is_equal_approx(box.get_center()), "focus centers selected geometry")
	check(camera.distance > box.size.length(), "focus frames object without intersecting it")
	camera.set_view("top")
	check(camera.goal_pitch > 1.5, "top view is overhead")
	camera.set_view("front")
	check(camera.goal_pitch < 0.1 and camera.goal_yaw == 0, "front view faces positive Z front")
	camera.free()
	scene.free()
	await _test_panel_faces()
	if failures.is_empty():
		print("COMPUTWIN_DESKTOP_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d desktop assertions failed" % [failures.size(), assertions])
		quit(1)

func _test_panel_faces() -> void:
	var source := fixture()
	source.panels[0].bounds = {"center": {"x": 10, "y": 2.044, "z": -3.625}, "size": {"x": 0.4826, "y": 0.088, "z": 0.15}}
	# Deliberately sparse, irregular engine geometry must not be expanded from
	# the panel capacity, or placed using a client-side row formula.
	source.panels[0].surfaces = []
	for center in [Vector3(9.87, 2.021, -3.7), Vector3(10.08, 2.062, -3.7), Vector3(9.91, 2.035, -3.55)]:
		source.panels[0].surfaces.append({"kind": "connector", "bounds": {"center": {"x": center.x, "y": center.y, "z": center.z}, "size": {"x": 0.01, "y": 0.009, "z": 0.002}}})
	var model := CompuTwinModel.new()
	model.ingest({}, source)
	var box: AABB = model.entities["panel:one"].box
	check(is_equal_approx(box.get_center().z, -3.625) and is_equal_approx(box.size.z, 0.15), "Panel chassis uses the engine envelope")
	check(is_equal_approx(box.position.y, 2.0), "Panel chassis preserves its authored elevation")
	var scene := CompuTwinScene.new()
	root.add_child(scene)
	scene.show_model(model)
	await process_frame
	var sockets := scene.geometry.get_node_or_null("Hardware_connector") as MultiMeshInstance3D
	check(sockets != null and sockets.multimesh.instance_count == 3, "Renderer draws only the three engine-supplied sockets")
	for surface in model.entities["panel:one"].surfaces:
		var transform := CompuTwinScene.hardware_surface_transform(surface)
		check(transform.origin.is_equal_approx(CompuTwinModel.position_of(surface.bounds.center)), "Socket position is copied exactly")
	scene.free()
