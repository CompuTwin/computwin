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

func frames() -> void:
	for index in 4: await process_frame

func command(key: Key, shift := false, alt := false) -> void:
	var event := InputEventKey.new()
	event.keycode = key
	event.pressed = true
	event.command_or_control_autoremap = true
	event.shift_pressed = shift
	event.alt_pressed = alt
	root.push_input(event, true)

func plain_key(key: Key, shift := false, echo := false) -> void:
	var event := InputEventKey.new()
	event.keycode = key
	event.unicode = key + 32 if key >= KEY_A and key <= KEY_Z else key if key >= KEY_0 and key <= KEY_9 else 0
	event.pressed = true
	event.shift_pressed = shift
	event.echo = echo
	root.push_input(event, true)

func menu_index(popup: PopupMenu, label: String) -> int:
	for index in popup.item_count:
		if popup.get_item_text(index) == label: return index
	return -1

func test_menu_commands(app: Node) -> void:
	var view: PopupMenu = app.view_menu.get_popup()
	var modifier := KEY_MASK_META if OS.get_name() == "macOS" else KEY_MASK_CTRL
	var shortcuts := {"All cable runs": KEY_C, "Focus selection": KEY_F, "Reset view": KEY_HOME,
		"Front": KEY_1, "Top": KEY_2, "Clear selection": KEY_ESCAPE,
		"Search Explorer": modifier | KEY_F, "Mouse and keyboard controls": KEY_F1}
	for label in shortcuts:
		var index := menu_index(view, label)
		check(index >= 0, "View contains %s" % label)
		if index >= 0: check(view.get_item_accelerator(index) == shortcuts[label], "%s displays its working shortcut" % label)
	check(app.file_menu.get_popup().get_item_accelerator(1) == (modifier | KEY_R), "Reload engine data shows Cmd/Ctrl+R")
	for menu in app.root_control.find_children("*", "MenuButton", true, false):
		check(menu.text != "Camera", "Camera actions no longer occupy a separate surface row")
	app.search.release_focus()
	app.cable_loaded = true
	plain_key(KEY_C)
	await frames()
	check(app.display_cables, "C enables cable runs")
	var cable_index := menu_index(view, "All cable runs")
	if cable_index >= 0:
		check(view.is_item_checked(cable_index), "Cable menu check follows the keyboard toggle")
		view.id_pressed.emit(view.get_item_id(cable_index))
		check(not app.display_cables and not view.is_item_checked(cable_index), "Menu click turns the same cable state off")
	plain_key(KEY_C, true)
	plain_key(KEY_C, false, true)
	command(KEY_C)
	check(not app.display_cables, "Shift+C, key repeat and Cmd/Ctrl+C cannot toggle cable runs")
	app.workspace.toggle_panel("explorer")
	command(KEY_F)
	await frames()
	check(app.workspace.explorer.visible and app.search.has_focus(), "Cmd/Ctrl+F reveals and focuses Explorer search")
	app.search.text = ""
	app.search.grab_focus()
	app._select_entity("switch/exact")
	var pivot: Vector3 = app.camera.goal_pivot
	var pitch: float = app.camera.goal_pitch
	for key in [KEY_C, KEY_F, KEY_1, KEY_2]: plain_key(key)
	check(app.search.text == "cf12", "Scene shortcut keys remain ordinary characters in search")
	check(not app.display_cables and app.camera.goal_pivot == pivot and app.camera.goal_pitch == pitch, "Typing does not toggle cables or change the camera")
	app.search.release_focus()
	plain_key(KEY_F)
	check(app.camera.goal_pivot.is_equal_approx(app.model.entities["switch/exact"].box.get_center()), "F focuses the selected component")
	plain_key(KEY_1)
	check(app.camera.goal_yaw == 0 and app.camera.goal_pitch < 0.1, "1 selects the front camera")
	plain_key(KEY_2)
	check(app.camera.goal_pitch > 1.5, "2 selects the top camera")
	plain_key(KEY_HOME)
	check(app.camera.goal_pivot.is_equal_approx(app.camera.home_bounds.get_center()), "Home restores the scene framing")
	plain_key(KEY_F1)
	check(app.navigation_help.visible, "F1 opens the shortcut reference")
	plain_key(KEY_C)
	check(not app.display_cables, "A modal dialog blocks scene shortcuts")
	app.navigation_help.hide()
	await frames()
	plain_key(KEY_ESCAPE)
	check(app.selected_id.is_empty(), "Escape clears selection")
	app.workspace.reset_layout()

func finish(app: Node) -> void:
	app.queue_free()
	await process_frame
	if failures.is_empty():
		print("COMPUTWIN_DESKTOP_WORKSPACE_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d workspace assertions failed" % [failures.size(), assertions])
		quit(1)

func _run() -> void:
	var app = load("res://main.tscn").instantiate()
	root.add_child(app)
	await frames()
	var workspace = app.root_control.find_child("Workspace", true, false)
	check(workspace != null, "Explorer, viewport and Inspector must share a real three-pane workspace")
	if workspace == null:
		await finish(app)
		return
	var filters := ",".join(app.file_dialog.filters)
	check(filters.contains("*.v") and filters.contains("*.json"), "file picker accepts Verilog designs and JSON design projects")
	app._show_welcome()
	check(app.busy_body.text.contains("Verilog") and app.busy_body.text.contains("design.json"), "onboarding identifies the production design entrypoints")
	check(not app.busy_body.text.contains("intent") and not app.busy_body.text.contains("YAML"), "onboarding does not advertise retired intent authoring")
	app.busy_panel.hide()
	app.camera.set_process(false)
	var layout := {"racks": [{"id": "rack/exact", "row": "ROW_1", "hall_id": "hall/exact", "x": 0, "y": 0, "z": 0, "width": 0.6, "height": 2.2, "depth": 1}],
		"devices": [{"path": "switch/exact", "name": "Leaf", "rack_id": "rack/exact", "device_type": "switch", "node_kind": "switch", "tier": "leaf", "x": 0, "y": 1.5, "z": 0, "height_u": 2, "bounds": {"center": {"x": 0, "y": (1.5) + 0.044, "z": 0}, "size": {"x": 0.4826, "y": 0.088, "z": 0.75}}, "num_ports": 64}], "panels": []}
	check(app.model.ingest(layout, layout).is_empty(), "workspace fixture has exact valid geometry")
	app.scene.show_model(app.model)
	app.fabric_loaded = true
	app.cable_loaded = true
	app._populate_list()
	app._select_entity("switch/exact")
	app.search.text = "Leaf"
	var detail: String = app.inspector_text.text
	var pivot: Vector3 = app.camera.goal_pivot
	check(app.camera.get_viewport() == workspace.viewport, "camera renders into the center pane, not behind the sidebars")
	check(not detail.contains("Node Kind") and not detail.contains("Position · meters"), "default Inspector omits redundant type and raw placement")
	check(detail.contains("64") and detail.contains("2U"), "default Inspector retains actionable port and rack-height facts")
	app._meta_clicked("properties")
	check(app.inspector_text.text.contains("switch/exact") and app.inspector_text.text.contains("Position · meters"), "exact identity and position remain available by disclosure")
	app._meta_clicked("properties")
	check(app.inspector_text.text == detail, "closing metadata restores the compact Inspector")

	for dimensions in [Vector2i(1440, 900), Vector2i(2560, 1440), Vector2i(1100, 700), Vector2i(1100, 1400)]:
		root.size = dimensions
		await frames()
		var bounds := root.get_visible_rect()
		var left: Rect2 = workspace.explorer.get_global_rect()
		var center: Rect2 = workspace.viewport_container.get_global_rect()
		var right: Rect2 = workspace.inspector.get_global_rect()
		check(bounds.encloses(left) and bounds.encloses(center) and bounds.encloses(right), "all panes stay in %s" % dimensions)
		check(left.end.x <= center.position.x and center.end.x <= right.position.x, "panes never overlay the rendered scene at %s" % dimensions)
		check(is_equal_approx(center.position.y, left.position.y) and is_equal_approx(center.size.y, left.size.y), "viewport reclaims the removed toolbar height at %s" % dimensions)
		check(absf(left.size.x - 240) < 2 and absf(right.size.x - 280) < 2, "default sidebars retain their widths in logical units at %s" % dimensions)
		check(bounds.encloses(app.file_menu.get_global_rect()) and bounds.encloses(app.inspector_toggle.get_global_rect()), "file menu and sidebar recovery controls stay reachable at %s" % dimensions)

	root.size = Vector2i(1440, 900)
	await frames()
	var initial: float = workspace.viewport_container.size.x
	command(KEY_B)
	await frames()
	check(not workspace.explorer.visible and workspace.inspector.visible, "Cmd/Ctrl+B hides only Explorer")
	check(workspace.viewport_container.size.x > initial + 200, "hiding Explorer expands the actual viewport")
	check(app.search.text == "Leaf" and app.selected_id == "switch/exact" and app.inspector_text.text == detail, "hide preserves query, exact selection and Inspector content")
	check(app.camera.goal_pivot == pivot, "hiding panels does not move the camera pivot")
	command(KEY_B, false, true)
	await frames()
	check(not workspace.explorer.visible and not workspace.inspector.visible, "Cmd/Ctrl+Alt+B hides Inspector independently")
	check(workspace.viewport_container.size.x > initial + 500, "both hidden sidebars return their width to the viewport")
	app.explorer_toggle.pressed.emit()
	await frames()
	check(workspace.explorer.visible and not workspace.inspector.visible, "toolbar restores a hidden sidebar")
	command(KEY_B, true)
	await frames()
	check(not workspace.explorer.visible and not workspace.inspector.visible, "viewport-only shortcut hides both panes")
	command(KEY_B, true)
	await frames()
	check(workspace.explorer.visible and not workspace.inspector.visible, "leaving viewport-only restores the prior visibility pair")
	workspace.reset_layout()
	await frames()
	check(workspace.explorer.visible and workspace.inspector.visible, "Reset layout always restores both panes")

	workspace.split_offset += 45
	workspace.inspector_split.split_offset -= 35
	await frames()
	var resized_left: float = workspace.explorer.size.x
	var resized_right: float = workspace.inspector.size.x
	check(resized_left > 275 and resized_right > 305, "both splitters resize the side panes")
	workspace.toggle_panel("explorer")
	await frames()
	workspace.toggle_panel("explorer")
	await frames()
	check(is_equal_approx(workspace.explorer.size.x, resized_left), "sidebar width survives hiding and restoring")
	var saved := "user://workspace-test-%d.cfg" % OS.get_process_id()
	workspace.toggle_panel("inspector")
	await frames()
	check(workspace.save_layout(saved) == OK, "layout can be saved")
	workspace.reset_layout()
	await frames()
	check(workspace.restore_layout(saved) == OK, "layout can be restored")
	await frames()
	check(workspace.explorer.visible and not workspace.inspector.visible and is_equal_approx(workspace.explorer.size.x, resized_left), "persisted visibility and width restored together")
	DirAccess.remove_absolute(saved)
	workspace.reset_layout()
	await frames()
	# Use root-window input, so these checks catch incorrect SubViewport mapping.
	for visibility in [Vector2i.ONE, Vector2i(0, 1), Vector2i(1, 0), Vector2i.ZERO]:
		workspace.explorer.visible = bool(visibility.x)
		workspace.inspector.visible = bool(visibility.y)
		await frames()
		app.camera.goal_yaw = 0
		app.camera.yaw = 0
		app.camera.goal_pitch = 0
		app.camera.pitch = 0
		app.camera.frame(app.model.bounds.grow(1), true)
		app._clear_selection()
		var box: AABB = app.model.entities["switch/exact"].box
		var point: Vector2 = workspace.viewport_container.global_position + app.camera.unproject_position(box.get_center())
		var motion := InputEventMouseMotion.new()
		motion.position = point
		root.push_input(motion, true)
		var click := InputEventMouseButton.new()
		click.position = point
		click.button_index = MOUSE_BUTTON_LEFT
		click.pressed = true
		click.double_click = true
		root.push_input(click, true)
		click = click.duplicate()
		click.pressed = false
		root.push_input(click, true)
		check(app.selected_id == "switch/exact" and app.camera.goal_pivot.is_equal_approx(box.get_center()), "root-window picking and focus map into viewport with panels %s" % visibility)
		var zoom_before: float = app.camera.goal_distance
		var wheel := InputEventMouseButton.new()
		wheel.position = point
		wheel.button_index = MOUSE_BUTTON_WHEEL_UP
		wheel.pressed = true
		root.push_input(wheel, true)
		check(app.camera.goal_distance < zoom_before, "zoom stays usable with panels %s" % visibility)
	workspace.reset_layout()
	await frames()
	check(not app.filter_box.visible, "secondary hall/rack controls start collapsed")
	app.filter_button.pressed.emit()
	check(app.filter_box.visible, "filters remain one click away")
	await test_menu_commands(app)
	app.model.entities["switch/exact"].diagram = true
	app.model.entities["switch/exact"].data.position_kind = "diagram"
	app._select_entity("switch/exact")
	app._meta_clicked("properties")
	check(app.inspector_text.text.contains("Diagram position") and not app.inspector_text.text.contains("Position · meters"), "diagram property disclosure is not physical placement")
	app.model.racks["rack/exact"].diagram = true
	app.tab = "devices"
	app.selected_hall = "*"
	app.selected_rack = ""
	app._overview()
	check(app.inspector_text.text.contains("1 diagram rack") and app.inspector_text.text.contains("0 positioned racks"), "diagram racks do not count as physically positioned racks")
	var unplaced := {"path": "unplaced", "name": "Host", "node_kind": "compute", "device_type": "server", "num_ports": 1}
	var no_placement := {"racks": [], "devices": [], "panels": [], "unplaced_devices": [unplaced]}
	check(app.model.ingest({"racks": [], "devices": [unplaced], "panels": []}, no_placement).is_empty(), "unplaced design remains inspectable")
	app._select_entity("unplaced")
	app._meta_clicked("properties")
	check(app.inspector_text.text.contains("Physical placement unavailable") and not app.inspector_text.text.contains("X 0.000"), "unplaced disclosure does not invent origin coordinates")
	await test_pcb_workspace(app)
	await finish(app)

func test_pcb_workspace(app: Node) -> void:
	var board := {"id":"blade","title":"Compute blade","widthMm":40,"heightMm":60,"pitchMm":2.54,
		"parts":[{"id":"U1","label":"Module","kind":"cmod","xMm":10,"yMm":10,
		"widthMm":15,"heightMm":20,"pins":[{"name":"P1","net":"DATA","xMm":12,"yMm":12}]}],
		"nets":{"DATA":[["U1","P1"]]}}
	var spine: Dictionary = board.duplicate(true)
	spine.id = "spine"
	spine.title = "Spine"
	var file := FileAccess.create_temp(FileAccess.WRITE, "workspace-pcb", ".pcb.json")
	var path := file.get_path_absolute()
	file.store_string(JSON.stringify({"format":"computwin.pcb-view.v1","boards":[board, spine]}))
	file.close()
	var previous_selection: String = app.selected_id
	app.pcb_file_dialog.file_selected.emit(path)
	await frames()
	var view: Variant = app.get("pcb_view")
	check(is_instance_valid(view) and view is Control and app.workspace.center.is_ancestor_of(view),
		"File > Open PCB mounts the canvas in the main workspace")
	if not is_instance_valid(view):
		DirAccess.remove_absolute(path)
		return
	check(app.workspace.inspector.is_ancestor_of(view.sidebar) and view.sidebar.is_visible_in_tree(),
		"the main inspector owns the PCB terminal details")
	check(not app.workspace.viewport_container.is_visible_in_tree() and not app.busy_panel.is_visible_in_tree(),
		"fabric viewport and welcome panel give way to the board")
	var before_scroll: float = view.camera_distance
	var scroll := InputEventPanGesture.new()
	scroll.position = view.viewport_host.get_global_rect().get_center()
	scroll.delta = Vector2(0, -0.5)
	root.push_input(scroll, true)
	check(view.camera_distance < before_scroll, "two-finger scroll up over the PCB zooms in")
	scroll = scroll.duplicate()
	scroll.delta.y = 0.5
	root.push_input(scroll, true)
	check(is_equal_approx(view.camera_distance, before_scroll), "two-finger scroll down reverses the zoom")
	scroll = scroll.duplicate()
	scroll.position = view.destination_list.get_global_rect().get_center()
	root.push_input(scroll, true)
	check(is_equal_approx(view.camera_distance, before_scroll), "scrolling the terminal list leaves the PCB zoom in place")
	var explorer_list: ItemList
	for list in app.workspace.explorer.find_children("*", "ItemList", true, false):
		if list.is_visible_in_tree() and list.item_count == 2:
			explorer_list = list
	check(explorer_list != null, "board layouts appear in the main Explorer")
	if explorer_list:
		explorer_list.item_selected.emit(1)
		check(view.current_board.id == "spine", "Explorer opens the selected board")
	app.workspace.toggle_viewport_only()
	await frames()
	check(view.viewport_host.is_visible_in_tree() and view.board_select.is_visible_in_tree()
		and not view.sidebar.is_visible_in_tree(), "viewport-only PCB retains layout navigation")
	app.workspace.toggle_viewport_only()
	await frames()
	await physics_frame
	var pad: Node3D = view.pin_nodes["U1\u001fP1"].top
	var screen: Vector2 = view.viewport_host.global_position + view.camera.unproject_position(pad.global_position)
	var click := InputEventMouseButton.new()
	click.position = screen
	click.button_index = MOUSE_BUTTON_LEFT
	click.pressed = true
	root.push_input(click, true)
	click = click.duplicate()
	click.pressed = false
	root.push_input(click, true)
	check(view.sidebar.get_node("SelectedSummary").text.contains("Net DATA"),
		"pin selection populates the right-hand inspector")
	check(app.pcb_subtitle_label.text == "Spine", "main header follows the layout selection")
	command(KEY_F)
	await frames()
	check(view.filter_edit.has_focus(), "Cmd/Ctrl+F searches terminals in the active inspector")
	view.filter_edit.release_focus()
	app._set_status("Fabric refresh complete")
	check(not app.status_label.is_visible_in_tree() and app.pcb_status_label.is_visible_in_tree(),
		"fabric updates stay behind the active board workspace")
	app._open_pcb_bundle(path, "unknown-layout")
	await frames()
	check(app.pcb_view == view and view.selected_net == "DATA" and view.current_board.id == "spine",
		"failed replacement preserves the active PCB and pin")
	app._open_pcb_bundle(path, "blade")
	await frames()
	check(app.pcb_view.current_board.id == "blade", "opening another layout replaces the active board")
	var popup: PopupMenu = app.file_menu.get_popup()
	var close_index := -1
	for index in popup.item_count:
		if popup.get_item_text(index).begins_with("Close PCB"):
			close_index = index
	check(close_index >= 0, "File menu can return to the fabric workspace")
	if close_index >= 0:
		popup.id_pressed.emit(popup.get_item_id(close_index))
		await frames()
		check(app.workspace.viewport_container.is_visible_in_tree() and app.selected_id == previous_selection,
			"closing a PCB restores the prior fabric scene and selection")
		check(app.status_label.is_visible_in_tree() and app.status_label.text == "Fabric refresh complete",
			"restored fabric shows the latest engine status")
	DirAccess.remove_absolute(path)
