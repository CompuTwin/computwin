extends SceneTree
## Exercise the production UI with explicitly ordered asynchronous API replies.
## Run: godot --headless --path apps/desktop --script res://tests/test_async.gd
## No network requests, wall-clock sleeps, or replacement UI handlers are used.

class Reply extends RefCounted:
	signal completed(value: Dictionary)

class DelayedAPI extends CompuTwinAPI:
	var pending: Array[Dictionary] = []
	var request_counts: Dictionary = {}

	func request(path: String, payload: Variant = null) -> Dictionary:
		var reply := Reply.new()
		pending.append({"path": path, "payload": payload, "reply": reply})
		request_counts[path] = request_counts.get(path, 0) + 1
		return await reply.completed

	func has_pending(path: String) -> bool:
		for entry in pending:
			if entry.path == path:
				return true
		return false

	func complete(path: String, data: Dictionary) -> bool:
		for index in pending.size():
			if pending[index].path == path:
				var reply: Reply = pending[index].reply
				pending.remove_at(index)
				reply.completed.emit({"ok": true, "data": data, "status": 200})
				return true
		return false

	func cancel_all() -> void:
		while not pending.is_empty():
			var reply: Reply = pending.pop_front().reply
			reply.completed.emit({"ok": false, "error": "Test teardown", "status": 0})

	func fail(path: String) -> bool:
		for index in pending.size():
			if pending[index].path == path:
				var reply: Reply = pending[index].reply
				pending.remove_at(index)
				reply.completed.emit({"ok": false, "error": "Unavailable test route", "status": 503})
				return true
		return false

var failures: Array[String] = []
var assertions := 0
var app: Node3D
var transport: DelayedAPI

const MAIN = preload("res://scripts/main.gd")
const DEVICE_ID := "switch/opaque identity & punctuation"
const OTHER_DEVICE_ID := "switch/opaque identity & punctuation.10"
const RACK_ID := "rack/opaque.1"
const CABLE_ID := "cable/opaque & one"
const CABLES_PATH := "/api/fabric/cables"
const POSITIONS_PATH := "/api/packed/cables/positions"

func _initialize() -> void:
	_run.call_deferred()

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func layout() -> Dictionary:
	return {
		"racks": [
			{"id": RACK_ID, "hall_id": "hall/one", "x": 0, "y": 0, "z": 0, "width": 0.6, "height": 2.1, "depth": 1.1},
			{"id": "rack/other", "hall_id": "hall/two", "x": 3, "y": 0, "z": 0, "width": 0.6, "height": 2.1, "depth": 1.1},
		],
		"devices": [{"path": DEVICE_ID, "name": "Exact switch", "node_kind": "switch", "device_type": "switch", "tier": "leaf", "rack_id": RACK_ID, "x": 0, "y": 1, "z": 0, "height_u": 1, "bounds": {"center": {"x": 0, "y": (1) + 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}}, "num_ports": 16}],
		"panels": [],
	}

func cable_inventory() -> Dictionary:
	return {"cables": [{"id": CABLE_ID, "length_m": 2, "strand_count": 2}, {"id": "cable/two", "length_m": 3, "strand_count": 2}]}

func cable_positions() -> Dictionary:
	var result := {"cables": [
		{"cable_id": CABLE_ID, "ax": 0.1, "ay": 1.02, "az": 0.2, "bx": 3.1, "by": 0.2, "bz": -0.3},
		{"cable_id": "cable/two", "ax": 0.2, "ay": 1.02, "az": 0.2, "bx": 3.2, "by": 0.2, "bz": -0.3},
	], "not_found": []}
	for cable in result.cables:
		cable.routing = {"kind": "layout_guidance", "points": [
			[cable.ax, cable.ay, cable.az], [cable.ax, 2.3, cable.az],
			[cable.bx, 2.3, cable.az], [cable.bx, 2.3, cable.bz], [cable.bx, cable.by, cable.bz]]}
	return result

func install_device_bindings() -> void:
	var source := layout()
	source.devices[0].ports = [{"path": "port/one"}]
	var other: Dictionary = source.devices[0].duplicate(true)
	other.path = OTHER_DEVICE_ID
	other.rack_id = "rack/other"
	other.x = 3
	other.ports = [{"path": "port/two"}]
	source.devices.append(other)
	app.model.ingest(source, source)
	app.scene.show_model(app.model)

func device_inventory() -> Dictionary:
	var inventory := cable_inventory()
	inventory.connectors = [{"id": "endpoint/one", "bind_port": "port/one"}, {"id": "endpoint/two", "bind_port": "port/two"}]
	inventory.cables[0].connector_a = "endpoint/one"
	inventory.cables[1].connector_b = "endpoint/two"
	return inventory

func one_route(id: String) -> Dictionary:
	var positions := cable_positions()
	positions.cables = positions.cables.filter(func(cable): return cable.cable_id == id)
	return positions

func frames(count: int = 2) -> void:
	for _index in count:
		await process_frame

func await_request(path: String) -> bool:
	for _index in 12:
		if transport.has_pending(path):
			return true
		await process_frame
	check(false, "Expected production request was not issued: " + path)
	return false

func reply(path: String, data: Dictionary) -> void:
	check(transport.complete(path, data), "Complete an actual pending production request: " + path)

func cable_menu_checked() -> bool:
	return app.view_menu.get_popup().is_item_checked(app.view_menu.get_popup().get_item_index(app.ViewAction.CABLE_RUNS))

func cable_menu_disabled() -> bool:
	return app.view_menu.get_popup().is_item_disabled(app.view_menu.get_popup().get_item_index(app.ViewAction.CABLE_RUNS))

func key(keycode: Key, command := false) -> void:
	var event := InputEventKey.new()
	event.keycode = keycode
	event.pressed = true
	event.command_or_control_autoremap = command
	root.push_input(event, true)

func new_app() -> void:
	app = MAIN.new()
	transport = DelayedAPI.new()
	app.api.free()
	app.api = transport
	root.add_child(app)
	transport.configure("http://127.0.0.1:1")
	# _ready takes the ordinary empty welcome path; we initiate loading ourselves.
	await frames()

func finish_load(name: String) -> void:
	reply("/api/fabric/base", {"name": name, "cable_count": 2, "connector_count": 4})
	reply("/api/layout", layout())
	await frames()
	check(app.fabric_loaded, "Successful layout completes the current design load")
	if await await_request("/api/logical"):
		reply("/api/logical", {"links": [], "shown_links": 0, "total_links": 0})
	if await await_request("/api/drift"):
		reply("/api/drift", {"available": false, "diffs": []})
	await frames()

func load_design(name: String) -> void:
	app._load_fabric()
	await finish_load(name)

func close_app() -> void:
	app.generation += 1
	app.detail_generation += 1
	app.guide_generation += 1
	transport.cancel_all()
	await frames()
	app.free()
	await frames()

func test_stale_logical_after_refresh() -> void:
	await new_app()
	await load_design("Design A")
	app._select_logical("logical/old")
	check(transport.has_pending("/api/logical/link/logical%2Fold"), "Opaque logical identity is URI encoded without changing identity")
	await load_design("Design B")
	var expected: String = app.inspector_text.text
	reply("/api/logical/link/logical%2Fold", {"connections": [], "source_device": "STALE RESPONSE", "target_device": "old target"})
	await frames()
	check(app.inspector_text.text == expected, "Stale logical reply must not replace the refreshed design inspector")
	check(app.selected_id.is_empty(), "Refresh leaves no stale logical selection")
	await close_app()

func test_stale_failure_after_refresh() -> void:
	await new_app()
	await load_design("Design A")
	app._select_cable(CABLE_ID)
	reply(CABLES_PATH, cable_inventory())
	if await await_request(POSITIONS_PATH):
		reply(POSITIONS_PATH, cable_positions())
	await frames()
	app._simulate_selected()
	check(transport.has_pending("/api/simulate/cable-cut"), "Cable selection initiates real failure-analysis request")
	await load_design("Design B")
	var expected: String = app.inspector_text.text
	reply("/api/simulate/cable-cut", {"causes_partition": true, "isolated_vertices": 19, "severity": 1.0})
	await frames()
	check(app.inspector_text.text == expected, "Stale failure reply must not append to the refreshed design inspector")
	await close_app()

func test_failure_panel_shows_required_compute_pairs() -> void:
	await new_app()
	await load_design("Design A")
	app._select_cable(CABLE_ID)
	reply(CABLES_PATH, cable_inventory())
	if await await_request(POSITIONS_PATH):
		reply(POSITIONS_PATH, cable_positions())
	await frames()
	var failure := {"cable_id": CABLE_ID, "causes_partition": true, "isolated_vertices": 1, "lost_pairs": 115, "lost_required_pairs": 15, "original_components": 1, "resulting_components": 2, "severity": 0.01}
	app._simulate_selected()
	reply("/api/simulate/cable-cut", failure)
	await frames()
	check(app.inspector_text.text.contains("Required compute pairs lost: 15"), "Failure panel shows the engine's required compute pair count")
	check(app.inspector_text.text.contains("Lost graph-vertex pairs: 115"), "Failure panel labels the raw count as graph-vertex pairs")
	failure.erase("lost_required_pairs")
	app._simulate_selected()
	reply("/api/simulate/cable-cut", failure)
	await frames()
	check(app.inspector_text.text.contains("Invalid failure document: missing or invalid lost_required_pairs."), "A failure document without the required count is rejected")
	await close_app()

func test_new_selection_wins_while_inventory_loads() -> void:
	await new_app()
	await load_design("Design A")
	app._select_cable(CABLE_ID)
	check(transport.has_pending(CABLES_PATH), "Cable selection waits on real inventory request")
	app._select_entity(DEVICE_ID)
	var expected: String = app.inspector_text.text
	reply(CABLES_PATH, cable_inventory())
	await frames()
	check(app.selected_id == DEVICE_ID, "New entity selection wins over an earlier pending cable click")
	check(app.inspector_text.text == expected, "Pending cable load preserves newer entity inspector")
	check(not transport.has_pending(POSITIONS_PATH), "Canceled cable click does not request unnecessary endpoint geometry")
	await close_app()

func test_concurrent_inventory_consumers_share_completion() -> void:
	await new_app()
	await load_design("Design A")
	app._change_tab("cables")
	app._select_cable(CABLE_ID)
	await frames()
	check(transport.request_counts.get(CABLES_PATH, 0) == 1, "Concurrent cable consumers issue one inventory request")
	reply(CABLES_PATH, cable_inventory())
	if await await_request(POSITIONS_PATH):
		var pending_request: Dictionary = transport.pending[-1]
		check(pending_request.payload.cable_ids == [CABLE_ID], "Endpoint request preserves exact opaque cable identity")
		reply(POSITIONS_PATH, cable_positions())
	await frames()
	check(app.selected_id == CABLE_ID, "Cable selection resumes after the shared inventory request")
	check(app.can_focus, "Resolved cable remains focusable")
	check(app.model.cable_positions[CABLE_ID].a == Vector3(0.1, 1.02, 0.2), "Resolved endpoint preserves supplied coordinates")
	await close_app()

func test_scope_change_cancels_pending_guides() -> void:
	await new_app()
	await load_design("Design A")
	app._toggle_guides()
	reply(CABLES_PATH, cable_inventory())
	if await await_request(POSITIONS_PATH):
		app.selected_rack = RACK_ID
		app._scope_changed()
		reply(POSITIONS_PATH, cable_positions())
	await frames()
	check(not app.display_cables and not cable_menu_checked(), "Scope change keeps guides unchecked after old response")
	check(app.displayed_cable_ids.is_empty(), "Scope change clears previously requested guide identities")
	check(app.scene.cable_geometry.get_child_count() == 0, "Old endpoint response does not redraw hidden guides")
	check(not cable_menu_disabled(), "Scope cancellation leaves the cable menu usable")
	# Selecting one cable after a scope change must not resurrect all old guides.
	app._select_cable(CABLE_ID)
	await frames()
	check(app.scene.displayed_cables == 1, "Selecting one cable cannot restore stale fabric-wide guide IDs")
	await close_app()

func test_refresh_clears_selection_and_old_frame_continuation() -> void:
	await new_app()
	await load_design("Design A")
	app._select_entity(DEVICE_ID)
	check(app.scene.selection.get_child_count() == 1, "Entity selection creates real selection geometry")
	app._load_fabric()
	check(app.scene.selection.get_child_count() == 0, "Refresh immediately removes stale selection geometry")
	reply("/api/fabric/base", {"name": "Superseded load"})
	reply("/api/layout", layout())
	# The old load is suspended at its real process_frame boundary here.
	app._load_fabric()
	await frames()
	check(not app.fabric_loaded, "A superseded frame continuation cannot mark the new load ready")
	check(transport.has_pending("/api/fabric/base"), "New load still owns the pending base request")
	await finish_load("Winning load")
	check(app.model.fabric.name == "Winning load", "Only the latest load commits its model")
	await close_app()

func test_cable_highlight_follows_selection() -> void:
	await new_app()
	await load_design("Cable selection")
	app._select_cable(CABLE_ID)
	reply(CABLES_PATH, cable_inventory())
	if await await_request(POSITIONS_PATH):
		reply(POSITIONS_PATH, cable_positions())
	await frames()
	check(app.scene.displayed_cables == 1, "Cable selection draws its endpoint guide")
	app._clear_selection()
	check(app.scene.cable_geometry.get_child_count() == 0, "Clearing selection removes a selection-only cable guide")
	app._select_cable(CABLE_ID)
	app._select_entity(DEVICE_ID)
	check(app.scene.cable_geometry.get_child_count() == 0, "Selecting a device removes the previous cable highlight")
	app._select_cable(CABLE_ID)
	app._select_logical("logical/new")
	check(app.scene.cable_geometry.get_child_count() == 0, "Selecting a logical path removes the previous cable highlight")
	app._select_cable(CABLE_ID)
	app.drift = {"available": true, "diffs": [{"index": 0, "description": "Observed change"}]}
	app._select_drift("0")
	check(app.scene.cable_geometry.get_child_count() == 0, "Selecting drift removes the previous cable highlight")
	app._toggle_guides()
	if await await_request(POSITIONS_PATH):
		reply(POSITIONS_PATH, cable_positions())
	await frames()
	app._select_cable(CABLE_ID)
	check(app.scene.cable_geometry.get_child_count() == 2, "Enabled guides distinguish the selected cable from ordinary cables")
	app._clear_selection()
	check(app.scene.displayed_cables == 2, "Clearing selection preserves enabled connection guides")
	check(app.scene.cable_geometry.get_child_count() == 1, "Clearing selection returns every guide to its ordinary material")
	app._select_cable(CABLE_ID)
	app._select_entity(DEVICE_ID)
	check(app.scene.displayed_cables == 2 and app.scene.cable_geometry.get_child_count() == 1, "Device selection preserves ordinary guides without a stale cable highlight")
	app._select_cable(CABLE_ID)
	app._load_fabric()
	check(app.scene.cable_geometry.get_child_count() == 0, "Refresh removes cable geometry before awaiting a new design")
	await close_app()

func test_cable_menu_loading_failure_and_shortcuts() -> void:
	await new_app()
	check(cable_menu_disabled() and not cable_menu_checked(), "Cable runs is disabled before a design opens")
	key(KEY_C)
	check(not transport.has_pending(CABLES_PATH), "C cannot load cables without a design")
	await load_design("Cable shortcut")
	check(not cable_menu_disabled(), "Opening a design enables cable runs")
	key(KEY_C)
	check(cable_menu_checked() and app.display_cables, "C checks cable runs while inventory loads")
	check(transport.fail(CABLES_PATH), "Fail the actual inventory request")
	await frames()
	check(not cable_menu_checked() and not app.display_cables, "Failed inventory clears the toggle for retry")
	key(KEY_C)
	reply(CABLES_PATH, cable_inventory())
	if await await_request(POSITIONS_PATH):
		key(KEY_C)
		check(not cable_menu_checked() and not app.display_cables, "C cancels cable display during endpoint loading")
		reply(POSITIONS_PATH, cable_positions())
	await frames()
	check(app.scene.cable_geometry.get_child_count() == 0, "Canceled response does not resurrect cable runs")
	key(KEY_C)
	if await await_request(POSITIONS_PATH): reply(POSITIONS_PATH, cable_positions())
	await frames()
	check(cable_menu_checked() and app.scene.displayed_cables == 2, "Retry renders actual route geometry and keeps menu checked")
	app.view_menu.get_popup().id_pressed.emit(app.ViewAction.CABLE_RUNS)
	check(not cable_menu_checked() and app.scene.cable_geometry.get_child_count() == 0, "Menu click hides keyboard-enabled runs")
	key(KEY_C)
	if await await_request(POSITIONS_PATH): check(transport.fail(POSITIONS_PATH), "Fail the actual endpoint request")
	await frames()
	check(not cable_menu_checked() and not app.display_cables and app.displayed_cable_ids.is_empty(), "Endpoint failure clears state and stale cable IDs")
	key(KEY_R, true)
	check(transport.has_pending("/api/fabric/base"), "Cmd/Ctrl+R reloads real engine data")
	check(cable_menu_disabled() and not cable_menu_checked(), "Reload disables and clears cable runs until the new design arrives")
	await finish_load("Reloaded by shortcut")
	check(not cable_menu_disabled(), "Reload completion restores cable menu availability")
	await close_app()

func test_device_cables_follow_selection_and_global_toggle() -> void:
	await new_app()
	await load_design("Device connections")
	install_device_bindings()
	app._select_entity(DEVICE_ID)
	check(transport.has_pending(CABLES_PATH), "Selecting a device loads cable inventory without enabling all runs")
	reply(CABLES_PATH, device_inventory())
	if await await_request(POSITIONS_PATH):
		check(transport.pending[-1].payload.cable_ids == [CABLE_ID], "Only exact selected-device endpoints are requested")
		app._select_entity(OTHER_DEVICE_ID)
		check(transport.pending[-1].payload.cable_ids == ["cable/two"], "Selecting another device requests its own cables")
		reply(POSITIONS_PATH, one_route(CABLE_ID))
		await frames()
		check(app.scene.displayed_cables == 0, "A stale device response cannot redraw its routes")
		reply(POSITIONS_PATH, one_route("cable/two"))
	await frames()
	check(app.selected_id == OTHER_DEVICE_ID and app.scene.displayed_cables == 1, "Newest selected device has its one route")
	check(app.selection_cable_label.text == "1 cable run highlighted", "Inspector shows the selected device's route count")
	check(app.status_label.text == "Showing selected cable runs", "Footer reports automatically displayed device runs")
	key(KEY_C)
	if await await_request(POSITIONS_PATH): reply(POSITIONS_PATH, cable_positions())
	await frames()
	check(app.scene.displayed_cables == 2 and app.scene.cable_geometry.get_child_count() == 2, "C shows background routes alongside the selected highlight")
	app._clear_selection()
	check(app.status_label.text.contains("select a device to trace its cables"), "Clearing selection updates the footer while background runs remain")
	app._select_entity(OTHER_DEVICE_ID)
	await frames()
	check(app.status_label.text.contains("selected connections highlighted"), "Selecting a device updates the enabled background footer")
	key(KEY_C)
	check(not app.display_cables and app.scene.displayed_cables == 1, "Turning all runs off preserves selected device cables")
	var requests := int(transport.request_counts.get(POSITIONS_PATH, 0))
	app._select_entity(DEVICE_ID)
	await frames()
	check(app.scene.displayed_cables == 1 and app.selected_cable_ids == [CABLE_ID], "Changing selection replaces the highlighted cable set")
	check(transport.request_counts.get(POSITIONS_PATH, 0) == requests, "Selection reuses already-resolved engine geometry")
	app._clear_selection()
	check(app.scene.displayed_cables == 0 and not app.selection_cable_label.visible, "Clearing selection removes its routes and count")
	check(app.status_label.text == "Cable runs hidden", "Clearing selection removes the stale selected-runs footer")
	await close_app()

func test_device_cable_cancellation_and_unavailable_routes() -> void:
	await new_app()
	await load_design("Device cancellation")
	install_device_bindings()
	app._select_entity(DEVICE_ID)
	app._clear_selection()
	reply(CABLES_PATH, device_inventory())
	await frames()
	check(not transport.has_pending(POSITIONS_PATH) and app.scene.displayed_cables == 0, "Clearing while inventory loads stops device route work")
	app._select_entity(DEVICE_ID)
	if await await_request(POSITIONS_PATH):
		app.selected_rack = RACK_ID
		app._scope_changed()
		reply(POSITIONS_PATH, one_route(CABLE_ID))
	await frames()
	check(app.selected_id.is_empty() and app.scene.displayed_cables == 0, "Scope change cancels selected device route rendering")
	app._select_entity(DEVICE_ID)
	if await await_request(POSITIONS_PATH):
		check(transport.fail(POSITIONS_PATH), "Fail a selected-device geometry request")
	await frames()
	check(app.scene.displayed_cables == 0 and app.selection_cable_label.text.contains("unavailable"), "Failed routes are explicit and are not drawn")
	app._select_entity(DEVICE_ID)
	if await await_request(POSITIONS_PATH):
		app._load_fabric()
		reply(POSITIONS_PATH, one_route(CABLE_ID))
	await finish_load("Replacement design")
	check(app.selected_cable_ids.is_empty() and app.scene.displayed_cables == 0 and not app.selection_cable_label.visible, "Refresh rejects stale device routes and counts")
	install_device_bindings()
	app._select_entity(DEVICE_ID)
	check(transport.fail(CABLES_PATH), "Fail selected-device inventory loading")
	await frames()
	check(app.selection_cable_label.text == "Cable inventory unavailable", "Failed inventory is not reported as zero connected cables")
	await close_app()

func _run() -> void:
	await test_stale_logical_after_refresh()
	await test_stale_failure_after_refresh()
	await test_failure_panel_shows_required_compute_pairs()
	await test_new_selection_wins_while_inventory_loads()
	await test_concurrent_inventory_consumers_share_completion()
	await test_scope_change_cancels_pending_guides()
	await test_refresh_clears_selection_and_old_frame_continuation()
	await test_cable_highlight_follows_selection()
	await test_cable_menu_loading_failure_and_shortcuts()
	await test_device_cables_follow_selection_and_global_toggle()
	await test_device_cable_cancellation_and_unavailable_routes()
	if failures.is_empty():
		print("COMPUTWIN_DESKTOP_ASYNC_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d async desktop assertions failed" % [failures.size(), assertions])
		quit(1)
