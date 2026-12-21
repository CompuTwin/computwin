extends Node

var failures: Array[String] = []
var assertions := 0

func check(ok: bool, message: String) -> void:
	assertions += 1
	if not ok:
		failures.append(message)
		push_error(message)

func _ready() -> void:
	_run.call_deferred()

func _run() -> void:
	var fixture := {
		"format":"computwin.pcb-view.v1",
		"boards":[{
			"id":"test", "title":"Dense test board", "widthMm":25.4, "heightMm":25.4, "pitchMm":2.54,
			"parts":[
				{"id":"U1", "label":"Module", "kind":"cmod", "xMm":5, "yMm":5, "widthMm":10, "heightMm":12,
					"bomId":"CMOD-A7", "note":"Management hub", "pins":[
					{"name":"P1", "xMm":5, "yMm":5, "net":"DATA", "termination":"wrap"},
					{"name":"P2", "xMm":20, "yMm":5, "side":"bottom", "net":null, "termination":"unused"},
					{"name":"M1", "xMm":10, "yMm":10, "net":null, "termination":"unused", "carrier":false}
				]},
				{"id":"R1", "label":"Resistor", "kind":"axial_resistor", "xMm":10, "yMm":15, "widthMm":7.62, "heightMm":2.54, "pins":[
					{"name":"1", "xMm":10, "yMm":15, "net":"DATA", "termination":"solder"},
					{"name":"2", "xMm":17.62, "yMm":15, "net":null, "termination":"solder"}
				]}
			],
			"nets":{"DATA":[["U1","P1"],["R1","1"]]},
			"powerBuses":{"DATA":{"side":"bottom","entryMm":[2,2],
				"trunkMm":[[2,2],[5,5],[20,20]],"taps":[{"id":"DATA_FEED","atMm":[5,5],
					"contacts":[["U1","P1"]],"pathsMm":[[[5,5],[10,15]]]},
					{"id":"DATA_BRANCH","atMm":[20,20],"contacts":[["R1","1"]],
					"pathsMm":[[[20,20],[10,15]]]}]}}
		}, {
			"id":"two_sided", "title":"Two-sided board", "widthMm":30.0, "heightMm":30.0, "pitchMm":2.54,
			"parts":[
				{"id":"U_DEC", "label":"74HC138 · spine loader chip select", "kind":"ic",
					"xMm":4, "yMm":4, "widthMm":8, "heightMm":6, "rotation":90, "pins":[
					{"name":"1", "xMm":4, "yMm":4, "net":"SEL", "termination":"solder"},
					{"name":"2", "xMm":12, "yMm":4, "net":null, "termination":"solder"}
				]},
				{"id":"U_BOT", "label":"Underside buffer", "kind":"ic", "side":"bottom",
					"xMm":18, "yMm":18, "widthMm":8, "heightMm":6, "rotation":180, "pins":[
					{"name":"1", "xMm":18, "yMm":18, "side":"bottom", "net":"SEL", "termination":"solder"}
				]}
			],
			"nets":{"SEL":[["U_DEC","1"],["U_BOT","1"]]}
		}]
	}
	fixture.assemblies = [{"id":"rack","title":"Rack","items":[
		{"id":"card","label":"Blade 3 · test board","boardId":"test","slot":3,"centerMm":[10,5,0],"sizeMm":[1,10,20]},
		{"id":"case","label":"Chassis shell","centerMm":[0,0,0],"sizeMm":[30,1,40]}
	]}]
	fixture.boards[0].copper = {"layers":["F.Cu"],"vias":[],"zones":[],
		"tracks":[[1,2,3,4,0.3,0,"DATA"]]}
	var file := FileAccess.create_temp(FileAccess.WRITE, "computwin-pcb-view-test", ".json")
	var path := file.get_path_absolute()
	file.store_string(JSON.stringify(fixture))
	file.close()
	var window := CompuTwinPcbViewWindow.new()
	get_tree().root.add_child(window)
	var open_result := window.open_bundle(path)
	check(open_result == OK, "valid bundle opens: " + window.last_error)
	check(window.pin_nodes.size() == 5, "all physical/module terminals instantiate")
	check(window.pin_nodes["U1\u001fM1"].bottom == null, "module-only contact has no carrier underside instance")
	check(window.bus_nodes.size() == 1, "optional power bus routes instantiate")
	var original_distance: float = window.camera_distance
	var wheel_up := InputEventMouseButton.new()
	wheel_up.button_index = MOUSE_BUTTON_WHEEL_UP
	wheel_up.pressed = true
	window._on_viewport_input(wheel_up)
	check(window.camera_distance < original_distance, "wheel up zooms in on the PCB viewport")
	var pinch_in := InputEventMagnifyGesture.new()
	pinch_in.factor = 1.5
	window._on_viewport_input(pinch_in)
	check(window.camera_distance < original_distance * 0.86, "trackpad pinch out zooms in on the PCB viewport")
	var pinch_out := InputEventMagnifyGesture.new()
	pinch_out.factor = 0.5
	window._on_viewport_input(pinch_out)
	check(window.camera_distance > original_distance * 0.86, "trackpad pinch in zooms out on the PCB viewport")
	var near_limit := InputEventMagnifyGesture.new()
	near_limit.factor = 1000.0
	window._on_viewport_input(near_limit)
	check(is_equal_approx(window.camera_distance, 0.2), "pinch zoom respects its near limit")
	var far_limit := InputEventMagnifyGesture.new()
	far_limit.factor = 0.001
	window._on_viewport_input(far_limit)
	check(is_equal_approx(window.camera_distance, 100.0), "pinch zoom respects its far limit")
	window._fit_camera()
	window.camera_target = Vector3(0.4, 0.5, 0.6)
	var pan := InputEventMouseMotion.new()
	pan.relative = Vector2(80.0, -35.0)
	pan.shift_pressed = true
	window.dragging = true
	window._on_viewport_input(pan)
	window.dragging = false
	check(not window.camera_target.is_zero_approx(), "Shift-drag moves the PCB camera target")
	window._fit_camera()
	check(window.camera_target.is_zero_approx(), "Fit recenters a board after Shift-pan")
	check(window.status_label.text.contains("pinch to zoom"), "PCB status line makes pinch zoom discoverable")
	window._select_pin("U1", "P1")
	check(window.selected_net == "DATA", "pin selection activates its net fanout")
	var selected_summary: Label = window.sidebar.get_node("SelectedSummary")
	check(selected_summary.text.contains("U1.P1 · Module"), "pin selection includes the owning part label")
	check(selected_summary.text.contains("Tap DATA_FEED"), "first contact selects its planned power bus tap")
	check(window.destination_list.item_count == 7, "destinations precede the searchable terminal list")
	window._select_pin("R1", "1")
	check(selected_summary.text.contains("R1.1 · Resistor"), "pin selection updates to the new part label")
	check(selected_summary.text.contains("Tap DATA_BRANCH"), "consecutive contact selection switches to the matching tap")
	await get_tree().process_frame
	await get_tree().physics_frame
	var through_pin: Dictionary = window.pin_nodes["U1\u001fP1"]
	var top_point: Vector3 = through_pin.top.global_position
	var bottom_only: StaticBody3D = window.pin_nodes["U1\u001fP2"].bottom
	var module_only: StaticBody3D = window.pin_nodes["U1\u001fM1"].top
	window.camera_pitch = 0.85
	window._update_camera()
	await get_tree().physics_frame
	check(module_only.is_visible_in_tree() and not bottom_only.is_visible_in_tree(), "an oblique component view hides underside contacts")
	window._select_pin("", "")
	window._pick(window.camera.unproject_position(bottom_only.global_position))
	check(window.selected_pin != "P2", "a click from above cannot pick an underside-only contact")
	window._pick(window.camera.unproject_position(top_point))
	check(window.selected_part == "U1" and window.selected_pin == "P1" and window.last_pick_used_physics, "projected top-side terminal ray selects the expected contact via physics")
	# Click on U1's body away from its pins (xMm=13, yMm=8 inside [5..15, 5..17]).
	var u1_body_point := Vector3((13.0 - 12.7) * CompuTwinPcbViewWindow.MM_SCALE, window.display_thickness * 0.5 + 0.02, (8.0 - 12.7) * CompuTwinPcbViewWindow.MM_SCALE)
	window._pick(window.camera.unproject_position(u1_body_point))
	check(window.selected_part == "U1" and window.selected_pin == "" and window.last_pick_used_physics, "projected click on a part body selects the part via physics")
	check(selected_summary.text.contains("U1 · Module") and selected_summary.text.contains("cmod · top · rotation 0°")
		and selected_summary.text.contains("Origin (5.00, 5.00) mm") and selected_summary.text.contains("Size 10.00 × 12.00 mm")
		and selected_summary.text.contains("3 pins (1 with net)") and selected_summary.text.contains("BOM CMOD-A7")
		and selected_summary.text.contains("Management hub"), "part selection summary shows label, geometry, pin counts, BOM, and note")
	check(window.destination_list.item_count == 3, "part selection filters the terminal list to that part's pins")
	check(window.part_boxes["U1"].meshes[0].material_overlay != null, "selected part body is highlighted")
	# Clicking pin M1 in the middle of U1's body selects the pin (pins take priority over bodies).
	window._pick(window.camera.unproject_position(module_only.global_position))
	check(window.selected_part == "U1" and window.selected_pin == "M1" and window.last_pick_used_physics, "pin hit takes priority over its overlapping part body via physics")
	check(window.part_boxes["U1"].meshes[0].material_overlay == null, "selecting a pin clears the whole-body highlight")
	# Fallback _pick path (when physics space is absent or unstepped) finds part bodies via ray-against-box and keeps pin priority.
	window._select_pin("", "")
	window._pick(window.camera.unproject_position(u1_body_point), false)
	check(window.selected_part == "U1" and window.selected_pin == "" and not window.last_pick_used_physics, "no-physics fallback picks the part body via ray-box check")
	window._pick(window.camera.unproject_position(module_only.global_position), false)
	check(window.selected_part == "U1" and window.selected_pin == "M1" and not window.last_pick_used_physics, "no-physics fallback preserves pin priority over part bodies")
	# Immediate pick right after open_bundle (before physics_frame registers bodies) also hits the fallback ray-box path.
	check(window.open_bundle(path, "test") == OK, "reopen test board before physics step")
	through_pin = window.pin_nodes["U1\u001fP1"]
	bottom_only = window.pin_nodes["U1\u001fP2"].bottom
	module_only = window.pin_nodes["U1\u001fM1"].top
	window.camera_pitch = 0.85
	window._update_camera()
	window._pick(window.camera.unproject_position(u1_body_point))
	check(window.selected_part == "U1" and window.selected_pin == "", "pre-physics _pick falls back to ray-box part picking")
	await get_tree().process_frame
	await get_tree().physics_frame
	window._toggle_face()
	await get_tree().process_frame
	await get_tree().physics_frame
	var bottom_point: Vector3 = through_pin.bottom.global_position
	window._select_pin("", "")
	window._pick(window.camera.unproject_position(bottom_point))
	check(window.selected_part == "U1" and window.selected_pin == "P1", "projected underside terminal ray selects the expected contact")
	window._pick(window.camera.unproject_position(bottom_only.global_position))
	check(window.selected_pin == "P2", "the underside-only contact is selectable after flipping")
	window._pick(window.camera.unproject_position(module_only.global_position))
	check(window.selected_pin != "M1", "a click from below cannot pick a module-only contact")
	check(bottom_only.is_visible_in_tree() and not module_only.is_visible_in_tree(), "the underside hides component-only contacts")
	window.camera_pitch = 0.75
	window._update_camera()
	check(module_only.is_visible_in_tree() and not bottom_only.is_visible_in_tree(), "orbiting across the board switches the exposed terminals")
	check(CompuTwinPcbViewWindow.validate_bundle({"format":"wrong", "boards":[]}) != "", "wrong bundle format returns a diagnostic")
	check(CompuTwinPcbViewWindow.validate_bundle(fixture) == "", "valid optional power bus is accepted")
	var no_power_bus: Dictionary = fixture.duplicate(true)
	no_power_bus.boards[0].erase("powerBuses")
	check(CompuTwinPcbViewWindow.validate_bundle(no_power_bus) == "", "power buses remain optional")
	var invalid_bus: Dictionary = fixture.duplicate(true)
	invalid_bus.boards[0].powerBuses.DATA.trunkMm[1] = [INF, 5]
	check(CompuTwinPcbViewWindow.validate_bundle(invalid_bus) != "", "power bus rejects non-finite geometry")
	var invalid: Dictionary = fixture.duplicate(true)
	invalid.boards[0].nets.DATA.append(["U1", "P2"])
	check(CompuTwinPcbViewWindow.validate_bundle(invalid) != "", "net membership and pin declarations must agree")
	check(window.open_bundle(path, "rack") == OK, "open assembly by stable ID")
	check(window.part_nodes.size() == 2, "all placed bodies instantiated")
	await get_tree().process_frame
	await get_tree().physics_frame
	var card_center: Vector3 = window.part_nodes["card"].global_position
	window._pick(window.camera.unproject_position(card_center))
	check(window.selected_part == "card" and window.last_pick_used_physics
		and selected_summary.text.contains("card · Blade 3 · test board")
		and selected_summary.text.contains("Size 1.00 × 10.00 × 20.00 mm"),
		"projected click on an assembly item selects it via physics")
	window.selected_part = ""
	selected_summary.text = ""
	window._pick(window.camera.unproject_position(card_center), false)
	check(window.selected_part == "card" and not window.last_pick_used_physics
		and selected_summary.text.contains("card · Blade 3 · test board")
		and selected_summary.text.contains("Size 1.00 × 10.00 × 20.00 mm"),
		"no-physics fallback picks an assembly item via ray-box check")
	window._on_list_selected(0)
	window._isolate_item()
	check(not window.part_nodes["case"].get_parent().visible, "isolation hides other assembly items")
	window._show_all_items()
	check(window.part_nodes["case"].get_parent().visible, "show all restores assembly")
	window._on_item_activated(0)
	check(window.current_board.id == "test" and window.trace_slot == 3, "assembly item opens its board with the installed slot selected")
	window._set_copper_layer(1)
	check(window.copper_mesh.mesh.get_surface_count() > 0, "source copper draws a layer")
	check(window.open_bundle(path, "two_sided") == OK, "open two-sided board")
	await get_tree().process_frame
	await get_tree().physics_frame
	check(not window.labels_button.button_pressed and not window.part_labels["U_DEC"].node.visible and not window.part_labels["U_BOT"].node.visible,
		"part labels toggle is off by default")
	var u_dec_center: Vector3 = window.part_boxes["U_DEC"].collision.global_position
	var u_bot_center: Vector3 = window.part_boxes["U_BOT"].collision.global_position
	window._pick(window.camera.unproject_position(u_bot_center))
	check(window.selected_part == "", "a click from above cannot pick an underside part body through the board")
	window._pick(window.camera.unproject_position(u_dec_center))
	check(window.selected_part == "U_DEC" and selected_summary.text.contains("74HC138 · spine loader chip select")
		and selected_summary.text.contains("rotation 90°"), "fallback-mesh part body is clickable and reports its label and rotation")
	window.labels_button.button_pressed = true
	check(window.part_labels["U_DEC"].node.visible and not window.part_labels["U_BOT"].node.visible,
		"Labels toggle shows top-side part IDs and hides underside IDs on the top view")
	window._toggle_face()
	await get_tree().process_frame
	await get_tree().physics_frame
	check(not window.part_labels["U_DEC"].node.visible and window.part_labels["U_BOT"].node.visible,
		"switching to the underside hides top-side part labels and reveals underside labels")
	window._pick(window.camera.unproject_position(u_bot_center))
	check(window.selected_part == "U_BOT" and selected_summary.text.contains("Underside buffer")
		and selected_summary.text.contains("bottom · rotation 180°"), "underside part body is clickable when viewing the underside")
	var args := OS.get_cmdline_user_args()
	var dense_path := args[0] if not args.is_empty() else ""
	if not dense_path.is_empty() and FileAccess.file_exists(dense_path):
		var dense_result := window.open_bundle(dense_path)
		check(dense_result == OK, "dense NanoDC fixture opens: " + window.last_error)
		check(window.pin_nodes.size() > 900, "dense NanoDC terminals are fully instantiated")
		check(window.destination_list.item_count > 900, "large terminal index remains a single scrollable control")
		# Start on a nonzero socket. Both navigations must retain physical pin 1.
		var index := 0
		for i in window.bundle.boards.size():
			if window.bundle.boards[i].id == "backplane":
				index = i
		window._on_board_changed(index)
		window._select_pin("BLADE3", "1")
		var spine := -1
		for i in window.list_records.size():
			if window.list_records[i].get("board") == "spine8":
				spine = i
		check(spine >= 0, "BLADE3 exposes its spine loom")
		if spine >= 0:
			window._on_list_selected(spine)
			check(window.current_board.id == "spine8" and window.selected_part == "J3" and window.selected_pin == "1", "loom opens its exact spine endpoint")
			window._on_list_selected(0)
			check(window.selected_part == "BLADE3", "reverse trace preserves slot")
			window._on_list_selected(0)
			check(window.selected_part == "J_RIB" and window.selected_pin == "1" and window.trace_slot == 3, "mating blade dock preserves contact identity")

	window.free()
	DirAccess.remove_absolute(path)
	if failures.is_empty():
		print("COMPUTWIN_PCB_VIEW_TEST_PASS %d assertions" % assertions)
		get_tree().quit(0)
	else:
		push_error("%d / %d PCB-view assertions failed" % [failures.size(), assertions])
		get_tree().quit(1)
