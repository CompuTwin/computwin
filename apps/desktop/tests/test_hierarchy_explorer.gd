extends SceneTree

class FixtureAPI extends CompuTwinAPI:
	var calls: Array[String] = []
	var other_format := false
	var stale := false
	var wrong_parent := false
	var foreign_owner := false
	var bad_continuation := ""
	var internal_state := "modeled"
	func request(path: String, _body: Variant = null) -> Dictionary:
		calls.append(path)
		if stale: return {"ok": false, "status": 409, "error": "Stale hierarchy session"}
		var component := path.contains("component=")
		var response := {"format": "computwin.viewer-hierarchy.v1", "session": "opaque & token", "parent": {"path": "hall/opaque", "component": null}, "coverage": "modeled", "internal_topology": "modeled", "total": 2, "children": [], "next_offset": null}
		if component:
			response.parent = {"path": "hall/opaque", "component": "chip/0"}
			response.total = 1
			response.children = [{"type": "component", "owner_path": "hall/opaque", "component_id": "core[0]/opaque", "kind": "cpu_core", "specification_id": null, "geometry": "unknown"}]
		elif path.contains("offset=1"):
			response.children = [{"type": "component", "owner_path": "hall/opaque", "component_id": "chip/0", "kind": "chip", "specification_id": "configured.chip.v1", "geometry": "unknown"}]
		else:
			response.children = [{"type": "hierarchy", "path": "opaque/row & exact", "local_id": "row", "kind": "row", "geometry": "unknown"}]
			response.next_offset = 1
		if other_format: response.format = "computwin.viewer-hierarchy.v2"
		response.internal_topology = internal_state
		if internal_state == "missing": response.erase("internal_topology")
		if foreign_owner and response.children[0].type == "component": response.children[0].owner_path = "foreign/owner"
		if bad_continuation == "skip": response.total = 3; response.next_offset = 2
		if bad_continuation == "missing": response.next_offset = null
		if wrong_parent: response.parent.path = "foreign snapshot owner"
		return {"ok": true, "data": response, "status": 200}


class DeferredAPI extends CompuTwinAPI:
	signal released(reply: Dictionary)
	func request(_path: String, _body: Variant = null) -> Dictionary:
		return await released

var failures: Array[String] = []
func check(value: bool, message: String) -> void:
	if not value: failures.append(message); push_error(message)
func find_button(node: Node, title: String) -> Button:
	if node is Button and node.text == title: return node
	for child in node.get_children():
		var found := find_button(child, title)
		if found != null: return found
	return null

func _initialize() -> void: _run.call_deferred()
func _run() -> void:
	var explorer = load("res://scripts/hierarchy_explorer.gd").new()
	var api := FixtureAPI.new()
	explorer.api = api
	root.add_child(explorer)
	await process_frame
	await explorer.open_halls(["hall/opaque"])
	check(explorer.rows.size() == 1 and explorer.next_button.visible, "first bounded page remains navigable")
	check(explorer.rows[0].path == "opaque/row & exact", "opaque hierarchy path preserved")
	await explorer.next_page()
	check(api.calls[1].contains("session=opaque%20%26%20token") and api.calls[1].contains("offset=1"), "next page must pin token and exact offset")
	await explorer.descend(0)
	check(api.calls[2].contains("path=hall%2Fopaque") and api.calls[2].contains("component=chip%2F0") and api.calls[2].contains("session="), "component traversal uses exact owner/component and same session")
	check(explorer.rows[0].component_id == "core[0]/opaque", "component identity is not parsed as hierarchy")
	explorer.items.item_selected.emit(0)
	check(explorer.detail.text.contains("core[0]/opaque") and explorer.detail.text.contains("Geometry: unknown"), "selected core identity and unknown geometry are visible")
	api.stale = true
	await explorer.back()
	check(explorer.rows.is_empty() and explorer.session.is_empty() and explorer.detail.text.contains("Stale"), "stale reply clears actionable rows and session")
	explorer.reset()
	check(explorer.rows.is_empty() and explorer.parents.is_empty(), "model reload clears hierarchy selection and breadcrumbs")
	api.stale = false
	api.other_format = true
	await explorer.open_halls(["hall/opaque"])
	check(explorer.rows.is_empty() and explorer.session.is_empty(), "a reply of another format version must fail closed")
	check(explorer.detail.text.begins_with("unsupported viewer hierarchy format: found computwin.viewer-hierarchy.v2, accepted computwin.viewer-hierarchy.v1"), "another format version is rejected with the common message")
	api.other_format = false
	api.wrong_parent = true
	await explorer.open_halls(["hall/opaque"])
	check(explorer.rows.is_empty() and explorer.detail.text.contains("mismatched"), "foreign parent echo must fail closed")
	api.wrong_parent = false
	api.foreign_owner = true
	await explorer.open_halls(["hall/opaque"])
	await explorer.next_page()
	check(explorer.rows.is_empty() and explorer.session.is_empty(), "foreign component owner must not enter the selected parent's page")
	api.foreign_owner = false
	for bad in ["skip", "missing"]:
		api.bad_continuation = bad
		await explorer.open_halls(["hall/opaque"])
		check(explorer.rows.is_empty() and explorer.session.is_empty(), "incomplete or skipped continuation must fail closed: " + bad)
	api.bad_continuation = ""
	for state in ["missing", "invented", "not_modeled"]:
		api.internal_state = state
		await explorer.open_halls(["hall/opaque"])
		if state == "not_modeled":
			check(explorer.rows.size() == 1 and explorer.detail.text.contains("Internal topology not modeled"), "explicit hierarchy children survive absent owner topology")
			await explorer.next_page()
		check(explorer.rows.is_empty() and explorer.session.is_empty(), "invalid or contradictory internal topology must fail closed: " + state)
	api.internal_state = "modeled"
	var delayed := DeferredAPI.new()
	explorer.api = delayed
	explorer.open_halls(["hall/opaque"])
	explorer.reset()
	delayed.released.emit({"ok": true, "data": {"format": "computwin.viewer-hierarchy.v1", "session": "old", "parent": {"path": "hall/opaque", "component": null}, "coverage": "modeled", "internal_topology": "modeled", "total": 1, "next_offset": null, "children": [{"type": "hierarchy", "path": "old/row", "local_id": "row", "kind": "row", "geometry": "unknown"}]}})
	check(explorer.rows.is_empty() and explorer.session.is_empty(), "late reply after model reset must not repopulate old hierarchy")
	delayed.free()
	api.free()
	explorer.queue_free(); await process_frame
	var app = load("res://main.tscn").instantiate()
	app.api.free()
	app.api = FixtureAPI.new()
	root.add_child(app)
	await process_frame
	app.fabric_loaded = true
	app.model.halls.append("hall/opaque")
	var launch := find_button(app, "Modeled hierarchy")
	check(launch != null, "normal viewer exposes hierarchy entry point")
	if launch != null: launch.pressed.emit()
	await process_frame
	check(app.hierarchy_dialog.visible and app.hierarchy_explorer.rows.size() == 1, "real entry button opens and loads modeled children")
	app._show_loading("Reloading model", "Previous snapshot is stale", 0)
	check(not app.hierarchy_dialog.visible and app.hierarchy_explorer.rows.is_empty() and app.hierarchy_explorer.session.is_empty(), "starting a model reload hides and invalidates old hierarchy actions")
	app.queue_free(); await process_frame
	if failures.is_empty(): print("HIERARCHY_EXPLORER_PASS"); quit(0)
	else: print("HIERARCHY_EXPLORER_FAIL %d" % failures.size()); quit(1)
