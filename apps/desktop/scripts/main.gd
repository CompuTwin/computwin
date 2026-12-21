extends Node3D

const PCB_VIEW_WINDOW_SCRIPT = preload("res://scripts/pcb_view_window.gd")

const MAX_LIST_ROWS := 600
const MAX_CABLE_GUIDES := 2000
const CABLE_REQUEST_BATCH := 512
const ACCENT := Color("8bdfdc")
const MUTED := Color("8da3b5")
enum ViewAction { EXPLORER, INSPECTOR, VIEWPORT_ONLY, RESET_LAYOUT, CONTROLS,
	CABLE_RUNS, FOCUS, RESET_VIEW, FRONT, TOP, CLEAR_SELECTION, SEARCH }

var api := CompuTwinAPI.new()
var model := CompuTwinModel.new()
var scene := CompuTwinScene.new()
var camera := CompuTwinCamera.new()
var ui := CanvasLayer.new()
var root_control := Control.new()
var title_label: Label
var subtitle_label: Label
var status_label: Label
var pcb_subtitle_label: Label
var pcb_status_label: Label
var scope_label: Label
var count_label: Label
var inspector_title: Label
var inspector_kind: Label
var inspector_text: RichTextLabel
var selection_cable_label: Label
var items: ItemList
var search: LineEdit
var hall_select: OptionButton
var rack_select: OptionButton
var can_focus := false
var inspect_button: Button
var simulate_button: Button
var workspace: CompuTwinWorkspace
var file_menu: MenuButton
var view_menu: MenuButton
var explorer_toggle: Button
var inspector_toggle: Button
var mode_select: OptionButton
var filter_button: Button
var filter_box: VBoxContainer
var busy_open_button: Button
var busy_retry_button: Button
var navigation_help: AcceptDialog
var hierarchy_dialog: AcceptDialog
var hierarchy_explorer: VBoxContainer
var properties_expanded := false
var fabric_overlay := Control.new()
var busy_panel: PanelContainer
var busy_title: Label
var busy_body: Label
var busy_progress: ProgressBar
var file_dialog := FileDialog.new()
var pcb_file_dialog := FileDialog.new()
var pcb_view: CompuTwinPcbViewWindow
var fabric_explorer_content: Control
var fabric_inspector_content: Control
var pcb_view_id := ""
var pcb_override := ""
var tab := "inventory"
var row_ids: Array[String] = []
var selected_id := ""
var selected_kind := ""
var selected_hall := "*"
var selected_rack := ""
var fabric_loaded := false
var cable_loaded := false
var cable_loading := false
var logical: Dictionary = {}
var drift: Dictionary = {}
var lane_errors: Dictionary = {}
var display_cables := false
var displayed_cable_ids: Array[String] = []
var selected_cable_ids: Array[String] = []
var selection_cable_generation := 0
var generation := 0
var guide_generation := 0
var cable_load_generation := -1
var detail_generation := 0
var capture_path := ""
var capture_entity := ""
var capture_guides := false
var capture_detail := false
var smoke_test := false
var owned_pid := -1
var engine_stdio: FileAccess
var engine_stderr: FileAccess
var engine_log := ""
var session_path := ""
var backend_override := ""
var input_override := ""
var startup_time := 0
var engine_timer := Timer.new()
var faceplate_dialog: AcceptDialog
var pending_open := ""
var startup_error := ""
var design_path := ""
var editor_session_path := ""
var editor_session: CompuTwinEditorSession
var web_bridge: CompuTwinWebBridge
var web_generation := -1
# Path following (RT-ARCH-819 stage a). The engine answers every path query; these hold the query
# and the last answer for drawing.
var path_from := ""
var path_to := ""
var path_from_entity := ""
var path_to_entity := ""
var path_alternative := 0
var path_fail_scopes: Array[String] = []
var path_fail_cables: Array[String] = []
var path_response: Dictionary = {}
var path_refusal := ""
var path_generation := 0
var path_cable_ids: Array[String] = []
var path_entity_ids: Array[String] = []
var path_actions: HBoxContainer
var port_owner := ""
var path_from_button: Button
var path_to_button: Button
var port_select: OptionButton
var path_panel: VBoxContainer
var path_summary: Label
var path_totals: Label
var path_list: ItemList
var path_alt_label: Label
var path_prev_button: Button
var path_next_button: Button
var path_fail_button: Button
var path_clear_button: Button

func _ready() -> void:
	get_tree().auto_accept_quit = false
	add_child(api)
	_setup_ui()
	_setup_environment()
	camera.picked.connect(_pick)
	camera.activated.connect(_pick.bind(true))
	_parse_arguments()
	_set_design_path(OS.get_environment("COMPUTWIN_DESIGN_PATH"))
	if not startup_error.is_empty():
		_show_error("Could not start viewer", startup_error)
		return
	if smoke_test and api.base_url.is_empty() and input_override.is_empty():
		_show_error("No design supplied", "Smoke mode requires --api or --input.")
		return
	if OS.has_feature("web"):
		web_bridge = CompuTwinWebBridge.new()
		api.web_bridge = web_bridge
		web_bridge.state_changed.connect(_web_update)
		add_child(web_bridge)
	elif not editor_session_path.is_empty():
		editor_session = CompuTwinEditorSession.new()
		editor_session.path = editor_session_path
		editor_session.changed.connect(_editor_update)
		editor_session.closed.connect(_editor_closed)
		add_child(editor_session)
	elif not api.base_url.is_empty():
		_load_fabric()
	elif not input_override.is_empty():
		_open_input(input_override)
	else:
		_show_welcome()
	if not pcb_override.is_empty():
		call_deferred("_open_pcb_bundle", pcb_override, pcb_view_id)

func _parse_arguments() -> void:
	var args := OS.get_cmdline_user_args()
	var index := 0
	while index < args.size():
		var flag := args[index]
		if flag in ["--api", "--capture", "--backend", "--input", "--pcb", "--pcb-view", "--capture-entity", "--editor-session"] and index + 1 < args.size():
			index += 1
			match flag:
				"--api":
					var error := api.configure(args[index])
					if not error.is_empty():
						startup_error = error
				"--capture": capture_path = args[index]
				"--backend": backend_override = args[index]
				"--input": input_override = args[index]
				"--pcb": pcb_override = args[index]
				"--pcb-view": pcb_view_id = args[index]
				"--capture-entity": capture_entity = args[index]
				"--editor-session": editor_session_path = args[index]
		elif flag == "--capture-detail":
			capture_detail = true
		elif flag == "--capture-guides":
			capture_guides = true
		elif flag == "--smoke-test":
			smoke_test = true
		index += 1

func _setup_environment() -> void:
	var world := WorldEnvironment.new()
	var environment := Environment.new()
	environment.background_mode = Environment.BG_COLOR
	environment.background_color = Color("17212d")
	environment.ambient_light_source = Environment.AMBIENT_SOURCE_SKY
	var sky := Sky.new()
	var sky_material := ProceduralSkyMaterial.new()
	sky_material.sky_top_color = Color("8fabc1")
	sky_material.sky_horizon_color = Color("c0d0db")
	sky_material.ground_bottom_color = Color("2d3f50")
	sky_material.ground_horizon_color = Color("97aebb")
	sky.sky_material = sky_material
	environment.sky = sky
	environment.reflected_light_source = Environment.REFLECTION_SOURCE_SKY
	environment.ambient_light_color = Color("a6c2d6")
	environment.ambient_light_energy = 0.8
	environment.tonemap_mode = Environment.TONE_MAPPER_FILMIC
	environment.ssao_enabled = true
	environment.ssao_radius = 0.3
	environment.ssao_intensity = 1.5
	environment.glow_enabled = true
	environment.glow_intensity = 0.22
	world.environment = environment
	workspace.world.add_child(world)
	var sun := DirectionalLight3D.new()
	sun.rotation_degrees = Vector3(-46, -32, 0)
	sun.light_color = Color("dcebf2")
	sun.light_energy = 1.7
	sun.shadow_enabled = true
	sun.directional_shadow_mode = DirectionalLight3D.SHADOW_PARALLEL_4_SPLITS
	sun.directional_shadow_max_distance = 100
	workspace.world.add_child(sun)
	var fill := DirectionalLight3D.new()
	fill.rotation_degrees = Vector3(-25, 135, 0)
	fill.light_color = Color("81cbd6")
	fill.light_energy = 1.0
	workspace.world.add_child(fill)

func _setup_ui() -> void:
	add_child(ui)
	ui.add_child(root_control)
	root_control.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root_control.mouse_filter = Control.MOUSE_FILTER_IGNORE
	root_control.theme = _theme()
	var header := _panel(root_control, Color("131e29"))
	_dock_style(header, 12, 4)
	header.set_anchors_and_offsets_preset(Control.PRESET_TOP_WIDE)
	header.offset_bottom = 40
	var top := HBoxContainer.new()
	top.add_theme_constant_override("separation", 10)
	header.add_child(top)
	title_label = _label("CompuTwin", 14, Color("e6f0f5"))
	top.add_child(title_label)
	var modifier := KEY_MASK_META if OS.get_name() == "macOS" else KEY_MASK_CTRL
	file_menu = _menu("File", top)
	file_menu.set_disable_shortcuts(true)
	file_menu.get_popup().add_item("Open design…", 0, modifier | KEY_O)
	file_menu.get_popup().add_item("Reload engine data", 1, modifier | KEY_R)
	file_menu.get_popup().set_item_tooltip(1, "Reload the current engine session. Open the saved design again to rebuild it.")
	file_menu.get_popup().add_item("Open PCB assembly…", 2)
	file_menu.get_popup().add_item("Close PCB · Return to fabric", 3)
	file_menu.get_popup().set_item_disabled(3, true)
	file_menu.get_popup().id_pressed.connect(func(id):
		if id == 0: _choose_file()
		elif id == 1: _refresh()
		elif id == 2: _choose_pcb_file()
		elif id == 3: _close_pcb_view())
	view_menu = _menu("View", top)
	view_menu.switch_on_hover = true
	view_menu.set_disable_shortcuts(true)
	var view := view_menu.get_popup()
	view.add_item("Search Explorer", ViewAction.SEARCH, modifier | KEY_F)
	view.add_check_item("All cable runs", ViewAction.CABLE_RUNS, KEY_C)
	view.set_item_tooltip(view.get_item_index(ViewAction.CABLE_RUNS), "Show runs in the current scope. Selecting a device always highlights its connected cables.")
	view.add_separator()
	view.add_item("Focus selection", ViewAction.FOCUS, KEY_F)
	view.add_item("Reset view", ViewAction.RESET_VIEW, KEY_HOME)
	view.add_item("Front", ViewAction.FRONT, KEY_1)
	view.add_item("Top", ViewAction.TOP, KEY_2)
	view.add_item("Clear selection", ViewAction.CLEAR_SELECTION, KEY_ESCAPE)
	view.add_separator()
	view.add_check_item("Explorer", ViewAction.EXPLORER, modifier | KEY_B)
	view.add_check_item("Inspector", ViewAction.INSPECTOR, modifier | KEY_MASK_ALT | KEY_B)
	view.add_check_item("Viewport only", ViewAction.VIEWPORT_ONLY, modifier | KEY_MASK_SHIFT | KEY_B)
	view.add_item("Reset layout", ViewAction.RESET_LAYOUT)
	view.add_separator()
	view.add_item("Mouse and keyboard controls", ViewAction.CONTROLS, KEY_F1)
	view.id_pressed.connect(_view_action)
	view.about_to_popup.connect(_sync_view_controls)
	subtitle_label = _label("No design open", 12, MUTED)
	subtitle_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	subtitle_label.text_overrun_behavior = TextServer.OVERRUN_TRIM_ELLIPSIS
	top.add_child(subtitle_label)
	pcb_subtitle_label = _label("PCB assembly", 12, MUTED)
	pcb_subtitle_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	pcb_subtitle_label.text_overrun_behavior = TextServer.OVERRUN_TRIM_ELLIPSIS
	pcb_subtitle_label.hide()
	top.add_child(pcb_subtitle_label)
	explorer_toggle = _button("", func(): workspace.toggle_panel("explorer"))
	explorer_toggle.icon = preload("res://assets/icons/sidebar-left.svg")
	explorer_toggle.toggle_mode = true
	explorer_toggle.tooltip_text = "Toggle Explorer · Cmd/Ctrl+B"
	top.add_child(explorer_toggle)
	inspector_toggle = _button("", func(): workspace.toggle_panel("inspector"))
	inspector_toggle.icon = preload("res://assets/icons/sidebar-right.svg")
	inspector_toggle.toggle_mode = true
	inspector_toggle.tooltip_text = "Toggle Inspector · Cmd/Ctrl+Alt+B"
	top.add_child(inspector_toggle)

	workspace = CompuTwinWorkspace.new()
	root_control.add_child(workspace)
	workspace.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	workspace.offset_top = 40
	workspace.offset_bottom = -24
	_dock_style(workspace.explorer, 10, 8)
	_dock_style(workspace.inspector, 12, 8)
	workspace.layout_changed.connect(_sync_layout_controls)
	_sync_layout_controls()
	workspace.world.add_child(scene)
	workspace.world.add_child(camera)

	var left := VBoxContainer.new()
	fabric_explorer_content = left
	left.add_theme_constant_override("separation", 8)
	workspace.explorer.add_child(left)
	var explorer_heading := HBoxContainer.new()
	left.add_child(explorer_heading)
	var explorer_label := _label("EXPLORER", 11, MUTED)
	explorer_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	explorer_heading.add_child(explorer_label)
	var close_left := _button("×", func(): workspace.toggle_panel("explorer"))
	close_left.tooltip_text = "Hide Explorer"
	close_left.flat = true
	explorer_heading.add_child(close_left)
	mode_select = OptionButton.new()
	mode_select.fit_to_longest_item = false
	for mode in ["inventory", "cables", "logical", "drift"]:
		mode_select.add_item(mode.capitalize())
	mode_select.item_selected.connect(func(index): _change_tab(["inventory", "cables", "logical", "drift"][index]))
	left.add_child(mode_select)
	left.add_child(_button("Modeled hierarchy", _open_hierarchy))
	hierarchy_dialog = AcceptDialog.new()
	hierarchy_dialog.title = "Modeled hierarchy · geometry unknown"
	hierarchy_dialog.min_size = Vector2i(720, 520)
	root_control.add_child(hierarchy_dialog)
	hierarchy_explorer = preload("res://scripts/hierarchy_explorer.gd").new()
	hierarchy_dialog.add_child(hierarchy_explorer)
	hierarchy_explorer.chosen.connect(_hierarchy_selected)
	count_label = _label("No design open", 12, MUTED)
	left.add_child(count_label)
	var search_row := HBoxContainer.new()
	left.add_child(search_row)
	search = LineEdit.new()
	search.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	search.placeholder_text = "Search inventory…"
	search.clear_button_enabled = true
	search.text_changed.connect(func(_text): _populate_list())
	search_row.add_child(search)
	filter_button = _button("Filter", _toggle_filters)
	filter_button.toggle_mode = true
	filter_button.tooltip_text = "Filter by hall and rack"
	search_row.add_child(filter_button)
	filter_box = VBoxContainer.new()
	filter_box.hide()
	left.add_child(filter_box)
	hall_select = OptionButton.new()
	hall_select.fit_to_longest_item = false
	hall_select.clip_text = true
	hall_select.add_item("All halls")
	hall_select.item_selected.connect(_hall_changed)
	filter_box.add_child(hall_select)
	rack_select = OptionButton.new()
	rack_select.fit_to_longest_item = false
	rack_select.clip_text = true
	rack_select.add_item("All racks")
	rack_select.item_selected.connect(_rack_changed)
	filter_box.add_child(rack_select)
	scope_label = _label("", 11, MUTED)
	scope_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	left.add_child(scope_label)
	items = ItemList.new()
	items.size_flags_vertical = Control.SIZE_EXPAND_FILL
	items.allow_reselect = true
	items.fixed_icon_size = Vector2i(16, 16)
	items.item_selected.connect(_list_selected)
	items.item_activated.connect(func(index): _list_selected(index); _focus_selection())
	left.add_child(items)

	var right := VBoxContainer.new()
	fabric_inspector_content = right
	right.add_theme_constant_override("separation", 8)
	workspace.inspector.add_child(right)
	var inspector_heading := HBoxContainer.new()
	right.add_child(inspector_heading)
	inspector_kind = _label("DESIGN", 11, MUTED)
	inspector_kind.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	inspector_heading.add_child(inspector_kind)
	var close_right := _button("×", func(): workspace.toggle_panel("inspector"))
	close_right.tooltip_text = "Hide Inspector"
	close_right.flat = true
	inspector_heading.add_child(close_right)
	inspector_title = _label("No selection", 17)
	inspector_title.text_overrun_behavior = TextServer.OVERRUN_TRIM_ELLIPSIS
	inspector_title.clip_text = true
	right.add_child(inspector_title)
	inspect_button = _button("Ports / detail", _inspect_selection)
	inspect_button.disabled = true
	inspect_button.hide()
	right.add_child(inspect_button)
	selection_cable_label = _label("", 12, Color("ffce78"))
	selection_cable_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	selection_cable_label.hide()
	right.add_child(selection_cable_label)
	inspector_text = RichTextLabel.new()
	inspector_text.size_flags_vertical = Control.SIZE_EXPAND_FILL
	inspector_text.bbcode_enabled = true
	inspector_text.selection_enabled = true
	inspector_text.meta_clicked.connect(_meta_clicked)
	path_actions = HBoxContainer.new()
	path_actions.hide()
	right.add_child(path_actions)
	path_from_button = _button("Path from here", func(): _path_endpoint("from"))
	path_from_button.tooltip_text = "Use the chosen port of the selected device as the start of a path"
	path_actions.add_child(path_from_button)
	path_to_button = _button("Path to here", func(): _path_endpoint("to"))
	path_to_button.tooltip_text = "Use the chosen port of the selected device as the end of a path"
	path_actions.add_child(path_to_button)
	port_select = OptionButton.new()
	port_select.fit_to_longest_item = false
	port_select.clip_text = true
	port_select.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	port_select.tooltip_text = "Port of the selected device used as the path endpoint"
	path_actions.add_child(port_select)
	right.add_child(inspector_text)
	path_panel = VBoxContainer.new()
	path_panel.add_theme_constant_override("separation", 4)
	path_panel.hide()
	right.add_child(path_panel)
	var path_heading := HBoxContainer.new()
	path_panel.add_child(path_heading)
	var path_label := _label("PATH", 11, MUTED)
	path_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	path_heading.add_child(path_label)
	path_clear_button = _button("Clear path", _clear_path)
	path_clear_button.tooltip_text = "Clear the path · Escape"
	path_heading.add_child(path_clear_button)
	path_summary = _label("", 12, Color("ffce78"))
	path_summary.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	path_panel.add_child(path_summary)
	path_totals = _label("", 12, MUTED)
	path_totals.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	path_panel.add_child(path_totals)
	path_list = ItemList.new()
	path_list.custom_minimum_size.y = 170
	path_list.auto_height = false
	path_list.item_selected.connect(_path_hop_selected)
	path_panel.add_child(path_list)
	var path_steps := HBoxContainer.new()
	path_panel.add_child(path_steps)
	path_prev_button = _button("‹", func(): _path_step(-1))
	path_prev_button.tooltip_text = "Previous equal-length path"
	path_steps.add_child(path_prev_button)
	path_alt_label = _label("", 12)
	path_alt_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	path_alt_label.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
	path_steps.add_child(path_alt_label)
	path_next_button = _button("›", func(): _path_step(1))
	path_next_button.tooltip_text = "Next equal-length path"
	path_steps.add_child(path_next_button)
	path_fail_button = _button("Fail selected", _toggle_fail_selected)
	path_fail_button.toggle_mode = true
	path_fail_button.tooltip_text = "Treat the selected cable, panel, rack or hall as failed and ask the engine again"
	path_panel.add_child(path_fail_button)
	simulate_button = _button("Analyze cable failure", _simulate_selected)
	simulate_button.hide()
	right.add_child(simulate_button)

	var footer := _panel(root_control, Color("101b25"))
	_dock_style(footer, 10, 3)
	footer.set_anchors_and_offsets_preset(Control.PRESET_BOTTOM_WIDE)
	footer.offset_top = -24
	status_label = _label("Ready", 11, MUTED)
	status_label.text_overrun_behavior = TextServer.OVERRUN_TRIM_ELLIPSIS
	footer.add_child(status_label)
	pcb_status_label = _label("PCB assembly", 11, MUTED)
	pcb_status_label.text_overrun_behavior = TextServer.OVERRUN_TRIM_ELLIPSIS
	pcb_status_label.hide()
	footer.add_child(pcb_status_label)

	root_control.add_child(fabric_overlay)
	fabric_overlay.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	fabric_overlay.mouse_filter = Control.MOUSE_FILTER_IGNORE
	busy_panel = _panel(fabric_overlay, Color("1b2b3bf8"))
	busy_panel.set_anchors_and_offsets_preset(Control.PRESET_CENTER)
	busy_panel.offset_left = -190
	busy_panel.offset_right = 190
	busy_panel.offset_top = -100
	busy_panel.offset_bottom = 100
	var busy := VBoxContainer.new()
	busy.add_theme_constant_override("separation", 12)
	busy_panel.add_child(busy)
	busy_title = _label("Open a design", 20)
	busy.add_child(busy_title)
	busy_body = _label("", 14, MUTED)
	busy_body.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	busy.add_child(busy_body)
	busy_progress = ProgressBar.new()
	busy_progress.show_percentage = false
	busy_progress.custom_minimum_size.y = 4
	busy.add_child(busy_progress)
	var busy_actions := HBoxContainer.new()
	busy.add_child(busy_actions)
	busy_open_button = _button("Open design…", _choose_file)
	busy_actions.add_child(busy_open_button)
	busy_retry_button = _button("Retry", _refresh)
	busy_actions.add_child(busy_retry_button)

	file_dialog.access = FileDialog.ACCESS_FILESYSTEM
	file_dialog.file_mode = FileDialog.FILE_MODE_OPEN_FILE
	file_dialog.use_native_dialog = true
	file_dialog.filters = PackedStringArray(["*.v ; Verilog design", "*.json ; CompuTwin design project"])
	file_dialog.file_selected.connect(func(path: String) -> void:
		if path.to_lower().ends_with(".pcb.json"):
			_open_pcb_bundle(path)
		else:
			_close_pcb_view()
			_open_input(path))
	ui.add_child(file_dialog)
	pcb_file_dialog.access = FileDialog.ACCESS_FILESYSTEM
	pcb_file_dialog.file_mode = FileDialog.FILE_MODE_OPEN_FILE
	pcb_file_dialog.use_native_dialog = true
	pcb_file_dialog.filters = PackedStringArray(["*.pcb.json ; CompuTwin PCB assembly bundle"])
	pcb_file_dialog.file_selected.connect(_open_pcb_bundle)
	ui.add_child(pcb_file_dialog)
	faceplate_dialog = AcceptDialog.new()
	faceplate_dialog.title = "Switch detail"
	faceplate_dialog.theme = root_control.theme
	faceplate_dialog.min_size = Vector2i(800, 500)
	ui.add_child(faceplate_dialog)
	navigation_help = AcceptDialog.new()
	navigation_help.title = "Mouse and keyboard controls"
	navigation_help.theme = root_control.theme
	navigation_help.dialog_text = "Drag to orbit · Shift-drag or middle-drag to pan\nScroll or pinch to zoom · Double-click to focus\n\n" + _menu_shortcut_reference()
	ui.add_child(navigation_help)
	add_child(engine_timer)
	engine_timer.wait_time = 0.2
	engine_timer.timeout.connect(_poll_engine)

func _menu(label: String, parent: Node) -> MenuButton:
	var menu := MenuButton.new()
	menu.text = label
	menu.flat = true
	parent.add_child(menu)
	return menu

func _dock_style(panel: PanelContainer, horizontal: int, vertical: int) -> void:
	var style := _style(Color("15212d"), 0)
	style.content_margin_left = horizontal
	style.content_margin_right = horizontal
	style.content_margin_top = vertical
	style.content_margin_bottom = vertical
	panel.add_theme_stylebox_override("panel", style)

func _view_action(id: int) -> void:
	match id:
		ViewAction.EXPLORER: workspace.toggle_panel("explorer")
		ViewAction.INSPECTOR: workspace.toggle_panel("inspector")
		ViewAction.VIEWPORT_ONLY: workspace.toggle_viewport_only()
		ViewAction.RESET_LAYOUT: workspace.reset_layout()
		ViewAction.CONTROLS:
			navigation_help.dialog_text = ("Drag to orbit · Shift-drag to pan · Scroll or pinch to zoom\nClick a terminal to inspect its connections." if pcb_view != null else
				"Drag to orbit · Shift-drag or middle-drag to pan\nScroll or pinch to zoom · Double-click to focus") + "\n\n" + _menu_shortcut_reference()
			navigation_help.popup_centered(Vector2i(500, 460))
		ViewAction.CABLE_RUNS: _toggle_guides()
		ViewAction.FOCUS: _focus_path_or_selection()
		ViewAction.RESET_VIEW:
			if pcb_view != null: pcb_view._fit_camera()
			else: camera.reset_view()
		ViewAction.FRONT: camera.set_view("front")
		ViewAction.TOP: camera.set_view("top")
		ViewAction.CLEAR_SELECTION:
			# Escape clears the path first; with no path it clears the selection.
			if pcb_view != null: pcb_view._select_pin("", "")
			elif _path_active(): _clear_path()
			else: _clear_selection()
		ViewAction.SEARCH:
			if pcb_view != null:
				if not workspace.inspector.visible: workspace.toggle_panel("inspector")
				pcb_view.filter_edit.grab_focus()
				pcb_view.filter_edit.select_all()
			else:
				if not workspace.explorer.visible: workspace.toggle_panel("explorer")
				search.grab_focus()
				search.select_all()
	_sync_view_controls()

func _sync_layout_controls() -> void:
	explorer_toggle.set_pressed_no_signal(workspace.explorer.visible)
	inspector_toggle.set_pressed_no_signal(workspace.inspector.visible)
	_sync_view_controls()

func _sync_view_controls() -> void:
	var popup := view_menu.get_popup()
	popup.set_item_checked(popup.get_item_index(ViewAction.EXPLORER), workspace.explorer.visible)
	popup.set_item_checked(popup.get_item_index(ViewAction.INSPECTOR), workspace.inspector.visible)
	popup.set_item_checked(popup.get_item_index(ViewAction.VIEWPORT_ONLY), workspace.viewport_only)
	popup.set_item_checked(popup.get_item_index(ViewAction.CABLE_RUNS), display_cables)
	var pcb_active := pcb_view != null
	popup.set_item_text(popup.get_item_index(ViewAction.SEARCH), "Search terminals" if pcb_active else "Search Explorer")
	for action in [ViewAction.FRONT, ViewAction.TOP]:
		popup.set_item_disabled(popup.get_item_index(action), pcb_active)
	popup.set_item_disabled(popup.get_item_index(ViewAction.CABLE_RUNS), pcb_active or not fabric_loaded)
	popup.set_item_disabled(popup.get_item_index(ViewAction.FOCUS), pcb_active or not (can_focus or _path_active()))
	popup.set_item_disabled(popup.get_item_index(ViewAction.CLEAR_SELECTION), (pcb_view.selected_part.is_empty() and pcb_view.selected_pin.is_empty()) if pcb_active else selected_id.is_empty() and not _path_active())

func _menu_shortcut_reference() -> String:
	var lines := PackedStringArray()
	for menu in [file_menu, view_menu]:
		var popup: PopupMenu = menu.get_popup()
		for index in popup.item_count:
			var accelerator := popup.get_item_accelerator(index)
			if accelerator != 0 and not popup.is_item_disabled(index):
				lines.append("%s · %s" % [OS.get_keycode_string(accelerator), popup.get_item_text(index)])
	return "\n".join(lines)

func _toggle_filters() -> void:
	filter_box.visible = not filter_box.visible
	filter_button.set_pressed_no_signal(filter_box.visible)

func _sync_filter_control() -> void:
	var scoped := selected_hall != "*" or not selected_rack.is_empty()
	filter_button.text = "Filter •" if scoped else "Filter"
	filter_button.tooltip_text = "Hall: %s\nRack: %s" % [selected_hall, selected_rack if not selected_rack.is_empty() else "All racks"] if scoped else "Filter by hall and rack"

func _theme() -> Theme:
	var theme := Theme.new()
	theme.default_font_size = 14
	var font := SystemFont.new()
	font.font_names = PackedStringArray(["Helvetica Neue", "Arial", "sans-serif"])
	theme.default_font = font
	var bold := SystemFont.new()
	bold.font_names = font.font_names
	bold.font_weight = 700
	theme.set_font("bold_font", "RichTextLabel", bold)
	theme.set_color("font_color", "Label", Color("d9e6ee"))
	theme.set_color("font_color", "Button", Color("d0e0ea"))
	theme.set_color("font_color", "LineEdit", Color("e2edf3"))
	theme.set_color("default_color", "RichTextLabel", Color("b9cbd7"))
	theme.set_color("font_color", "ItemList", Color("c8d9e4"))
	for control_type in ["Button", "OptionButton", "LineEdit"]:
		for state in ["normal", "hover", "pressed", "focus", "disabled"]:
			var color := Color("213243")
			if state == "hover": color = Color("2c4556")
			if state == "pressed": color = Color("29545d")
			if state == "disabled": color = Color("1b2834")
			var style := _style(color, 6)
			style.content_margin_left = 10
			style.content_margin_right = 10
			style.content_margin_top = 5
			style.content_margin_bottom = 5
			if state == "focus":
				style.bg_color = Color.TRANSPARENT
				style.set_border_width_all(1)
				style.border_color = ACCENT
			theme.set_stylebox(state, control_type, style)
	theme.set_stylebox("panel", "ItemList", _style(Color("101b25"), 6))
	theme.set_stylebox("selected", "ItemList", _style(Color("274b58"), 4))
	theme.set_stylebox("selected_focus", "ItemList", _style(Color("285663"), 4))
	theme.set_constant("v_separation", "ItemList", 6)
	theme.set_constant("line_separation", "RichTextLabel", 3)
	var dialog_style := _style(Color("192b3a"), 9)
	dialog_style.content_margin_top = 30
	dialog_style.content_margin_bottom = 16
	dialog_style.content_margin_left = 16
	dialog_style.content_margin_right = 16
	theme.set_stylebox("embedded_border", "Window", dialog_style)
	theme.set_stylebox("embedded_unfocused_border", "Window", dialog_style)
	theme.set_stylebox("panel", "AcceptDialog", _style(Color("192b3a"), 7))
	return theme

func _style(color: Color, radius: int) -> StyleBoxFlat:
	var style := StyleBoxFlat.new()
	style.bg_color = color
	style.set_corner_radius_all(radius)
	return style

func _panel(parent: Node, color: Color) -> PanelContainer:
	var panel := PanelContainer.new()
	var style := _style(color, 9)
	style.content_margin_left = 16
	style.content_margin_right = 16
	style.content_margin_top = 12
	style.content_margin_bottom = 12
	panel.add_theme_stylebox_override("panel", style)
	parent.add_child(panel)
	return panel

func _label(value: String, size: int = 14, color := Color("d9e6ee")) -> Label:
	var label := Label.new()
	label.text = value
	label.add_theme_font_size_override("font_size", size)
	label.add_theme_color_override("font_color", color)
	return label

func _button(value: String, action: Callable) -> Button:
	var button := Button.new()
	button.text = value
	button.mouse_default_cursor_shape = Control.CURSOR_POINTING_HAND
	button.pressed.connect(action)
	return button

func _show_welcome() -> void:
	busy_panel.show()
	busy_title.text = "Explore your fabric"
	busy_body.text = "Open a Verilog design (.v) or design.json project. Modules, device specifications and constraints define the system model."
	busy_open_button.show()
	busy_retry_button.hide()
	busy_progress.hide()
	inspector_text.text = "Select a rack, device or cable to inspect it."
	_set_status("Open a design to begin")

func _show_loading(title: String, body: String, progress: float) -> void:
	hierarchy_explorer.reset()
	hierarchy_dialog.hide()
	busy_panel.show()
	busy_title.text = title
	busy_body.text = body
	busy_open_button.hide()
	busy_retry_button.hide()
	busy_progress.show()
	busy_progress.value = progress
	_set_status(body)

func _show_error(title: String, error: String) -> void:
	hierarchy_explorer.reset()
	hierarchy_dialog.hide()
	busy_panel.show()
	busy_open_button.show()
	busy_retry_button.show()
	busy_title.text = title
	busy_body.text = error
	busy_progress.hide()
	_set_status(error, true)
	if smoke_test:
		push_error(error)
		get_tree().quit(1)

func _set_status(message: String, error: bool = false) -> void:
	status_label.text = message
	status_label.tooltip_text = message
	status_label.add_theme_color_override("font_color", Color("e9ad91") if error else MUTED)

func _refresh() -> void:
	if web_bridge != null:
		web_bridge.reload()
		return
	if editor_session != null:
		if editor_session.generation >= 0 and not pending_open.is_empty() and fabric_loaded: _open_input(pending_open)
		return
	if not pending_open.is_empty() and api.base_url.is_empty():
		_open_input(pending_open)
	elif not api.base_url.is_empty():
		_load_fabric()
	else:
		_choose_file()

func _load_fabric() -> void:
	hierarchy_explorer.reset()
	hierarchy_dialog.hide()
	generation += 1
	detail_generation += 1
	guide_generation += 1
	cable_loading = false
	display_cables = false
	displayed_cable_ids.clear()
	selected_cable_ids.clear()
	selection_cable_generation += 1
	selection_cable_label.hide()
	_reset_path()
	scene.highlight("")
	scene.show_cables([])
	var current := generation
	fabric_loaded = false
	_sync_view_controls()
	cable_loaded = false
	logical = {}
	drift = {}
	lane_errors.clear()
	selected_id = ""
	selected_kind = ""
	_show_loading("Connecting to your fabric", "Reading the engine's fabric inventory…", 15)
	var base := await api.request("/api/fabric/base")
	if current != generation: return
	if base.ok and not base.data is Dictionary:
		_show_error("Invalid engine inventory", "Expected an inventory object from the engine.")
		return
	if not base.ok:
		_show_error("Engine unavailable", base.error)
		return
	_show_loading("Placing the physical design", "Loading authoritative rack and device positions…", 45)
	var layout := await api.request("/api/layout")
	if current != generation: return
	if layout.ok and not layout.data is Dictionary:
		_show_error("Invalid engine layout", "Expected a layout object from the engine.")
		return
	if not layout.ok:
		_show_error("Layout unavailable", layout.error)
		return
	model = CompuTwinModel.new()
	var problem := model.ingest(base.data, layout.data)
	if not problem.is_empty():
		_show_error("No renderable layout", problem)
		return
	_show_loading("Preparing the scene", "Loading hardware assets and building the scene…", 75)
	await get_tree().process_frame
	if current != generation: return
	scene.show_model(model)
	camera.home_bounds = model.bounds
	camera.frame(model.bounds, true)
	fabric_loaded = true
	_sync_view_controls()
	selected_hall = "*"
	selected_rack = ""
	_rebuild_halls()
	title_label.text = "CompuTwin"
	subtitle_label.text = design_path.get_file() if not design_path.is_empty() else "PHYSICAL FABRIC  /  ENGINE CONNECTED"
	subtitle_label.tooltip_text = design_path
	count_label.text = "%d racks · %d devices · %d passive" % [model.inventory_counts.racks, model.inventory_counts.devices, model.inventory_counts.rack_equipment]
	busy_panel.hide()
	_overview()
	_populate_list()
	if model.unplaced_count + model.diagram_count > 0:
		_set_status("Connected · %d layout entities · %d use diagram placement" % [model.entities.size(), model.unplaced_count + model.diagram_count])
	else:
		_set_status("Connected · %s positioned entities · meters / Y up" % model.entities.size())
	if not model.errors.is_empty():
		_set_status("%d layout records omitted; see overview warnings" % model.errors.size(), true)
	if web_bridge != null: web_bridge.rendered(model.inventory_counts)
	_load_extra_lanes(current)

func _load_extra_lanes(current: int) -> void:
	var logical_result := await api.request("/api/logical")
	if current != generation: return
	if logical_result.ok:
		var error := CompuTwinAPI.document_error("logical", logical_result.data)
		if error.is_empty(): logical = logical_result.data
		else: lane_errors.logical = error
	else: lane_errors.logical = logical_result.error
	var drift_result := await api.request("/api/drift")
	if current != generation: return
	if drift_result.ok:
		var error := CompuTwinAPI.document_error("drift", drift_result.data)
		if error.is_empty(): drift = drift_result.data
		else: lane_errors.drift = error
	else: lane_errors.drift = drift_result.error
	if selected_id.is_empty(): _overview()
	_populate_list()
	if smoke_test:
		await _run_smoke()
	if not capture_path.is_empty():
		if capture_guides and not display_cables:
			await _toggle_guides()
		if not capture_entity.is_empty() and model.entities.has(capture_entity):
			if model.entities[capture_entity].kind == "rack":
				for index in rack_select.item_count:
					if str(rack_select.get_item_metadata(index)) == capture_entity:
						rack_select.select(index)
						_rack_changed(index)
						break
			_select_entity(capture_entity)
			_focus_selection()
			if capture_detail: await _inspect_selection()
		await get_tree().create_timer(2.0).timeout
		_capture()

func _rebuild_halls() -> void:
	hall_select.clear()
	hall_select.add_item("All halls")
	hall_select.set_item_metadata(0, "*")
	for hall in model.halls:
		hall_select.add_item(hall if not hall.is_empty() else "Unassigned hall")
		hall_select.set_item_metadata(hall_select.item_count - 1, hall)
	_rebuild_racks()

func _rebuild_racks() -> void:
	rack_select.clear()
	rack_select.add_item("All racks")
	rack_select.set_item_metadata(0, "")
	for id in model.racks:
		if selected_hall == "*" or model.racks[id].hall == selected_hall:
			rack_select.add_item(model.racks[id].label)
			rack_select.set_item_metadata(rack_select.item_count - 1, id)
	selected_rack = ""

func _hall_changed(index: int) -> void:
	selected_hall = str(hall_select.get_item_metadata(index))
	_rebuild_racks()
	_scope_changed()

func _rack_changed(index: int) -> void:
	selected_rack = str(rack_select.get_item_metadata(index))
	_scope_changed()

func _scope_changed() -> void:
	if not fabric_loaded: return
	guide_generation += 1
	displayed_cable_ids.clear()
	_reset_path()
	scene.show_model(model, selected_hall, selected_rack)
	camera.home_bounds = scene.visible_bounds()
	camera.frame(scene.visible_bounds())
	_clear_selection()
	_populate_list()
	if display_cables:
		display_cables = false
		_set_status("Cable runs hidden after changing scope; cable inventory remains fabric-wide.")
	_sync_view_controls()

func _change_tab(mode: String) -> void:
	tab = mode
	mode_select.select(["inventory", "cables", "logical", "drift"].find(mode))
	search.text = ""
	search.placeholder_text = "Search %s…" % mode
	_populate_list()
	if mode == "cables" and not cable_loaded:
		_load_cables()
	if selected_id.is_empty(): _overview()

func _populate_list() -> void:
	_sync_filter_control()
	items.clear()
	row_ids.clear()
	if not fabric_loaded: return
	var query := search.text.strip_edges().to_lower()
	var total := 0
	if tab == "inventory":
		var matches := model.filtered_ids(query, selected_hall, selected_rack)
		total = matches.size()
		for id in matches.slice(0, MAX_LIST_ROWS):
			var entry: Dictionary = model.entities[id]
			_add_row(id, "%s  %s" % [{"rack": "▣", "device": "▤", "panel": "▪", "rack_equipment": "□"}[entry.kind], entry.label], id)
	elif tab == "cables":
		for cable in model.cables:
			if not model.cable_in_scope(cable, selected_hall, selected_rack): continue
			if not query.is_empty() and not model.cable_search_text(cable).contains(query): continue
			total += 1
			if row_ids.size() < MAX_LIST_ROWS:
				_add_row(str(cable.id), str(cable.id), "%s ↔ %s" % [cable.get("connector_a", "Unknown"), cable.get("connector_b", "Unknown")])
	elif tab == "logical":
		for link in logical.get("links", []):
			if not query.is_empty() and not JSON.stringify(link).to_lower().contains(query): continue
			total += 1
			if row_ids.size() < MAX_LIST_ROWS:
				_add_row(str(link.id), "%s → %s" % [CompuTwinModel._label(str(link.get("source_device", "?"))), CompuTwinModel._label(str(link.get("target_device", "?")))], JSON.stringify(link))
	elif tab == "drift":
		for diff in drift.get("diffs", []):
			if not query.is_empty() and not JSON.stringify(diff).to_lower().contains(query): continue
			total += 1
			if row_ids.size() < MAX_LIST_ROWS:
				_add_row(str(diff.index), "%s · %s" % [diff.get("diff_type", "Diff"), diff.get("description", "")], str(diff.get("description", "")))
	scope_label.text = "%d matches%s" % [total, " · showing first %d; refine search" % MAX_LIST_ROWS if total > MAX_LIST_ROWS else ""]
	if tab in ["logical", "drift"]: scope_label.text += " · fabric-wide"
	elif tab == "cables": scope_label.text += " · selected scope"
	if tab == "cables" and not cable_loaded: scope_label.text = "Loading cable inventory…"
	if tab == "logical" and logical.get("truncated", false): scope_label.text += "\nEngine capped logical links: %s of %s" % [logical.get("shown_links", 0), logical.get("total_links", "?")]
	if tab == "drift":
		if drift.is_empty():
			scope_label.text = "Loading observation report…"
		elif drift.get("available") is bool and not drift.available:
			scope_label.text = "No drift report attached to this design."
	if lane_errors.has(tab): scope_label.text = str(lane_errors[tab])

func _add_row(id: String, label: String, tooltip: String) -> void:
	row_ids.append(id)
	items.add_item(label)
	items.set_item_tooltip(items.item_count - 1, tooltip)

func _list_selected(index: int) -> void:
	if index < 0 or index >= row_ids.size(): return
	var id := row_ids[index]
	match tab:
		"inventory": _select_entity(id)
		"cables": _select_cable(id)
		"logical": _select_logical(id)
		"drift": _select_drift(id)

func _pick(screen: Vector2, focus: bool = false) -> void:
	if not fabric_loaded: return
	var id := model.pick(camera.project_ray_origin(screen), camera.project_ray_normal(screen), scene.visible_ids)
	if not id.is_empty():
		_select_entity(id)
		if focus: _focus_selection()
	else:
		_clear_selection()

func _clear_selection() -> void:
	detail_generation += 1
	selected_id = ""
	selected_kind = ""
	scene.highlight("")
	_clear_cable_highlight()
	can_focus = false
	inspect_button.disabled = true
	inspect_button.hide()
	simulate_button.hide()
	_overview()
	_update_path_ui()

func _clear_cable_highlight() -> void:
	# A selection-only guide must disappear; enabled inventory guides stay visible.
	selection_cable_generation += 1
	selected_cable_ids.clear()
	selection_cable_label.hide()
	_draw_cable_runs()
	_update_cable_status()

func _draw_cable_runs() -> void:
	var visible: Dictionary = {}
	if display_cables:
		for id in displayed_cable_ids: visible[id] = true
	# Selected connections are not subject to the background display limit.
	for id in selected_cable_ids: visible[id] = true
	for id in path_cable_ids: visible[id] = true
	for id in path_fail_cables: visible[id] = true
	var selected := selected_id if selected_kind == "cable" else ""
	if not selected.is_empty(): visible[selected] = true
	var ids: Array[String] = []
	ids.assign(visible.keys())
	var highlighted: Array[String] = []
	highlighted.assign(selected_cable_ids)
	highlighted.append_array(path_cable_ids)
	scene.show_cables(ids, selected, highlighted, path_fail_cables)

func _update_cable_status() -> void:
	if not display_cables:
		_set_status("Showing selected cable runs" if scene.displayed_cables > 0 else "Cable runs hidden")
		return
	var scoped_count := 0
	for cable in model.cables:
		if model.cable_in_scope(cable, selected_hall, selected_rack): scoped_count += 1
	var limit_note := " · display limit %d" % MAX_CABLE_GUIDES if scoped_count > MAX_CABLE_GUIDES else ""
	var missing := 0
	for id in displayed_cable_ids:
		if model.cable_positions.get(id, {}).get("points", []).size() < 2: missing += 1
	if missing > 0: limit_note += " · %d routes unavailable" % missing
	var selection_note := "selected connections highlighted" if not selected_cable_ids.is_empty() or selected_kind == "cable" else "select a device to trace its cables"
	_set_status("%d / %d scoped cable runs%s · %s" % [displayed_cable_ids.size() - missing, scoped_count, limit_note, selection_note])

func _overview() -> void:
	if not fabric_loaded: return
	if tab == "cables" and cable_loaded:
		_cable_overview()
		return
	inspector_kind.text = "DESIGN OVERVIEW"
	inspector_title.text = "Design overview"
	inspector_title.tooltip_text = ""
	inspect_button.hide()
	simulate_button.hide()
	var text := "[b]%d racks · %d devices[/b]\n%d panels · %d cables\n%d connectors\n" % [model.inventory_counts.racks, model.inventory_counts.devices, model.inventory_counts.panels, int(model.fabric.get("cable_count", 0)), int(model.fabric.get("connector_count", 0))]
	var scope_rows: Dictionary = {}
	var scoped_racks := 0
	var diagram_racks := 0
	var unassigned_rows := 0
	for rack in model.racks.values():
		if selected_hall != "*" and rack.hall != selected_hall: continue
		if not selected_rack.is_empty() and rack.id != selected_rack: continue
		if rack.get("diagram", false): diagram_racks += 1
		else: scoped_racks += 1
		var row: Variant = rack.data.get("row")
		if row is String and not row.is_empty():
			scope_rows[JSON.stringify([rack.hall, row])] = true
		else:
			unassigned_rows += 1
	text += "\n[b]Current physical scope[/b]\n%d positioned rack%s · %d named row%s\n" % [scoped_racks, "" if scoped_racks == 1 else "s", scope_rows.size(), "" if scope_rows.size() == 1 else "s"]
	if diagram_racks > 0:
		text += "%d diagram rack%s · world placement unavailable\n" % [diagram_racks, "" if diagram_racks == 1 else "s"]
	if unassigned_rows > 0:
		text += "%d rack%s %s no row metadata.\n" % [unassigned_rows, "" if unassigned_rows == 1 else "s", "has" if unassigned_rows == 1 else "have"]
	text += "\n[b]Observed drift[/b]\n"
	if lane_errors.has("drift"):
		text += "[color=#edb18f]Unavailable · %s[/color]\n" % _escape(str(lane_errors.drift))
	elif drift.is_empty():
		text += "Loading observation report…\n"
	elif drift.get("available") is bool and not drift.available:
		text += "No observation report attached.\n"
	elif drift.get("available", false) and drift.get("summary") is Dictionary:
		for key in ["matched", "missing", "unexpected", "conflicts", "stale"]:
			text += "%s  ·  %d\n" % [key.capitalize(), int(drift.summary.get(key, 0))]
		text += "Lens  ·  %s\n" % _escape(str(drift.get("lens", "")))
	else:
		text += "[color=#edb18f]Unavailable · invalid drift response.[/color]\n"
	text += "\n[b]Logical topology[/b]\n"
	if lane_errors.has("logical"):
		text += "[color=#edb18f]Unavailable · %s[/color]\n" % _escape(str(lane_errors.logical))
	elif logical.is_empty():
		text += "Loading logical topology…\n"
	else:
		text += "%d nodes\n" % logical.nodes.size() if logical.get("nodes") is Array else "Node count unavailable.\n"
		text += "%d links shown / %d total\n" % [int(logical.get("shown_links", logical.get("links", []).size())), int(logical.get("total_links", logical.get("links", []).size()))]
	if model.unplaced_count + model.diagram_count > 0: text += "\n%d entities use a diagram arrangement. Diagram positions are not physical placement." % (model.unplaced_count + model.diagram_count)
	if scene.rendered_fallbacks > 0: text += "\n%d objects use simplified geometry because asset imports are unavailable." % scene.rendered_fallbacks
	for warning in model.errors: text += "\n[color=#edb18f]%s[/color]" % _escape(warning)
	for lane in lane_errors:
		if lane not in ["logical", "drift"]: text += "\n[color=#edb18f]%s unavailable: %s[/color]" % [_escape(lane), _escape(str(lane_errors[lane]))]
	inspector_text.text = text

func _select_entity(id: String) -> void:
	if not model.entities.has(id): return
	detail_generation += 1
	selected_id = id
	var entity: Dictionary = model.entities[id]
	selected_kind = entity.kind
	properties_expanded = false
	scene.highlight(id)
	_clear_cable_highlight()
	inspector_kind.text = str(entity.kind).to_upper()
	inspector_title.text = entity.label
	inspector_title.tooltip_text = id
	can_focus = true
	inspect_button.disabled = entity.kind in ["rack", "rack_equipment"]
	inspect_button.visible = entity.kind not in ["rack", "rack_equipment"]
	simulate_button.hide()
	_render_entity_properties()
	_update_path_ui()
	if entity.kind in ["device", "panel"] and fabric_loaded: _show_device_cables(id)

func _show_device_cables(id: String) -> void:
	var current := selection_cable_generation
	var design := generation
	selection_cable_label.text = "Loading connected cable runs…"
	selection_cable_label.tooltip_text = ""
	selection_cable_label.show()
	await _load_cables()
	if current != selection_cable_generation or design != generation or selected_id != id: return
	if not cable_loaded:
		selection_cable_label.text = "Cable inventory unavailable"
		selection_cable_label.tooltip_text = str(lane_errors.get("cables", "The engine did not return cable inventory."))
		return
	selected_cable_ids = model.cables_for_entity(id)
	_draw_cable_runs()
	var pending: Array[String] = []
	for cable_id in selected_cable_ids:
		if not model.cable_positions.has(cable_id) and not model.cable_missing_positions.has(cable_id): pending.append(cable_id)
	var resolved := true
	if not pending.is_empty(): resolved = await _resolve_cables(pending, current)
	if current != selection_cable_generation or design != generation or selected_id != id: return
	_draw_cable_runs()
	if resolved: _update_cable_status()
	var shown := 0
	for cable_id in selected_cable_ids:
		if model.cable_positions.get(cable_id, {}).get("points", []).size() >= 2: shown += 1
	var total := selected_cable_ids.size()
	if total == 0:
		selection_cable_label.text = "No external cable runs"
		selection_cable_label.tooltip_text = "No connected cables are present in the viewer inventory. Internal NVLink wiring is not included."
	elif shown < total:
		selection_cable_label.text = "%d / %d cable runs · %d unavailable" % [shown, total, total - shown]
		selection_cable_label.tooltip_text = "The engine has no drawable route for every connected cable." if resolved else "Cable route request failed; select the device again to retry."
	else:
		selection_cable_label.text = "%d cable run%s highlighted" % [shown, "" if shown == 1 else "s"]
		selection_cable_label.tooltip_text = "Amber runs connect to this selection. C toggles other cable runs."

func _render_entity_properties() -> void:
	if not model.entities.has(selected_id): return
	var entity: Dictionary = model.entities[selected_id]
	var data: Dictionary = entity.data
	var facts: Array[String] = []
	var kind := str(CompuTwinDetail.nonempty(data.get("device_type"), CompuTwinDetail.nonempty(data.get("node_kind"), entity.kind)))
	var is_nvlink := str(data.get("node_kind", "")) in ["nv_switch", "nvswitch"]
	if is_nvlink: kind = "NVLink switch tray"
	if entity.kind == "rack_equipment": kind = str(data.get("role", "")) + " equipment"
	var tier := str(data.get("tier", "")) if data.get("tier") != null else ""
	if is_nvlink: tier = ""
	facts.append(_escape((tier + " " + kind).strip_edges().capitalize()))
	var physical_ports: Variant = data.get("physical_port_count", data.get("num_ports"))
	if physical_ports != null: facts.append("%d ports" % int(physical_ports))
	if data.get("height_u") != null: facts.append("%dU" % int(data.height_u))
	var text := "[b]%s[/b]\n" % " · ".join(facts)
	var rack_id := str(data.get("rack_id", ""))
	if model.racks.has(rack_id):
		text += "\n[b]Rack[/b]\n%s\n" % _escape(model.racks[rack_id].label)
	if entity.kind == "rack":
		var devices := 0
		var panels := 0
		var passive := 0
		for child_id in model.filtered_ids("", "*", selected_id):
			devices += 1 if model.entities[child_id].kind == "device" else 0
			panels += 1 if model.entities[child_id].kind == "panel" else 0
			passive += 1 if model.entities[child_id].kind == "rack_equipment" else 0
		text += "\n[b]Contents[/b]\n%d devices · %d panels · %d passive equipment\n" % [devices, panels, passive]
	for key in ["connector_type", "panel_type", "positions", "start_u"]:
		if data.get(key) != null: text += "\n%s · %s\n" % [key.replace("_", " ").capitalize(), _escape(str(data[key]))]
	text += "\n[url=properties]%s[/url]\n" % ("Hide properties ▴" if properties_expanded else "More properties ▸")
	if properties_expanded:
		text += "\n[b]Identity[/b]\n%s\n[url=copy-identity]Copy ID[/url]\n" % _escape(selected_id)
		for key in ["rack_id", "rack_type", "hall_id", "row", "position"]:
			if data.get(key) != null: text += "\n[b]%s[/b]\n%s\n" % [key.replace("_", " ").capitalize(), _escape(str(data[key]))]
		if entity.get("unplaced", false):
			text += "\n[b]Physical placement unavailable[/b]\nThis device uses a display-only diagram arrangement.\n"
		else:
			var position := CompuTwinModel.position_of(data)
			var title := "Diagram position · display only" if entity.get("diagram", false) else "Position · meters"
			text += "\n[b]%s[/b]\nX %.3f   Y %.3f   Z %.3f\n" % [title, position.x, position.y, position.z]
		var family := str(entity.get("hardware_profile", ""))
		if CompuTwinHardware.LABELS.has(family):
			text += "\n[b]Visual model[/b]\n%s reference geometry\n" % CompuTwinHardware.LABELS[family]
		text += "\nChassis geometry is illustrative. Connectivity comes from the engine."
	inspector_text.text = text

# ---- Path following (RT-ARCH-819 stage a): the app sends the query and draws the answer. ----

func _path_active() -> bool:
	return not path_from.is_empty() or not path_to.is_empty() or not path_response.is_empty() or not path_refusal.is_empty()

func _device_ports(id: String) -> Array[String]:
	var ports: Array[String] = []
	for device in model.fabric.get("devices", []):
		if str(device.get("path", "")) != id: continue
		for port in device.get("ports", []):
			var path := str(port.get("path", ""))
			if not path.is_empty(): ports.append(path)
		break
	return ports

func _update_path_ui() -> void:
	if path_actions == null: return
	var is_device := fabric_loaded and selected_kind == "device" and model.entities.has(selected_id)
	var ports: Array[String] = []
	if is_device: ports = _device_ports(selected_id)
	path_actions.visible = is_device and not ports.is_empty()
	if path_actions.visible:
		if port_owner != selected_id:
			port_owner = selected_id
			port_select.clear()
			for port in ports.slice(0, 256):
				port_select.add_item(port.get_file())
				port_select.set_item_metadata(port_select.item_count - 1, port)
				port_select.set_item_tooltip(port_select.item_count - 1, port)
	var unit := _selected_failure_unit()
	path_fail_button.visible = _path_active()
	path_fail_button.disabled = unit.is_empty()
	path_fail_button.set_pressed_no_signal(not unit.is_empty() and _unit_failed(unit))
	path_panel.visible = _path_active()

func _selected_failure_unit() -> Dictionary:
	if selected_kind == "cable" and not selected_id.is_empty():
		return {"kind": "cable", "id": selected_id}
	if selected_kind in ["device", "panel", "rack", "rack_equipment"] and not selected_id.is_empty():
		return {"kind": "scope", "id": selected_id}
	if selected_id.is_empty() and selected_hall != "*" and not selected_hall.is_empty():
		return {"kind": "scope", "id": selected_hall}
	return {}

func _unit_failed(unit: Dictionary) -> bool:
	return path_fail_cables.has(unit.id) if unit.kind == "cable" else path_fail_scopes.has(unit.id)

func _path_endpoint(which: String) -> void:
	if not fabric_loaded or selected_kind != "device" or port_select.item_count == 0: return
	var port := str(port_select.get_item_metadata(port_select.selected))
	if which == "from":
		path_from = port
		path_from_entity = selected_id
	else:
		path_to = port
		path_to_entity = selected_id
	path_alternative = 0
	path_response = {}
	path_refusal = ""
	if path_from.is_empty() or path_to.is_empty():
		_set_status("Path %s %s · select the other end and choose %s" % ["from" if which == "from" else "to", port, "Path to here" if which == "from" else "Path from here"])
		_update_path_ui()
		_show_path_panel()
		return
	_request_path()

func _request_path() -> void:
	path_generation += 1
	var current := path_generation
	var design := generation
	_show_path_panel()
	path_summary.text = "Asking the engine for the path…"
	var result := await api.request(CompuTwinPath.request_path(path_from, path_to, path_alternative, "any", path_fail_scopes, path_fail_cables))
	if current != path_generation or design != generation: return
	if result.ok:
		var error := CompuTwinPath.document_error(result.data)
		if not error.is_empty():
			path_response = {}
			path_refusal = error
		else:
			path_response = result.data
			path_refusal = ""
	else:
		path_response = {}
		path_refusal = CompuTwinPath.refusal_text(result)
		# A refusal still says what was failed; keep drawing those units.
	_show_path_panel()
	await _draw_path(current, design)

func _show_path_panel() -> void:
	path_panel.show()
	path_list.clear()
	if not path_refusal.is_empty():
		path_summary.text = path_refusal
		path_summary.add_theme_color_override("font_color", Color("e9ad91"))
		path_totals.text = "Failed: " + ", ".join(path_fail_scopes + path_fail_cables) if not (path_fail_scopes.is_empty() and path_fail_cables.is_empty()) else ""
		path_alt_label.text = ""
		path_prev_button.disabled = true
		path_next_button.disabled = true
	elif not path_response.is_empty():
		var failed := CompuTwinPath.failed_text(path_response)
		path_summary.text = "%s  →  %s" % [CompuTwinPath.short_name(path_from), CompuTwinPath.short_name(path_to)]
		path_summary.add_theme_color_override("font_color", Color("ffce78"))
		path_totals.text = CompuTwinPath.totals_text(path_response) + ("\n" + failed if not failed.is_empty() else "")
		path_alt_label.text = CompuTwinPath.alternative_text(path_response)
		path_prev_button.disabled = not CompuTwinPath.can_step(path_response, -1)
		path_next_button.disabled = not CompuTwinPath.can_step(path_response, 1)
		for row in CompuTwinPath.rows(path_response):
			path_list.add_item(row.text)
			path_list.set_item_tooltip(path_list.item_count - 1, row.text)
	else:
		path_summary.text = "Path %s %s · choose the other end" % ["from" if not path_from.is_empty() else "to", CompuTwinPath.short_name(path_from if not path_from.is_empty() else path_to)]
		path_summary.add_theme_color_override("font_color", Color("ffce78"))
		path_totals.text = ""
		path_alt_label.text = ""
		path_prev_button.disabled = true
		path_next_button.disabled = true
	_update_path_ui()

func _failed_entity_ids() -> Array[String]:
	var ids: Array[String] = []
	for scope in path_fail_scopes:
		if model.entities.has(scope):
			ids.append(scope)
		else:
			for rack_id in model.racks:
				if model.racks[rack_id].hall == scope: ids.append(rack_id)
	return ids

func _draw_path(current: int, design: int) -> void:
	path_entity_ids = CompuTwinPath.entities(path_response)
	path_cable_ids = CompuTwinPath.cable_ids(path_response)
	scene.show_path(path_entity_ids, _failed_entity_ids())
	_draw_cable_runs()
	if path_cable_ids.is_empty() and path_fail_cables.is_empty(): return
	await _load_cables()
	if current != path_generation or design != generation or not cable_loaded: return
	var pending: Array[String] = []
	for id in path_cable_ids + path_fail_cables:
		if not model.cable_positions.has(id) and not model.cable_missing_positions.has(id) and model.cable_by_id.has(id): pending.append(id)
	if not pending.is_empty(): await _resolve_cables(pending)
	if current != path_generation or design != generation: return
	_draw_cable_runs()
	var missing := 0
	for id in path_cable_ids:
		if model.cable_positions.get(id, {}).get("points", []).size() < 2: missing += 1
	if not path_response.is_empty():
		_set_status("Path of %d hops · %d cable runs%s" % [int(path_response.totals.get("hops", 0)), path_cable_ids.size() - missing, " · %d without a drawable route" % missing if missing > 0 else ""])

func _path_step(direction: int) -> void:
	if path_response.is_empty(): return
	path_alternative = CompuTwinPath.stepped(path_response, direction)
	_request_path()

func _path_hop_selected(index: int) -> void:
	var hops: Array = path_response.get("hops", [])
	if index < 0 or index >= hops.size(): return
	var box := AABB()
	var have := false
	for end in ["from_entity", "to_entity"]:
		var id := str(hops[index].get(end, ""))
		if model.entities.has(id):
			box = box.merge(model.entities[id].box) if have else model.entities[id].box
			have = true
	if have: camera.frame(box.grow(0.4))

func _toggle_fail_selected() -> void:
	var unit := _selected_failure_unit()
	if unit.is_empty() or not _path_active():
		_update_path_ui()
		return
	var list: Array[String] = path_fail_cables if unit.kind == "cable" else path_fail_scopes
	if list.has(unit.id): list.erase(unit.id)
	else: list.append(unit.id)
	if path_from.is_empty() or path_to.is_empty():
		_update_path_ui()
		return
	path_alternative = 0
	_request_path()

func _reset_path() -> void:
	path_generation += 1
	path_from = ""
	path_to = ""
	path_from_entity = ""
	path_to_entity = ""
	path_alternative = 0
	path_fail_scopes.clear()
	path_fail_cables.clear()
	path_response = {}
	path_refusal = ""
	path_cable_ids.clear()
	path_entity_ids.clear()
	if path_panel != null:
		path_panel.hide()
		path_list.clear()
	scene.clear_path()
	_update_path_ui()

func _clear_path() -> void:
	_reset_path()
	_draw_cable_runs()
	_update_cable_status()

func _focus_path_or_selection() -> void:
	# F frames the whole path when one is shown, otherwise the selection.
	if _path_active() and not path_entity_ids.is_empty():
		var box := AABB()
		var have := false
		for id in path_entity_ids:
			if not model.entities.has(id): continue
			box = box.merge(model.entities[id].box) if have else model.entities[id].box
			have = true
		for id in path_cable_ids:
			for point in model.cable_positions.get(id, {}).get("points", []):
				box = box.expand(point) if have else AABB(point, Vector3.ZERO)
				have = true
		if have:
			camera.frame(box.grow(0.5))
			return
	_focus_selection()

func _focus_selection() -> void:
	if model.entities.has(selected_id):
		camera.frame(model.entities[selected_id].box)
	elif model.cable_positions.has(selected_id):
		var ends: Dictionary = model.cable_positions[selected_id]
		var box := AABB(ends.a, Vector3.ZERO).expand(ends.b)
		for point in ends.get("points", []): box = box.expand(point)
		camera.frame(box.grow(0.3))

func _inspect_selection() -> void:
	if not model.entities.has(selected_id): return
	var id := selected_id
	var entry: Dictionary = model.entities[id]
	if entry.kind == "rack":
		properties_expanded = true
		_render_entity_properties()
		return
	if entry.kind == "rack_equipment":
		_render_entity_properties()
		return
	var path := "/api/switch-detail?path=" + id.uri_encode()
	if entry.kind == "panel": path = "/api/panel/" + id.uri_encode()
	elif str(entry.data.get("node_kind", "")).to_lower() not in ["switch", "nv_switch", "nvswitch"]: path = "/api/compute/" + id.uri_encode()
	detail_generation += 1
	var current := detail_generation
	inspect_button.disabled = true
	_set_status("Loading engine detail for %s…" % entry.label)
	var result := await api.request(path)
	if current != detail_generation or id != selected_id: return
	inspect_button.disabled = false
	if not result.ok:
		inspector_text.text += "\n\n[color=#edb18f]Detail unavailable: %s[/color]" % _escape(result.error)
		_set_status(result.error, true)
		return
	_render_detail(result.data)
	_set_status("Engine detail loaded · " + id)

func _render_detail(data: Dictionary) -> void:
	inspector_text.text = CompuTwinDetail.detail(data)
	if data.get("ports") is Array:
		_show_faceplate(data)


func _load_cables() -> void:
	var current := generation
	while cable_loading and current == generation:
		await get_tree().process_frame
	if cable_loaded or current != generation: return
	cable_loading = true
	cable_load_generation = current
	_set_status("Loading cable inventory…")
	var result := await api.request("/api/fabric/cables")
	if current != generation:
		return
	cable_loading = false
	if not result.ok:
		lane_errors.cables = result.error
		_set_status(result.error, true)
	else:
		if not result.data is Dictionary:
			lane_errors.cables = "Invalid cable inventory document."
			return
		var error := model.ingest_cables(result.data)
		if error.is_empty():
			cable_loaded = true
			lane_errors.erase("cables")
			_set_status("Loaded %d cables from the engine" % model.cables.size())
		else: lane_errors.cables = error
	_populate_list()
	if tab == "cables" and selected_id.is_empty() and cable_loaded: _cable_overview()

func _cable_overview() -> void:
	var scoped: Array = []
	for cable in model.cables:
		if model.cable_in_scope(cable, selected_hall, selected_rack): scoped.append(cable)
	var summary := CompuTwinCableBreakdown.summarize(scoped, model.cables.size(), model.fabric, model.connectors)
	inspector_kind.text = "CABLE INVENTORY"
	inspector_title.text = "%d scoped cables" % summary.scoped_count
	inspector_text.text = CompuTwinCableBreakdown.to_text(summary)


func _select_cable(id: String) -> void:
	detail_generation += 1
	var current := detail_generation
	if not cable_loaded:
		await _load_cables()
	if current != detail_generation: return
	if not model.cable_by_id.has(id):
		_set_status("Cable is not in the current engine inventory: " + id, true)
		return
	selected_id = id
	selected_kind = "cable"
	scene.highlight("")
	_clear_cable_highlight()
	inspector_kind.text = "PHYSICAL CABLE"
	inspector_title.text = "Cable"
	inspector_title.tooltip_text = id
	inspect_button.disabled = true
	inspect_button.hide()
	can_focus = false
	simulate_button.show()
	simulate_button.disabled = false
	inspector_text.text = CompuTwinDetail.cable(model.cable_by_id[id], model.connector_by_id)
	_update_path_ui()
	if not model.cable_positions.has(id):
		await _resolve_cables([id])
	if current != detail_generation: return
	can_focus = model.cable_positions.has(id)
	if can_focus:
		inspector_text.text = CompuTwinDetail.cable(model.cable_by_id[id], model.connector_by_id, model.cable_positions[id])
	if not can_focus:
		inspector_text.text = CompuTwinDetail.cable(model.cable_by_id[id], model.connector_by_id,
			{"route_kind": "unavailable", "route_reason": "The engine has no positioned endpoints for this cable."})
	_draw_cable_runs()
	if can_focus: _update_cable_status()

func _resolve_cables(ids: Array[String], selection_revision: int = -1) -> bool:
	var current := generation
	for offset in range(0, ids.size(), CABLE_REQUEST_BATCH):
		if selection_revision >= 0 and selection_revision != selection_cable_generation: return false
		var result := await api.request("/api/packed/cables/positions", {"cable_ids": ids.slice(offset, offset + CABLE_REQUEST_BATCH)})
		if current != generation: return false
		if selection_revision >= 0 and selection_revision != selection_cable_generation: return false
		if not result.ok:
			_set_status("Endpoint geometry unavailable: " + result.error, true)
			return false
		var error := model.ingest_cable_positions(result.data)
		if not error.is_empty():
			_set_status(error, true)
			return false
	return true

func _toggle_guides() -> void:
	if not fabric_loaded: return
	guide_generation += 1
	var current := guide_generation
	display_cables = not display_cables
	_sync_view_controls()
	if not display_cables:
		displayed_cable_ids.clear()
		_draw_cable_runs()
		_update_cable_status()
		return
	await _load_cables()
	if current != guide_generation: return
	if not cable_loaded:
		display_cables = false
		_sync_view_controls()
		return
	displayed_cable_ids.clear()
	for cable in model.cables:
		if model.cable_in_scope(cable, selected_hall, selected_rack):
			if displayed_cable_ids.size() < MAX_CABLE_GUIDES: displayed_cable_ids.append(str(cable.id))
	var resolved := await _resolve_cables(displayed_cable_ids)
	if current != guide_generation: return
	if not resolved:
		display_cables = false
		displayed_cable_ids.clear()
		_sync_view_controls()
		_draw_cable_runs()
		return
	_draw_cable_runs()
	_update_cable_status()

func _select_logical(id: String) -> void:
	detail_generation += 1
	var current := detail_generation
	selected_id = id
	selected_kind = "logical"
	scene.highlight("")
	_clear_cable_highlight()
	can_focus = false
	inspect_button.disabled = true
	inspect_button.hide()
	simulate_button.hide()
	inspector_kind.text = "LOGICAL PATH"
	inspector_title.text = "Physical realization"
	inspector_text.text = "Loading engine traversal…"
	var result := await api.request("/api/logical/link/" + id.uri_encode())
	if current != detail_generation: return
	if result.ok:
		var error := CompuTwinAPI.document_error("logical_detail", result.data)
		inspector_text.text = CompuTwinDetail.logical(result.data) if error.is_empty() else "[color=#edb18f]%s[/color]" % _escape(error)
	else:
		inspector_text.text = "[color=#edb18f]%s[/color]" % _escape(result.error)

func _select_drift(id: String) -> void:
	detail_generation += 1
	selected_id = id
	selected_kind = "drift"
	scene.highlight("")
	_clear_cable_highlight()
	can_focus = false
	inspect_button.disabled = true
	inspect_button.hide()
	simulate_button.hide()
	for diff in drift.get("diffs", []):
		if str(diff.index) != id: continue
		inspector_kind.text = "OBSERVED DRIFT"
		inspector_title.text = str(diff.get("diff_type", "Difference"))
		var text := "%s\n\n[b]Source[/b]\n%s\n\n[b]Destination[/b]\n%s\n\n" % [_escape(str(diff.get("description", ""))), _escape(str(diff.get("src", ""))), _escape(str(diff.get("dst", "")))]
		for cable_id in diff.get("cable_ids", []):
			text += "[url=cable:%s]%s[/url]\n" % [str(cable_id).uri_encode(), _escape(str(cable_id))]
		text += "\n[b]Evidence[/b]\n" + CompuTwinDetail.evidence(diff.get("details"))
		inspector_text.text = text
		return

func _meta_clicked(meta: Variant) -> void:
	var value := str(meta)
	if value == "properties":
		properties_expanded = not properties_expanded
		_render_entity_properties()
	elif value == "copy-identity":
		DisplayServer.clipboard_set(selected_id)
	elif value.begins_with("cable:"):
		_select_cable(value.trim_prefix("cable:").uri_decode())

func _simulate_selected() -> void:
	if selected_kind != "cable": return
	var id := selected_id
	var current := detail_generation
	simulate_button.disabled = true
	_set_status("Asking the engine to analyze cable failure…")
	var result := await api.request("/api/simulate/cable-cut", {"cable_id": id})
	if current != detail_generation: return
	simulate_button.disabled = false
	if not result.ok:
		inspector_text.text += "\n\n[color=#edb18f]Failure analysis unavailable: %s[/color]" % _escape(result.error)
		_set_status(result.error, true)
		return
	var data: Dictionary = result.data
	var error := CompuTwinAPI.document_error("failure", data)
	if not error.is_empty() or data.get("cable_id") != id:
		if error.is_empty(): error = "The engine returned failure analysis for a different cable."
		inspector_text.text += "\n\n[color=#edb18f]%s[/color]" % _escape(error)
		_set_status(error, true)
		return
	inspector_text.text += "\n\n[b]Cable failure · engine analysis[/b]\nPartition: %s\nIsolated vertices: %s\nRequired compute pairs lost: %s\nLost graph-vertex pairs: %s\nComponents: %s → %s\nSeverity: %.4f\n\nThis analysis does not change the design." % ["Yes" if data.get("causes_partition", false) else "No", data.get("isolated_vertices", "?"), data.get("lost_required_pairs", "?"), data.get("lost_pairs", "?"), data.get("original_components", "?"), data.get("resulting_components", "?"), float(data.get("severity", 0))]
	_set_status("Cable failure analysis complete · design unchanged")

func _web_update(state: Dictionary) -> void:
	var incoming := int(state.get("generation", -1))
	if incoming < web_generation: return
	web_generation = incoming
	if state.get("status") == "ready":
		_set_design_path(str(state.get("source", "")))
		_load_fabric()
	else:
		generation += 1
		detail_generation += 1
		guide_generation += 1
		fabric_loaded = false
		_sync_view_controls()
		_show_error("Waiting for the machine definition", str(state.get("message", "")) + "\nAny visible geometry is from the previous saved definition.")
		busy_open_button.hide()
		busy_retry_button.hide()

func _editor_update(state: Dictionary) -> void:
	if state.status == "ready":
		_open_input(state.source)
	else:
		# Invalidate pending API replies before displaying the last saved geometry.
		generation += 1
		detail_generation += 1
		guide_generation += 1
		fabric_loaded = false
		_stop_owned_engine()
		api.base_url = ""
		_sync_view_controls()
		_show_error("Waiting for the machine definition", str(state.message) + "\nAny visible geometry is from the previous saved definition.")
		busy_open_button.hide()
		busy_retry_button.hide()

func _editor_closed() -> void:
	_stop_owned_engine()
	get_tree().quit()

func _choose_file() -> void:
	if editor_session != null or web_bridge != null:
		_set_status("Select the machine target in VS Code.")
		return
	file_dialog.file_mode = FileDialog.FILE_MODE_OPEN_FILE
	file_dialog.title = "Open CompuTwin topology"
	file_dialog.popup_centered_ratio(0.7)

func _choose_pcb_file() -> void:
	pcb_file_dialog.file_mode = FileDialog.FILE_MODE_OPEN_FILE
	pcb_file_dialog.title = "Open CompuTwin PCB assembly"
	pcb_file_dialog.popup_centered_ratio(0.7)

func _open_pcb_bundle(path: String, view_id: String = "") -> void:
	var bundle_path := path
	if not bundle_path.is_absolute_path():
		bundle_path = DirAccess.open(".").get_current_dir().path_join(bundle_path).simplify_path()
	var candidate := pcb_view
	if candidate == null:
		candidate = PCB_VIEW_WINDOW_SCRIPT.new()
		candidate.explorer_host = workspace.explorer_host
		candidate.inspector_host = workspace.inspector_host
		workspace.center.add_child(candidate)
	var result := candidate.open_bundle(bundle_path, view_id)
	if result != OK:
		var message := "Could not open %s · %s" % [bundle_path.get_file(), candidate.last_error]
		if pcb_view == null:
			candidate.free()
			_set_status(message, true)
		else:
			pcb_status_label.text = message
			pcb_status_label.tooltip_text = bundle_path
			pcb_status_label.add_theme_color_override("font_color", Color("e9ad91"))
		return
	if pcb_view == null:
		pcb_view = candidate
		pcb_view.layout_changed.connect(_pcb_layout_changed)
		_set_pcb_mode(true)
		_pcb_layout_changed(pcb_view.board_select.get_item_text(pcb_view.board_select.selected))
	pcb_status_label.text = bundle_path.get_file()
	pcb_status_label.tooltip_text = bundle_path
	pcb_status_label.add_theme_color_override("font_color", MUTED)

func _pcb_layout_changed(layout_title: String) -> void:
	pcb_subtitle_label.text = layout_title
	get_window().title = "CompuTwin · " + layout_title

func _set_pcb_mode(active: bool) -> void:
	# Keep the fabric controls alive so asynchronous engine results still
	# update the design that will be restored when the board is closed.
	for panel in [fabric_explorer_content, fabric_inspector_content, workspace.viewport_container,
			fabric_overlay, subtitle_label, status_label]:
		panel.visible = not active
	for panel in [workspace.explorer_host, workspace.inspector_host, pcb_subtitle_label, pcb_status_label]:
		panel.visible = active
	workspace.viewport.render_target_update_mode = SubViewport.UPDATE_DISABLED if active else SubViewport.UPDATE_ALWAYS
	file_menu.get_popup().set_item_disabled(file_menu.get_popup().get_item_index(3), not active)
	file_menu.get_popup().set_item_disabled(file_menu.get_popup().get_item_index(1), active)
	_sync_view_controls()

func _close_pcb_view() -> void:
	if pcb_view == null: return
	pcb_view.free()
	pcb_view = null
	_set_pcb_mode(false)
	_set_design_path(design_path)

func _backend_path() -> String:
	if not backend_override.is_empty(): return backend_override
	if not OS.get_environment("COMPUTWIN_BIN").is_empty(): return OS.get_environment("COMPUTWIN_BIN")
	var executable_dir := OS.get_executable_path().get_base_dir()
	for path in [executable_dir.path_join("../Resources/bin/computwin"), executable_dir.path_join("bin/computwin"), executable_dir.path_join("computwin")]:
		if FileAccess.file_exists(path): return path.simplify_path()
	return "computwin"

func _open_input(path: String) -> void:
	generation += 1
	detail_generation += 1
	guide_generation += 1
	fabric_loaded = false
	_sync_view_controls()
	pending_open = path
	_set_design_path(path)
	_stop_owned_engine()
	api.base_url = ""
	session_path = OS.get_user_data_dir().path_join("engine-%d-%d.json" % [OS.get_process_id(), Time.get_ticks_msec()])
	DirAccess.remove_absolute(session_path)
	_show_loading("Opening your design", "The CompuTwin engine is preparing %s…" % path.get_file(), 15)
	var args := PackedStringArray(["view", path, "--no-open", "--exit-on-stdin-close", "--session-file", session_path])
	var encoded_options := OS.get_environment("COMPUTWIN_VIEWER_ARGS")
	var options: Variant = null
	if not encoded_options.is_empty():
		var parser := JSON.new()
		if parser.parse(encoded_options) == OK: options = parser.data
	if options is Array:
		for option in options: args.append(str(option))
	else:
		args.append_array(PackedStringArray(["--port", "0"]))
	var process := OS.execute_with_pipe(_backend_path(), args, false)
	owned_pid = int(process.get("pid", -1))
	engine_stdio = process.get("stdio")
	engine_stderr = process.get("stderr")
	engine_log = ""
	if owned_pid <= 0:
		_show_error("Engine could not start", "Install the CompuTwin desktop bundle or set COMPUTWIN_BIN to the CompuTwin CLI, then retry.")
		return
	startup_time = Time.get_ticks_msec()
	engine_timer.start()

func _poll_engine() -> void:
	if owned_pid <= 0: return
	_drain_engine_output()
	if FileAccess.file_exists(session_path):
		var file := FileAccess.open(session_path, FileAccess.READ)
		if file != null:
			var data: Variant = JSON.parse_string(file.get_as_text())
			if data is Dictionary and data.get("api_url") is String:
				if data.get("version") != 1:
					engine_timer.stop()
					_stop_owned_engine()
					_show_error("Invalid engine session", "unsupported engine session format: found %s, accepted 1" % CompuTwinEditorSession.written_number(data.get("version")))
					return
				engine_timer.stop()
				_set_design_path(str(data.get("input", pending_open)))
				var error := api.configure(data.api_url)
				if not error.is_empty(): _show_error("Invalid engine session", error)
				else: _load_fabric()
				return
	if not OS.is_process_running(owned_pid):
		engine_timer.stop()
		owned_pid = -1
		_show_error("Design could not be opened", "The CompuTwin engine could not open this design. Any visible geometry is from the previous saved definition.\n\n" + engine_log.right(2400))
	elif Time.get_ticks_msec() - startup_time > 120000:
		engine_timer.stop()
		_stop_owned_engine()
		_show_error("Engine startup timed out", "The design did not become ready within two minutes. Larger designs can be built with the CompuTwin CLI first (`computwin build design.v -o design.graph`), then the built graph directory can be opened.")

func _stop_owned_engine() -> void:
	engine_timer.stop()
	# Closing the lifetime pipe asks the backend to stop and remove its
	# temporary files. Keep draining its stderr while it shuts down so a full
	# pipe cannot stall it, and kill it only if it is still running after 2 s.
	if engine_stdio != null: engine_stdio.close()
	engine_stdio = null
	if owned_pid > 0:
		var deadline := Time.get_ticks_msec() + 2000
		while OS.is_process_running(owned_pid) and Time.get_ticks_msec() < deadline:
			_drain_engine_output()
			OS.delay_msec(50)
		if OS.is_process_running(owned_pid): OS.kill(owned_pid)
	owned_pid = -1
	if engine_stderr != null: engine_stderr.close()
	engine_stderr = null
	if not session_path.is_empty(): DirAccess.remove_absolute(session_path)

func _notification(what: int) -> void:
	if what == NOTIFICATION_WM_CLOSE_REQUEST:
		_stop_owned_engine()
		get_tree().quit()

func _exit_tree() -> void:
	_stop_owned_engine()

func _input(event: InputEvent) -> void:
	# SubViewports do not receive a release after a drag crosses into a sidebar.
	if event is InputEventMouseButton and not event.pressed and event.button_index == camera.drag_button:
		if not workspace.viewport_container.get_global_rect().has_point(event.position):
			camera.dragging = false
			camera.drag_button = MOUSE_BUTTON_NONE

func _shortcut_input(event: InputEvent) -> void:
	if event is InputEventKey and event.is_command_or_control_pressed():
		_dispatch_menu_shortcut(event)

func _unhandled_key_input(event: InputEvent) -> void:
	if event is InputEventKey: _dispatch_menu_shortcut(event)

func _dispatch_menu_shortcut(event: InputEventKey) -> void:
	if not event.pressed or event.echo: return
	if file_dialog.visible or pcb_file_dialog.visible or faceplate_dialog.visible or navigation_help.visible or hierarchy_dialog.visible: return
	_sync_view_controls()
	# Menu labels, help and keyboard behavior use the same accelerators. Plain
	# keys reach this only after text fields have had a chance to consume them.
	for menu in [file_menu, view_menu]:
		var popup: PopupMenu = menu.get_popup()
		for index in popup.item_count:
			var accelerator := popup.get_item_accelerator(index)
			if accelerator != 0 and accelerator == event.get_keycode_with_modifiers():
				if not popup.is_item_disabled(index): popup.id_pressed.emit(popup.get_item_id(index))
				get_viewport().set_input_as_handled()
				return

func _capture() -> void:
	await RenderingServer.frame_post_draw
	var image := get_viewport().get_texture().get_image()
	var error := image.save_png(capture_path)
	if error == OK: print("COMPUTWIN_CAPTURE " + capture_path)
	else: push_error("Screenshot failed: " + error_string(error))
	if smoke_test: get_tree().quit(0 if error == OK else 1)

func _run_smoke() -> void:
	await _load_cables()
	var report := {"entities": model.entities.size(), "racks": model.racks.size(), "cables": model.cables.size(), "logical_loaded": not logical.is_empty(), "drift_loaded": not drift.is_empty(), "models": scene.rendered_models, "fallbacks": scene.rendered_fallbacks, "errors": lane_errors.duplicate()}
	if not cable_loaded or not lane_errors.is_empty():
		push_error("COMPUTWIN_SMOKE " + JSON.stringify(report))
		get_tree().quit(1)
		return
	for id in model.ordered_ids:
		var entry: Dictionary = model.entities[id]
		if entry.kind == "device" and str(entry.data.get("node_kind", "")).to_lower() == "switch":
			var detail := await api.request("/api/switch-detail?path=" + id.uri_encode())
			report.switch_detail = detail.ok
			if not detail.ok:
				push_error("Switch detail failed: " + detail.error)
				get_tree().quit(1)
				return
			break
	if not model.cables.is_empty():
		var id := str(model.cables[0].id)
		var resolved := await _resolve_cables([id])
		report.cable_endpoint_request = resolved
		report.cable_endpoint_found = model.cable_positions.has(id)
		var geometry: Dictionary = model.cable_positions.get(id, {})
		report.cable_route_received = geometry.get("route_supplied", false)
		report.cable_route_kind = geometry.get("route_kind", "unavailable")
		report.cable_route_points = geometry.get("points", []).size()
		var cut := await api.request("/api/simulate/cable-cut", {"cable_id": id})
		var cut_valid: bool = cut.ok and CompuTwinAPI.document_error("failure", cut.data).is_empty() and cut.data.get("cable_id") == id
		report.cable_failure = "available" if cut_valid else "unavailable (HTTP %d)" % cut.status
		var cable: Dictionary = model.cable_by_id[id]
		var a: Dictionary = model.connector_by_id.get(str(cable.connector_a), {})
		var b: Dictionary = model.connector_by_id.get(str(cable.connector_b), {})
		var has_authored_positions := a.get("position") is Dictionary and b.get("position") is Dictionary
		var geometry_valid: bool = model.cable_positions.has(id) and report.cable_route_received if has_authored_positions else (not model.cable_positions.has(id) and model.cable_missing_positions.has(id))
		report.cable_geometry = "positioned" if has_authored_positions else "unavailable; exact membership retained"
		if not resolved or a.is_empty() or b.is_empty() or not geometry_valid or (not cut_valid and cut.status != 503):
			push_error("COMPUTWIN_SMOKE " + JSON.stringify(report))
			get_tree().quit(1)
			return
	var ported: Array[String] = []
	for id in model.ordered_ids:
		var entry: Dictionary = model.entities[id]
		if entry.kind == "device" and str(entry.data.get("node_kind", "")).to_lower() == "compute":
			var ports := _device_ports(id)
			if not ports.is_empty(): ported.append(ports[0])
	if ported.size() >= 2:
		var path_result := await api.request(CompuTwinPath.request_path(ported[0], ported[-1], 0, "any", [], []))
		var path_valid: bool = path_result.ok and CompuTwinPath.document_error(path_result.data).is_empty() and path_result.data.hops.size() > 0
		report.path = "available (%d hops, %s)" % [path_result.data.hops.size(), CompuTwinPath.alternative_text(path_result.data)] if path_valid else "unavailable (HTTP %d)" % path_result.status
		if not path_valid:
			push_error("COMPUTWIN_SMOKE " + JSON.stringify(report))
			get_tree().quit(1)
			return
	print("COMPUTWIN_DESKTOP_SMOKE_RECEIPT " + JSON.stringify({"api_url": api.base_url, "owned_backend_pid": owned_pid}))
	print("COMPUTWIN_DESKTOP_SMOKE_PASS " + JSON.stringify(report))
	if capture_path.is_empty(): get_tree().quit(0)

static func _escape(value: String) -> String:
	return value.replace("[", "[lb]")

func _show_faceplate(data: Dictionary) -> void:
	for child in faceplate_dialog.get_children():
		if child is ScrollContainer: child.free()
	faceplate_dialog.title = "%s · switch detail" % str(data.get("name", "Switch"))
	var scroll := ScrollContainer.new()
	scroll.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	scroll.offset_bottom = -45
	faceplate_dialog.add_child(scroll)
	var content := VBoxContainer.new()
	content.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	content.add_theme_constant_override("separation", 16)
	scroll.add_child(content)
	var caption := _label("Exact catalog faceplate · select a port to inspect connectivity", 18)
	content.add_child(caption)
	if not data.get("faceplate") is Dictionary:
		caption.text = "Physical faceplate layout unavailable"
		var missing := _label("No exact catalog geometry matches this switch. The 3D chassis is illustrative. Port connectivity below comes from the engine.")
		missing.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		content.add_child(missing)
	else:
		var plate: Dictionary = data.faceplate
		if plate.get("image_url") is String and not str(plate.image_url).is_empty():
			var photo := TextureRect.new()
			photo.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
			photo.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_CENTERED
			photo.custom_minimum_size = Vector2(700, 120)
			photo.tooltip_text = str(plate.get("image_alt", "Catalog hardware reference"))
			content.add_child(photo)
			_load_catalog_image(str(plate.image_url), photo)
		var grid := GridContainer.new()
		grid.columns = maxi(1, int(plate.get("columns", 1)))
		grid.add_theme_constant_override("h_separation", 5)
		grid.add_theme_constant_override("v_separation", 8)
		content.add_child(grid)
		var port_positions: Dictionary = {}
		var ports: Dictionary = {}
		var cages: Dictionary = {}
		for port in plate.get("ports", []): port_positions[int(port.row) * grid.columns + int(port.column)] = port
		for port in data.get("ports", []): ports[int(port.index)] = port
		for cage in data.get("transceivers", []): cages[int(cage.port_index)] = cage
		for position in grid.columns * maxi(1, int(plate.get("rows", 1))):
			if not port_positions.has(position):
				var spacer := Control.new()
				spacer.custom_minimum_size = Vector2(36, 30)
				grid.add_child(spacer)
				continue
			var port: Dictionary = port_positions[position]
			var info: Dictionary = ports.get(int(port.index), {})
			var cage_box := VBoxContainer.new()
			grid.add_child(cage_box)
			var button := _button(str(port.get("label", int(port.index) + 1)), func():
				inspector_text.text = CompuTwinDetail.detail({"path": selected_id, "ports": [info], "faceplate": plate})
				faceplate_dialog.hide())
			button.custom_minimum_size = Vector2(36, 30)
			button.tooltip_text = str(info.get("path", "")) + "\n" + str(CompuTwinDetail.nonempty(info.get("connected_to")))
			if info.get("connected_to") != null: button.modulate = Color("8bdfdc")
			cage_box.add_child(button)
			if cages.has(int(port.index)):
				for connector in cages[int(port.index)].get("connectors", []):
					var connector_info: Dictionary = connector
					var cage_label := str(cages[int(port.index)].get("port_label", port.get("label", "Unspecified")))
					var breakout := _button(str(connector.get("label", "Connector")), func():
						inspector_text.text = CompuTwinDetail.connector(connector_info, cage_label)
						faceplate_dialog.hide())
					breakout.tooltip_text = str(CompuTwinDetail.nonempty(connector.get("connected_to")))
					breakout.modulate = Color("8bdfdc") if connector.get("connected_to") != null else Color("89939b")
					cage_box.add_child(breakout)
	var detail := RichTextLabel.new()
	detail.bbcode_enabled = true
	detail.fit_content = true
	detail.selection_enabled = true
	detail.custom_minimum_size = Vector2(700, 250)
	detail.text = CompuTwinDetail.detail(data)
	detail.meta_clicked.connect(func(meta): faceplate_dialog.hide(); _meta_clicked(meta))
	content.add_child(detail)
	faceplate_dialog.popup_centered(Vector2i(1100, 650))

func _process(_delta: float) -> void:
	_drain_engine_output()

func _drain_engine_output() -> void:
	for pipe in [engine_stdio, engine_stderr]:
		if pipe == null: continue
		var bytes: PackedByteArray = pipe.get_buffer(8192)
		if not bytes.is_empty():
			engine_log = (engine_log + bytes.get_string_from_utf8()).right(8000)

func _load_catalog_image(url: String, target: TextureRect) -> void:
	if web_bridge != null:
		var result := await web_bridge.request(url, null, true)
		if not is_instance_valid(target): return
		if not result.get("ok", false):
			target.hide()
			return
		var image := Image.new()
		if image.load_webp_from_buffer(Marshalls.base64_to_raw(result.data)) == OK:
			target.texture = ImageTexture.create_from_image(image)
		else: target.hide()
		return
	var address := api.base_url + url if url.begins_with("/") else url
	if not (address.begins_with("http://") or address.begins_with("https://")): return
	var http := HTTPRequest.new()
	http.timeout = 20
	http.body_size_limit = 8 * 1024 * 1024
	add_child(http)
	if http.request(address) != OK:
		http.queue_free()
		return
	var response: Array = await http.request_completed
	http.queue_free()
	if not is_instance_valid(target): return
	if response[0] != HTTPRequest.RESULT_SUCCESS or response[1] != 200:
		target.hide()
		_set_status("Catalog photo unavailable; exact schematic and port data remain available.", true)
		return
	var image := Image.new()
	var bytes: PackedByteArray = response[3]
	var error := image.load_webp_from_buffer(bytes) if url.get_extension().to_lower() == "webp" else image.load_png_from_buffer(bytes)
	if error != OK and url.get_extension().to_lower() in ["jpg", "jpeg"]: error = image.load_jpg_from_buffer(bytes)
	if error == OK: target.texture = ImageTexture.create_from_image(image)
	else: target.hide()

func _set_design_path(path: String) -> void:
	design_path = path
	if pcb_view == null:
		get_window().title = "CompuTwin · " + (path.get_file() if not path.is_empty() else "Fabric explorer")
	if subtitle_label != null and not path.is_empty():
		subtitle_label.text = path.get_file()
		subtitle_label.tooltip_text = path

func _open_hierarchy() -> void:
	if not fabric_loaded:
		_set_status("Open a model before exploring its hierarchy.")
		return
	hierarchy_explorer.api = api
	hierarchy_dialog.popup_centered(Vector2i(800, 600))
	await hierarchy_explorer.open_halls(model.halls)

func _hierarchy_selected(entity: Dictionary) -> void:
	var identity := str(entity.path) if entity.type == "hierarchy" else str(entity.owner_path)
	if entity.type == "hierarchy" and model.entities.has(identity):
		_select_entity(identity)
		_focus_selection()
	# Internal components have no asserted physical geometry. Keep their exact
	# owner/component identity in the hierarchy panel instead of inventing a mesh.
