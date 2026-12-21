extends SceneTree

var failures: Array[String] = []
var assertions := 0
var app: Node3D

func _initialize() -> void:
	_run.call_deferred()

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func mouse_button(point: Vector2, button: MouseButton, pressed: bool, twice := false, shift := false, factor := 1.0) -> void:
	var event := InputEventMouseButton.new()
	event.position = point
	event.button_index = button
	event.pressed = pressed
	event.double_click = twice
	event.shift_pressed = shift
	event.factor = factor
	root.push_input(event, true)

func motion(point: Vector2, relative := Vector2.ZERO, shift := false) -> void:
	var event := InputEventMouseMotion.new()
	event.position = point
	event.relative = relative
	event.shift_pressed = shift
	root.push_input(event, true)

func click(point: Vector2, twice := false, shift := false) -> void:
	motion(point)
	mouse_button(point, MOUSE_BUTTON_LEFT, true, twice, shift)
	mouse_button(point, MOUSE_BUTTON_LEFT, false, false, shift)

func scroll(point: Vector2, delta: Vector2) -> void:
	motion(point)
	var event := InputEventPanGesture.new()
	event.position = point
	event.delta = delta
	root.push_input(event, true)

func reset_camera() -> void:
	app.camera.goal_yaw = 0
	app.camera.yaw = 0
	app.camera.goal_pitch = 0
	app.camera.pitch = 0
	app.camera.frame(app.model.bounds.grow(1), true)
	app._clear_selection()

func _run() -> void:
	app = load("res://main.tscn").instantiate()
	root.add_child(app)
	app.camera.set_process(false)
	app.busy_panel.hide()
	var layout := {
		"racks": [{"id": "rack/exact", "x": 0, "y": 0, "z": 0, "width": 0.6, "height": 2.2, "depth": 1}],
		"devices": [{"path": "switch/exact", "rack_id": "rack/exact", "name": "Switch", "node_kind": "switch", "x": 0, "y": 1.5, "z": 0, "height_u": 2, "bounds": {"center": {"x": 0, "y": (1.5) + 0.044, "z": 0}, "size": {"x": 0.4826, "y": 0.088, "z": 0.75}}}],
		"panels": [{"id": "panel/exact", "rack_id": "rack/exact", "x": 0, "y": 0.7, "z": 0, "height_u": 2, "bounds": {"center": {"x": 0, "y": (0.7) + 0.044, "z": 0}, "size": {"x": 0.4826, "y": 0.088, "z": 0.08}}}]}
	check(app.model.ingest(layout, layout).is_empty(), "navigation fixture uses valid positioned entities")
	app.scene.show_model(app.model)
	app.fabric_loaded = true
	app.cable_loaded = true
	app._populate_list()
	await process_frame
	await process_frame

	for dimensions in [Vector2i(1440, 900), Vector2i(2560, 1440), Vector2i(1100, 700), Vector2i(1100, 1400)]:
		root.size = dimensions
		await process_frame
		await process_frame
		var visible := root.get_visible_rect()
		check(absf(visible.size.aspect() - Vector2(root.size).aspect()) < 0.002, "viewport fills %s without aspect-ratio bars" % dimensions)
		check(app.root_control.get_rect().is_equal_approx(visible), "UI fills the resized viewport at %s" % dimensions)
		var left: Rect2 = app.items.get_global_rect()
		var right: Rect2 = app.inspector_text.get_global_rect()
		check(left.end.x < right.position.x and visible.encloses(left) and visible.encloses(right), "side panels remain inside the window with room for the scene at %s" % dimensions)
		check(visible.encloses(app.file_menu.get_global_rect()) and visible.encloses(app.view_menu.get_global_rect()), "header controls remain reachable at %s" % dimensions)
		var transform := root.get_final_transform()
		check(absf(transform.x.length() - transform.y.length()) < 0.002, "UI scales uniformly within pixel rounding at %s" % dimensions)

	root.size = Vector2i(1440, 900)
	await process_frame
	await process_frame
	reset_camera()
	var center := root.get_visible_rect().get_center()
	motion(center)
	var pivot: Vector3 = app.camera.goal_pivot
	var distance: float = app.camera.goal_distance
	var yaw: float = app.camera.goal_yaw
	var pitch: float = app.camera.goal_pitch
	mouse_button(center, MOUSE_BUTTON_WHEEL_UP, true)
	check(app.camera.goal_distance < distance, "wheel up zooms in")
	var full_step: float = app.camera.goal_distance
	mouse_button(center, MOUSE_BUTTON_WHEEL_DOWN, true)
	check(is_equal_approx(app.camera.goal_distance, distance), "wheel down reverses a zoom step")
	mouse_button(center, MOUSE_BUTTON_WHEEL_UP, true, false, false, 0.25)
	check(app.camera.goal_distance > full_step and app.camera.goal_distance < distance, "precise wheel honors fractional scroll distance")
	app.camera.goal_distance = distance
	mouse_button(center, MOUSE_BUTTON_WHEEL_UP, true, false, false, 0)
	check(app.camera.goal_distance < distance, "wheel devices without a factor still zoom")
	app.camera.goal_distance = distance
	scroll(center, Vector2(0.4, -1))
	check(app.camera.goal_distance < distance, "macOS upward scroll gesture zooms in")
	scroll(center, Vector2(-0.4, 1))
	check(is_equal_approx(app.camera.goal_distance, distance), "macOS downward scroll gesture reverses zoom")
	scroll(center, Vector2(2, 0))
	check(is_equal_approx(app.camera.goal_distance, distance), "horizontal scrolling does not move the camera")
	check(app.camera.goal_pivot.is_equal_approx(pivot), "scrolling never translates the orbit pivot")
	check(app.camera.goal_yaw == yaw and app.camera.goal_pitch == pitch, "scrolling preserves orbit angles")
	app.camera.goal_pivot = pivot
	var magnify := InputEventMagnifyGesture.new()
	magnify.position = center
	magnify.factor = 1.2
	root.push_input(magnify, true)
	check(app.camera.goal_distance < distance and app.camera.goal_pivot.is_equal_approx(pivot), "pinch zoom preserves the pivot")
	app.camera.goal_distance = 0.12
	scroll(center, Vector2(0, -100))
	check(is_equal_approx(app.camera.goal_distance, 0.12), "scroll zoom respects its near limit")
	app.camera.goal_distance = 10000
	scroll(center, Vector2(0, 100))
	check(is_equal_approx(app.camera.goal_distance, 10000), "scroll zoom respects its far limit")

	reset_camera()
	pivot = app.camera.goal_pivot
	distance = app.camera.goal_distance
	mouse_button(center, MOUSE_BUTTON_LEFT, true)
	motion(center + Vector2(30, 12), Vector2(30, 12))
	mouse_button(center + Vector2(30, 12), MOUSE_BUTTON_LEFT, false)
	check(app.camera.goal_yaw != 0 and app.camera.goal_pitch != 0, "plain drag rotates the camera")
	check(app.camera.goal_pivot.is_equal_approx(pivot) and app.camera.goal_distance == distance, "orbit drag preserves pivot and distance")
	check(app.selected_id.is_empty(), "orbit drag does not select on release")
	reset_camera()
	mouse_button(center, MOUSE_BUTTON_LEFT, true, false, true)
	motion(center + Vector2(30, 12), Vector2(30, 12), true)
	mouse_button(center + Vector2(30, 12), MOUSE_BUTTON_LEFT, false, false, true)
	check(not app.camera.goal_pivot.is_equal_approx(pivot), "Shift-drag translates the camera")
	check(app.camera.goal_yaw == 0 and app.camera.goal_pitch == 0 and app.camera.goal_distance == distance, "Shift-drag preserves orbit angles and distance")
	check(app.selected_id.is_empty(), "Shift-drag does not select on release")

	for id in ["rack/exact", "switch/exact", "panel/exact"]:
		reset_camera()
		var box: AABB = app.model.entities[id].box
		var point: Vector2 = app.workspace.viewport_container.global_position + app.camera.unproject_position(box.get_center())
		pivot = app.camera.goal_pivot
		distance = app.camera.goal_distance
		click(point)
		check(app.selected_id == id, "single click selects exact component %s" % id)
		check(app.camera.goal_pivot.is_equal_approx(pivot) and app.camera.goal_distance == distance, "single click leaves the view unchanged for %s" % id)
		click(point, true)
		check(app.selected_id == id, "double click keeps the clicked component selected: %s" % id)
		check(app.camera.goal_pivot.is_equal_approx(box.get_center()) and app.camera.goal_distance < distance, "double click frames clicked component %s" % id)
		check(not app.camera.dragging, "double-click release ends the interaction")

	reset_camera()
	distance = app.camera.goal_distance
	pivot = app.camera.goal_pivot
	app._select_entity("switch/exact")
	click(Vector2(400, 130), true)
	check(app.selected_id.is_empty() and app.camera.goal_distance == distance and app.camera.goal_pivot.is_equal_approx(pivot), "double clicking empty space does not focus the previous selection")
	var switch_box: AABB = app.model.entities["switch/exact"].box
	click(app.workspace.viewport_container.global_position + app.camera.unproject_position(switch_box.get_center()), true, true)
	check(app.camera.goal_distance == distance and app.camera.goal_pivot.is_equal_approx(pivot), "Shift-double-click does not focus while panning")
	reset_camera()
	var ui_point: Vector2 = app.search.get_global_rect().get_center()
	scroll(ui_point, Vector2(0, -1))
	mouse_button(ui_point, MOUSE_BUTTON_WHEEL_UP, true)
	click(ui_point, true)
	check(app.camera.goal_distance == distance and app.camera.goal_pivot.is_equal_approx(pivot), "scrolls and double clicks over UI controls leave the camera alone")

	reset_camera()
	motion(center)
	mouse_button(center, MOUSE_BUTTON_LEFT, true)
	motion(ui_point, ui_point - center)
	mouse_button(ui_point, MOUSE_BUTTON_LEFT, false)
	motion(center, center - ui_point)
	check(not app.camera.dragging and app.camera.goal_yaw == 0, "a drag released over the sidebar cannot keep rotating the scene")
	app.items.item_activated.emit(app.row_ids.find("switch/exact"))
	check(app.selected_id == "switch/exact" and app.camera.goal_pivot.is_equal_approx(switch_box.get_center()), "inventory activation still selects and focuses")

	app.queue_free()
	await process_frame
	if failures.is_empty():
		print("COMPUTWIN_DESKTOP_NAVIGATION_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d navigation assertions failed" % [failures.size(), assertions])
		quit(1)
