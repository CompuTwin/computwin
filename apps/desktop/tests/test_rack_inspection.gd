extends SceneTree

class RecordingAPI extends CompuTwinAPI:
	var paths: Array[String] = []
	func request(path: String, _payload: Variant = null) -> Dictionary:
		paths.append(path)
		return {"ok": false, "error": "Unexpected detail request", "status": 404}

var failures: Array[String] = []
func check(value: bool, message: String) -> void:
	if not value:
		failures.append(message)
		push_error(message)

func _initialize() -> void:
	_run.call_deferred()

func _run() -> void:
	var app = load("res://main.tscn").instantiate()
	var api := RecordingAPI.new()
	app.api.free()
	app.api = api
	root.add_child(app)
	await process_frame
	var rack := "hall/row[0]/rack & exact"
	var layout := {"racks": [{"id": rack, "hall_id": "hall", "row": "row[0]", "rack_type": "configured.compute.v1", "x": 0, "y": 0, "z": 0, "width": 0.6, "height": 2, "depth": 1}], "devices": [{"path": "board/exact", "rack_id": rack, "node_kind": "compute", "name": "board", "x": 0, "y": 0, "z": 0, "height_u": 1, "bounds": {"center": {"x": 0, "y": 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}}}], "panels": []}
	check(app.model.ingest(layout, layout).is_empty(), "model accepts exact rack fixture")
	app._select_entity(rack)
	check(not app.inspect_button.visible and app.inspect_button.disabled, "rack keeps the existing local-properties UI rather than a ports button")
	app.inspector_text.meta_clicked.emit("properties")
	check(app.inspector_text.get_parsed_text().contains(rack), "normal More properties link exposes exact rack identity")
	check(api.paths.is_empty(), "normal rack properties do not issue network requests")
	app.inspector_text.meta_clicked.emit("properties")
	# The production --capture-detail hook calls this handler even for a rack.
	await app._inspect_selection()
	check(api.paths.is_empty(), "rack inspection must not dispatch a compute API request")
	check(app.inspector_text.get_parsed_text().contains(rack), "rack detail exposes the exact modeled identity")
	check(app.inspector_text.text.contains("configured.compute.v1"), "rack detail preserves supplied rack type")
	check(app.inspector_text.text.contains("1 devices"), "rack detail retains actual contents")
	check(not app.inspector_text.text.contains("Detail unavailable"), "rack detail does not append a false HTTP error")
	app._select_entity("board/exact")
	await app._inspect_selection()
	check(api.paths == ["/api/compute/board%2Fexact"], "compute detail keeps exact API dispatch")
	app.queue_free()
	await process_frame
	if failures.is_empty():
		print("RACK_INSPECTION_PASS")
		quit(0)
	else:
		print("RACK_INSPECTION_FAIL %d" % failures.size())
		quit(1)
