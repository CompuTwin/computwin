class_name CompuTwinPcbViewWindow
extends Control

signal pin_selected(board_id: String, part_id: String, pin_name: String, net: String)
signal part_selected(board_id: String, part_id: String)
signal destination_selected(board_id: String, part_id: String, pin_name: String, net: String)
signal layout_changed(title: String)

const FORMAT := "computwin.pcb-view.v1"
const PACKAGES = preload("res://scripts/pcb_package_art.gd")
const MM_SCALE := 0.01
const BOARD_THICKNESS := 0.08
const TOP_Y := 0.07
const LAYER_PINS := 1
const LAYER_PARTS := 2
const LAYER_BOARD := 4

var last_error := ""
var bundle: Dictionary = {}
var layouts: Array = []
var assembly_bounds := AABB()
var geometry_note: Label
var isolate_button: Button
var show_all_button: Button
var copper_select: OptionButton
var display_thickness := BOARD_THICKNESS
var copper_mesh: MeshInstance3D
var list_title: Label
var current_board: Dictionary = {}
var selected_part := ""
var selected_pin := ""
var selected_net := ""
var underside := false
var show_wires := true
var show_labels := false
var previous_copper := false
var camera_yaw := 0.45
var camera_pitch := 0.72
var camera_distance := 2.0
var camera_target := Vector3.ZERO
var _pin_face_camera_side := 0
var dragging := false
var drag_origin := Vector2.ZERO
var drag_button := MOUSE_BUTTON_NONE
var camera: Camera3D
var viewport: SubViewport
var viewport_host: SubViewportContainer
var board_root: Node3D
var pin_nodes: Dictionary = {}
var part_nodes: Dictionary = {}
var part_boxes: Dictionary = {}
var part_labels: Dictionary = {}
var net_meshes: Dictionary = {}
var net_path_metadata: Dictionary = {}
var bus_nodes: Array[Dictionary] = []
var selected_bus_net := ""
var selected_bus_tap: Dictionary = {}
var material_cache: Dictionary = {}
var terminal_mesh_cache: Dictionary = {}
var list_records: Array[Dictionary] = []
var mating: Dictionary = {}
var preferred_layout: Dictionary = {}
var trace_slot := -1
var sidebar: VBoxContainer
var status_label: Label
var filter_edit: LineEdit
var destination_list: ItemList
var board_select: OptionButton
var face_button: Button
var wires_button: Button
var labels_button: Button
## Optional parent-owned docks. Set these before adding this control to the tree.
var explorer_host: Container
var inspector_host: Container
var explorer_list: ItemList
var explorer_root: VBoxContainer
var inspector_root: VBoxContainer
var _external_controls: Array[Control] = []
var inspector_scroll: ScrollContainer
var last_pick_used_physics := false

func _init() -> void:
	custom_minimum_size = Vector2(480, 360)
	size_flags_horizontal = Control.SIZE_EXPAND_FILL
	size_flags_vertical = Control.SIZE_EXPAND_FILL

func _ready() -> void:
	_build_ui()
	_build_scene()

func _exit_tree() -> void:
	# Controls are parented to host-owned containers, so explicitly release our
	# UI and disconnect callbacks when this view is replaced or closed.
	for control in _external_controls:
		if is_instance_valid(control):
			var host := control.get_parent()
			if host != null:
				host.remove_child(control)
			control.free()
	_external_controls.clear()
	explorer_list = null
	inspector_root = null

func open_bundle(path: String, view_id: String = "") -> Error:
	if not is_inside_tree():
		last_error = "PCB viewer must be added to the scene tree before opening a bundle."
		return ERR_UNCONFIGURED
	var file := FileAccess.open(path, FileAccess.READ)
	if file == null:
		last_error = "Could not open PCB bundle: %s" % error_string(FileAccess.get_open_error())
		return FileAccess.get_open_error()
	var parsed: Variant = JSON.parse_string(file.get_as_text())
	if not parsed is Dictionary:
		last_error = "PCB bundle must contain a JSON object."
		return ERR_PARSE_ERROR
	var validation := validate_bundle(parsed)
	if validation != "":
		last_error = validation
		return ERR_INVALID_DATA
	var next_layouts: Array = parsed.get("boards", []).duplicate()
	next_layouts.append_array(parsed.get("assemblies", []))
	var initial := 0
	if view_id != "":
		initial = -1
		for i in next_layouts.size():
			if str(next_layouts[i].get("id", "")) == view_id:
				initial = i
				break
		if initial < 0:
			last_error = "Unknown layout: %s" % view_id
			return ERR_DOES_NOT_EXIST
	last_error = ""
	# Do not change the active bundle or selection until the requested layout is
	# known to exist. This also keeps an invalid load from resetting the UI.
	bundle = parsed
	mating.clear()
	preferred_layout.clear()
	trace_slot = -1
	for link in bundle.get("connections", []):
		for side in ["a", "b"]:
			var contact: Array = link[side]
			var target: Array = link["b" if side == "a" else "a"]
			var key := JSON.stringify(contact)
			if not mating.has(key):
				mating[key] = []
			mating[key].append({"type":"mate", "board":target[0], "part":target[1],
				"pin":target[2], "slot":int(link.slot), "label":str(link.label)})
	layouts = next_layouts
	board_select.clear()
	for board in layouts:
		board_select.add_item(_layout_title(board))
	current_board = layouts[initial]
	board_select.select(initial)
	selected_part = ""
	selected_pin = ""
	selected_net = ""
	_show_board()
	_refresh_explorer()
	layout_changed.emit(_layout_title(current_board))
	return OK

func _layout_title(layout: Dictionary) -> String:
	return str(layout.get("title", layout.get("id", "Untitled layout")))

static func validate_bundle(value: Dictionary) -> String:
	if value.get("format", "") != FORMAT:
		return "Unsupported PCB bundle format; expected %s." % FORMAT
	if not value.get("boards", []) is Array or not value.get("assemblies", []) is Array:
		return "Expected arrays of boards and assemblies."
	if value.get("boards", []).is_empty() and value.get("assemblies", []).is_empty():
		return "PCB bundle must contain at least one board or assembly."
	var board_ids := {}
	var contacts_by_board := {}
	for board in value.get("boards", []):
		if not board is Dictionary:
			return "Each board must be an object."
		for key in ["id", "widthMm", "heightMm", "pitchMm", "parts", "nets"]:
			if not board.has(key):
				return "Board is missing required field '%s'." % key
		if str(board.id).is_empty() or board_ids.has(str(board.id)):
			return "Board IDs must be non-empty and unique."
		board_ids[str(board.id)] = true
		if not _positive_number(board.widthMm) or not _positive_number(board.heightMm) or not _positive_number(board.pitchMm):
			return "Board %s dimensions and pitch must be positive numbers." % board.id
		if not board.parts is Array or not board.nets is Dictionary:
			return "Board %s parts/nets fields have the wrong type." % board.id
		if board.has("holeField"):
			var field: Variant = board.holeField
			if not field is Dictionary or not _positive_number(field.get("columns")) or not _positive_number(field.get("rows")):
				return "Invalid perforation grid for %s." % board.id
		if board.has("thicknessMm") and not _positive_number(board.thicknessMm): return "Invalid board thickness."
		if board.has("outlineMm"):
			if not board.outlineMm is Array or board.outlineMm.size() < 3: return "Expected a board perimeter polygon."
			for point in board.outlineMm:
				if not _numbers(point, 2): return "Invalid board perimeter vertex."
		if board.has("copper") and not _valid_copper(board.copper):
			return "Malformed copper layer geometry on %s." % board.id
		var part_ids := {}
		var pin_ids := {}
		for part in board.parts:
			if not part is Dictionary or not part.has("id") or not part.has("kind") or not part.has("pins"):
				return "Board %s has a malformed part." % board.id
			var part_id := str(part.id)
			if part_id.is_empty() or part_ids.has(part_id):
				return "Board %s part IDs must be non-empty and unique." % board.id
			part_ids[part_id] = true
			for field in ["xMm", "yMm", "widthMm", "heightMm"]:
				if not part.has(field) or not _finite_number(part[field]):
					return "Part %s needs numeric %s geometry." % [part_id, field]
			if not part.pins is Array:
				return "Part %s pins must be an array." % part_id
			for pin in part.pins:
				if not pin is Dictionary or not pin.has("name") or not pin.has("xMm") or not pin.has("yMm"):
					return "Part %s contains a malformed pin." % part_id
				var key := part_id + "\u001f" + str(pin.name)
				if pin_ids.has(key):
					return "Part %s has duplicate pin %s." % [part_id, pin.name]
				pin_ids[key] = true
				if not _finite_number(pin.xMm) or not _finite_number(pin.yMm):
					return "Pin %s on %s needs numeric board coordinates." % [pin.name, part_id]
				if pin.get("termination", "unused") not in ["wrap", "solder", "unused"]:
					return "Pin %s on %s has an unsupported termination." % [pin.name, part_id]
		contacts_by_board[str(board.id)] = pin_ids
		var membership := {}
		for net_name in board.nets:
			if not board.nets[net_name] is Array:
				return "Net %s contacts must be an array." % net_name
			for contact in board.nets[net_name]:
				if not contact is Array or contact.size() != 2:
					return "Net %s contacts must be [partId, pinName] pairs." % net_name
				var contact_key := str(contact[0]) + "\u001f" + str(contact[1])
				if not pin_ids.has(contact_key):
					return "Net %s references missing pin %s.%s." % [net_name, contact[0], contact[1]]
				if membership.has(contact_key):
					return "Pin %s.%s is assigned to more than one net." % [contact[0], contact[1]]
				membership[contact_key] = str(net_name)
		for part in board.parts:
			for pin in part.pins:
				var contact_key := str(part.id) + "\u001f" + str(pin.name)
				var declared_net = pin.get("net", null)
				if declared_net == null:
					if membership.has(contact_key): return "Unassigned pin %s.%s appears in net contacts." % [part.id, pin.name]
				elif str(declared_net).is_empty() or not membership.has(contact_key) or membership[contact_key] != str(declared_net):
					return "Pin %s.%s net field does not match nets membership." % [part.id, pin.name]
		if board.has("powerBuses"):
			var buses: Variant = board.powerBuses
			if not buses is Dictionary:
				return "Board %s powerBuses must be an object." % board.id
			for net_variant in buses:
				var net := str(net_variant)
				var bus: Variant = buses[net_variant]
				if not board.nets.has(net) or not bus is Dictionary or bus.get("side") != "bottom":
					return "Invalid underside power bus for net %s." % net
				if not bus.has("entryMm") or not _point2(bus.entryMm) or not bus.get("trunkMm") is Array or bus.trunkMm.size() < 2 or not bus.get("taps") is Array:
					return "Malformed power bus geometry for net %s." % net
				for point in bus.trunkMm:
					if not _point2(point): return "Invalid trunk coordinate for net %s." % net
				if not bus.get("taps") is Array: return "Power bus taps must be an array."
				var tap_ids := {}
				var routed_contacts := {}
				for tap in bus.taps:
					if not tap is Dictionary or not tap.get("id") is String or tap.id.is_empty() or tap_ids.has(tap.id):
						return "Power bus tap IDs must be non-empty and unique for net %s." % net
					tap_ids[tap.id] = true
					if not _point2(tap.get("atMm")) or not tap.get("contacts") is Array or tap.contacts.is_empty() or not tap.get("pathsMm") is Array:
						return "Malformed tap %s on net %s." % [tap.id, net]
					for contact in tap.contacts:
						if not contact is Array or contact.size() != 2 or not pin_ids.has(str(contact[0]) + "\u001f" + str(contact[1])) or membership.get(str(contact[0]) + "\u001f" + str(contact[1]), "") != net:
							return "Tap %s references a missing or unrelated pin." % tap.id
						var contact_key := str(contact[0]) + "\u001f" + str(contact[1])
						if routed_contacts.has(contact_key): return "Power bus contact %s is assigned to multiple taps." % contact_key
						routed_contacts[contact_key] = true
					for path in tap.pathsMm:
						if not path is Array or path.size() < 2: return "Malformed local route on tap %s." % tap.id
						for point in path:
							if not _point2(point): return "Invalid local route coordinate on tap %s." % tap.id
				for contact in board.nets[net]:
					if not routed_contacts.has(str(contact[0]) + "\u001f" + str(contact[1])):
						return "Power bus %s does not assign every net contact to a tap." % net
	for assembly in value.get("assemblies", []):
		if not assembly is Dictionary or not assembly.get("id") is String or assembly.id.is_empty() or board_ids.has(assembly.id):
			return "Assembly IDs must be non-empty and unique."
		board_ids[assembly.id] = true
		if not assembly.get("items") is Array or assembly.items.is_empty():
			return "Assembly %s requires placed items." % assembly.id
		var ids := {}
		for item in assembly.items:
			if not item is Dictionary or not item.get("id") is String or item.id.is_empty() or ids.has(item.id):
				return "Invalid or duplicate item in %s." % assembly.id
			ids[item.id] = true
			for field in ["centerMm", "sizeMm", "rotationDeg"]:
				var vec: Variant = item.get(field, [0, 0, 0] if field == "rotationDeg" else null)
				if not vec is Array or vec.size() != 3: return "Invalid %s on %s." % [field, item.id]
				for n in vec:
					if not _finite_number(n) or (field == "sizeMm" and n <= 0): return "Invalid dimension on %s." % item.id
			if item.has("trianglesMm"):
				if not item.trianglesMm is Array or item.trianglesMm.is_empty() or item.trianglesMm.size() % 3 != 0: return "Invalid triangle list on %s." % item.id
				for point in item.trianglesMm:
					if not point is Array or point.size() != 3: return "Invalid triangle on %s." % item.id
					for n in point:
						if not _finite_number(n): return "Invalid triangle coordinate."
			if item.has("boardId") and not contacts_by_board.has(str(item.boardId)):
				return "Unknown board on %s." % item.id
	if not value.get("connections", []) is Array:
		return "Board connections must be an array."
	for link in value.get("connections", []):
		if not link is Dictionary or not _finite_number(link.get("slot")) or not link.get("label") is String:
			return "Invalid mating connection."
		for side in ["a", "b"]:
			var contact: Variant = link.get(side)
			if not contact is Array or contact.size() != 3:
				return "Expected a board, part and pin for each mating contact."
			var candidates: Dictionary = contacts_by_board.get(str(contact[0]), {})
			if not candidates.has(str(contact[1]) + "\u001f" + str(contact[2])):
				return "Mating connection references an unknown terminal: %s" % str(contact)
	return ""

static func _numbers(values: Variant, count: int) -> bool:
	if not values is Array or values.size() < count: return false
	for i in count:
		if not _finite_number(values[i]): return false
	return true

static func _point2(values: Variant) -> bool:
	return values is Array and values.size() == 2 and _finite_number(values[0]) and _finite_number(values[1])


static func _valid_layer(index: Variant, count: int) -> bool:
	return _finite_number(index) and index == int(index) and index >= 0 and index < count

static func _valid_copper(copper: Variant) -> bool:
	if not copper is Dictionary: return false
	for field in ["layers", "tracks", "vias", "zones"]:
		if not copper.get(field) is Array: return false
	var count: int = copper.layers.size()
	if count == 0: return false
	for name in copper.layers:
		if not name is String or name.is_empty(): return false
	for track in copper.tracks:
		if not _numbers(track, 6) or track[4] <= 0 or not _valid_layer(track[5], count): return false
	for via in copper.vias:
		if not _numbers(via, 4) or via[2] <= 0: return false
	for zone in copper.zones:
		if not zone is Dictionary or not _valid_layer(zone.get("layer"), count) or not zone.get("pts") is Array: return false
		for point in zone.pts:
			if not _numbers(point, 2): return false
	return true

static func _positive_number(value: Variant) -> bool:
	return _finite_number(value) and float(value) > 0.0

static func _finite_number(value: Variant) -> bool:
	return (value is int or value is float) and is_finite(float(value))

func _build_ui() -> void:
	var margin := MarginContainer.new()
	margin.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	for edge in ["left", "right", "top", "bottom"]:
		margin.add_theme_constant_override("margin_" + edge, 12)
	add_child(margin)
	var root := HBoxContainer.new()
	root.add_theme_constant_override("separation", 14)
	margin.add_child(root)
	var left := VBoxContainer.new()
	left.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	left.size_flags_vertical = Control.SIZE_EXPAND_FILL
	root.add_child(left)
	var toolbar := HFlowContainer.new()
	toolbar.add_theme_constant_override("h_separation", 8)
	left.add_child(toolbar)
	board_select = OptionButton.new()
	board_select.item_selected.connect(_on_board_changed)
	toolbar.add_child(board_select)
	if explorer_host != null:
		explorer_host.visibility_changed.connect(_update_layout_selector_visibility)
	face_button = Button.new()
	face_button.text = "Show underside"
	face_button.pressed.connect(_toggle_face)
	toolbar.add_child(face_button)
	wires_button = Button.new()
	wires_button.text = "Signal wires: on"
	wires_button.toggle_mode = true
	wires_button.button_pressed = true
	wires_button.toggled.connect(_toggle_wires)
	toolbar.add_child(wires_button)
	copper_select = OptionButton.new()
	copper_select.visible = false
	copper_select.item_selected.connect(_set_copper_layer)
	toolbar.add_child(copper_select)
	isolate_button = Button.new()
	isolate_button.text = "Isolate item"
	isolate_button.pressed.connect(_isolate_item)
	toolbar.add_child(isolate_button)
	show_all_button = Button.new()
	show_all_button.text = "Show all"
	show_all_button.pressed.connect(_show_all_items)
	toolbar.add_child(show_all_button)
	var fit_button := Button.new()
	fit_button.text = "Fit"
	fit_button.pressed.connect(_fit_camera)
	toolbar.add_child(fit_button)
	status_label = Label.new()
	status_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	status_label.text = "Open a computwin.pcb-view.v1 bundle."
	status_label.clip_text = true
	viewport_host = SubViewportContainer.new()
	viewport_host.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	viewport_host.size_flags_vertical = Control.SIZE_EXPAND_FILL
	viewport_host.stretch = true
	viewport_host.gui_input.connect(_on_viewport_input)
	left.add_child(viewport_host)
	left.add_child(status_label)
	viewport = SubViewport.new()
	viewport.size = Vector2i(800, 700)
	viewport.own_world_3d = true
	viewport.render_target_update_mode = SubViewport.UPDATE_ALWAYS
	viewport_host.add_child(viewport)
	if inspector_host == null:
		var scroll := ScrollContainer.new()
		scroll.custom_minimum_size.x = 318
		scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
		scroll.size_flags_vertical = Control.SIZE_EXPAND_FILL
		root.add_child(scroll)
		sidebar = VBoxContainer.new()
		sidebar.custom_minimum_size.x = 282
		sidebar.add_theme_constant_override("separation", 9)
		sidebar.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		scroll.add_child(sidebar)
	else:
		inspector_scroll = ScrollContainer.new()
		inspector_scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
		inspector_scroll.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		inspector_scroll.size_flags_vertical = Control.SIZE_EXPAND_FILL
		inspector_host.add_child(inspector_scroll)
		_external_controls.append(inspector_scroll)
		inspector_root = VBoxContainer.new()
		inspector_root.add_theme_constant_override("separation", 9)
		inspector_root.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		inspector_root.size_flags_vertical = Control.SIZE_EXPAND_FILL
		inspector_scroll.add_child(inspector_root)
		sidebar = inspector_root
	_build_explorer_dock()
	var heading := Label.new()
	heading.text = "Board inspection"
	heading.add_theme_font_size_override("font_size", 20)
	sidebar.add_child(heading)
	geometry_note = Label.new()
	geometry_note.text = "Package heights and wire paths are illustrative."
	geometry_note.add_theme_font_size_override("font_size", 13)
	geometry_note.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	sidebar.add_child(geometry_note)
	labels_button = Button.new()
	labels_button.name = "LabelsToggle"
	labels_button.text = "Labels: off"
	labels_button.toggle_mode = true
	labels_button.button_pressed = false
	labels_button.toggled.connect(_toggle_labels)
	sidebar.add_child(labels_button)
	filter_edit = LineEdit.new()
	filter_edit.placeholder_text = "Filter parts, pins, or nets"
	filter_edit.text_changed.connect(_refresh_list)
	sidebar.add_child(filter_edit)
	var selected_label := Label.new()
	selected_label.name = "SelectedSummary"
	selected_label.text = "Select a terminal in the board or list."
	selected_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	sidebar.add_child(selected_label)
	list_title = Label.new()
	list_title.text = "Terminals and destinations"
	sidebar.add_child(list_title)
	destination_list = ItemList.new()
	destination_list.custom_minimum_size.y = 160 if inspector_host != null else 480
	destination_list.size_flags_vertical = Control.SIZE_EXPAND_FILL
	destination_list.item_selected.connect(_on_list_selected)
	destination_list.item_activated.connect(_on_item_activated)
	sidebar.add_child(destination_list)

func _build_explorer_dock() -> void:
	if explorer_host == null:
		return
	explorer_root = VBoxContainer.new()
	explorer_root.add_theme_constant_override("separation", 8)
	explorer_root.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	explorer_root.size_flags_vertical = Control.SIZE_EXPAND_FILL
	explorer_host.add_child(explorer_root)
	_external_controls.append(explorer_root)
	var heading := Label.new()
	heading.text = "Boards and assemblies"
	heading.add_theme_font_size_override("font_size", 18)
	explorer_root.add_child(heading)
	explorer_list = ItemList.new()
	explorer_list.size_flags_vertical = Control.SIZE_EXPAND_FILL
	explorer_list.item_selected.connect(_select_layout)
	explorer_root.add_child(explorer_list)

func _refresh_explorer() -> void:
	if explorer_list == null:
		return
	explorer_list.clear()
	for i in layouts.size():
		var layout: Dictionary = layouts[i]
		explorer_list.add_item(_layout_title(layout))
		if str(layout.id) == str(current_board.get("id", "")):
			explorer_list.select(i)
	_update_layout_selector_visibility()

func _update_layout_selector_visibility() -> void:
	if board_select == null:
		return
	board_select.visible = explorer_host == null or not explorer_host.is_visible_in_tree()

func _select_layout(index: int) -> void:
	if index < 0 or index >= layouts.size():
		return
	board_select.select(index)
	_on_board_changed(index)

func _build_scene() -> void:
	# Keep the board scene and its camera independent of the fabric scene.
	var environment := Environment.new()
	environment.background_mode = Environment.BG_COLOR
	environment.background_color = Color("dfe7e6")
	environment.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
	environment.ambient_light_color = Color.WHITE
	environment.ambient_light_energy = 0.75
	var root := Node3D.new()
	viewport.add_child(root)
	var light := DirectionalLight3D.new()
	light.rotation_degrees = Vector3(-45, 25, 0)
	light.light_energy = 1.2
	root.add_child(light)
	camera = Camera3D.new()
	camera.environment = environment
	camera.current = true
	camera.fov = 42
	root.add_child(camera)
	board_root = Node3D.new()
	root.add_child(board_root)

func _show_board() -> void:
	if board_root == null: return
	for child in board_root.get_children():
		child.free()
	pin_nodes.clear()
	bus_nodes.clear()
	selected_bus_net = ""
	selected_bus_tap = {}
	_pin_face_camera_side = 0
	part_nodes.clear()
	part_boxes.clear()
	part_labels.clear()
	net_meshes.clear()
	net_path_metadata.clear()
	var is_assembly := current_board.has("items")
	isolate_button.visible = is_assembly
	show_all_button.visible = is_assembly
	isolate_button.disabled = true
	show_all_button.disabled = true
	copper_mesh = null
	copper_select.clear()
	copper_select.visible = current_board.has("copper")
	if previous_copper != copper_select.visible:
		show_wires = not copper_select.visible
		wires_button.set_pressed_no_signal(show_wires)
		wires_button.text = "Signal wires: on" if show_wires else "Signal wires: off"
	previous_copper = copper_select.visible
	if copper_select.visible:
		copper_select.add_item("Components")
		for layer in current_board.copper.layers: copper_select.add_item(str(layer))
	face_button.visible = not is_assembly and current_board.get("layoutMode") != "logical"
	wires_button.visible = not is_assembly
	if labels_button != null:
		labels_button.visible = not is_assembly
	geometry_note.text = str(current_board.get("note", "Placed component envelopes." if is_assembly else "Package heights and wire paths are illustrative."))
	list_title.text = "Placed items" if is_assembly else "Terminals and destinations"
	filter_edit.placeholder_text = "Filter placed items" if is_assembly else "Filter parts, pins, or nets"
	if is_assembly or current_board.get("layoutMode") == "logical":
		underside = false
		face_button.text = "Show underside"
		if camera_pitch < 0: camera_pitch = 0.72
	if is_assembly:
		_show_assembly()
		return
	var width := float(current_board.widthMm) * MM_SCALE
	var height := float(current_board.heightMm) * MM_SCALE
	display_thickness = float(current_board.get("thicknessMm", BOARD_THICKNESS / MM_SCALE)) * MM_SCALE
	var board_mesh := BoxMesh.new()
	board_mesh.size = Vector3(width, display_thickness, height)
	var board := MeshInstance3D.new()
	board.mesh = board_mesh
	if current_board.has("outlineMm"):
		var extrusion := CSGPolygon3D.new()
		var polygon := PackedVector2Array()
		for point in current_board.outlineMm:
			polygon.append(Vector2(float(point[0])*MM_SCALE - width/2, float(point[1])*MM_SCALE - height/2))
		extrusion.polygon = polygon
		extrusion.depth = display_thickness
		extrusion.rotation.x = PI/2
		extrusion.position.y = -display_thickness/2
		extrusion.material = _material(Color("28714d"), 0.78)
		board.add_child(extrusion)
		board.mesh = null
	board.material_override = _material(Color("28714d"), 0.78)
	board.position.y = 0.0
	board.name = "IllustrativeBoard"
	board_root.add_child(board)
	var collider := StaticBody3D.new()
	collider.collision_layer = LAYER_BOARD
	var shape := CollisionShape3D.new()
	var box_shape := BoxShape3D.new()
	box_shape.size = board_mesh.size
	shape.shape = box_shape
	collider.add_child(shape)
	board_root.add_child(collider)
	var field := PACKAGES.hole_field(current_board, MM_SCALE, BOARD_THICKNESS)
	if field != null:
		board_root.add_child(field)
	if current_board.has("holeField"):
		board_root.add_child(PACKAGES.termination_field(current_board, MM_SCALE, BOARD_THICKNESS))
	for part in current_board.parts:
		_build_part(part, width, height)
	_build_nets(width, height)
	_build_power_buses(width, height)
	camera_target = Vector3.ZERO
	_fit_camera()
	_refresh_list()
	_refresh_selection()

static func _vec(values: Array) -> Vector3:
	return Vector3(float(values[0]), float(values[1]), float(values[2]))

func _show_assembly() -> void:
	for item in current_board.items:
		var size_mm := _vec(item.sizeMm)
		var body := StaticBody3D.new()
		body.position = _vec(item.centerMm) * MM_SCALE
		body.rotation_degrees = _vec(item.get("rotationDeg", [0, 0, 0]))
		body.set_meta("assembly_item", item)
		var box := BoxMesh.new()
		box.size = size_mm * MM_SCALE
		var mesh := MeshInstance3D.new()
		mesh.mesh = box
		if item.has("trianglesMm"):
			var vertices := PackedVector3Array()
			for point in item.trianglesMm:
				vertices.append(body.transform.affine_inverse() * (_vec(point) * MM_SCALE))
			var art := SurfaceTool.new()
			art.begin(Mesh.PRIMITIVE_TRIANGLES)
			# Convert authoring-space CCW triangles to the Godot front face.
			for i in range(0, vertices.size(), 3):
				for offset in [0, 2, 1]: art.add_vertex(vertices[i + offset])
			art.generate_normals()
			mesh.mesh = art.commit()
		mesh.material_override = _material(Color.from_string(str(item.get("color", "#617a83")), Color.SLATE_GRAY), 0.65)
		body.add_child(mesh)
		var collision := CollisionShape3D.new()
		var shape := BoxShape3D.new()
		shape.size = box.size
		collision.shape = shape
		body.add_child(collision)
		board_root.add_child(body)
		var bounds := body.transform * box.get_aabb()
		assembly_bounds = bounds if part_nodes.is_empty() else assembly_bounds.merge(bounds)
		part_nodes[item.id] = mesh
	_fit_camera()
	_refresh_list()
	sidebar.get_node("SelectedSummary").text = "Select a placed item to inspect its dimensions."
	status_label.text = "%d placed items    ·    Drag to orbit    ·    Shift-drag to pan    ·    Scroll or pinch to zoom" % current_board.items.size()

func _inspect_item(item: Dictionary) -> void:
	for id in [selected_part, item.id]:
		if part_nodes.has(id):
			var mesh: MeshInstance3D = part_nodes[id]
			mesh.material_overlay = _unshaded(Color("f4a623")) if id == item.id else null
	selected_part = str(item.id)
	isolate_button.disabled = false
	if not show_all_button.disabled: _isolate_item()
	var c := _vec(item.centerMm)
	var d := _vec(item.sizeMm)
	sidebar.get_node("SelectedSummary").text = "%s · %s\nCenter (%.2f, %.2f, %.2f) mm\nSize %.2f × %.2f × %.2f mm" % [item.id, item.get("label", item.id), c.x, c.y, c.z, d.x, d.y, d.z]
	if item.has("note"): sidebar.get_node("SelectedSummary").text += "\n" + str(item.note)
	if item.has("boardId"): sidebar.get_node("SelectedSummary").text += "\nDouble-click its list entry to inspect the board."

func _isolate_item() -> void:
	if not part_nodes.has(selected_part): return
	for id in part_nodes:
		var mesh: MeshInstance3D = part_nodes[id]
		var body: StaticBody3D = mesh.get_parent()
		body.visible = id == selected_part
		body.collision_layer = 1 if body.visible else 0
	var selected: MeshInstance3D = part_nodes[selected_part]
	var bounds := selected.global_transform * selected.get_aabb()
	camera_target = bounds.get_center()
	camera_distance = maxf(0.03, bounds.size.length() * 1.55)
	_update_camera()
	show_all_button.disabled = false

func _show_all_items() -> void:
	for mesh in part_nodes.values():
		var body: StaticBody3D = mesh.get_parent()
		body.visible = true
		body.collision_layer = 1
	show_all_button.disabled = true
	_fit_camera()

func _build_part(part: Dictionary, width: float, height: float) -> void:
	var part_id := str(part.id)
	var side := str(part.get("side", "top"))
	var x := (float(part.xMm) + float(part.widthMm) / 2.0) * MM_SCALE - width / 2.0
	var z := (float(part.yMm) + float(part.heightMm) / 2.0) * MM_SCALE - height / 2.0
	var visual := PACKAGES.create(part, MM_SCALE)
	var body_y := display_thickness * 0.5
	if visual == null:
		var part_mesh := BoxMesh.new()
		var body_height := 0.035
		if current_board.has("copper"):
			body_height = clampf(minf(float(part.widthMm),float(part.heightMm))*0.35, 0.2, 3.5) * MM_SCALE
		part_mesh.size = Vector3(float(part.widthMm) * MM_SCALE, body_height, float(part.heightMm) * MM_SCALE)
		var box := MeshInstance3D.new()
		box.mesh = part_mesh
		box.material_override = _material(_part_color(str(part.kind)), 0.42)
		visual = box
		body_y += part_mesh.size.y * 0.5
	var body := StaticBody3D.new()
	body.collision_layer = LAYER_PARTS
	body.set_meta("part_id", part_id)
	if side == "bottom":
		body_y = -body_y
		body.rotate_x(PI)
	body.position = Vector3(x, body_y, z)
	body.name = "Part_%s" % part_id.validate_node_name()
	body.add_child(visual)
	var meshes := _part_meshes(visual)
	var local_bounds := _visual_local_aabb(visual, meshes)
	var collision := CollisionShape3D.new()
	var box_shape := BoxShape3D.new()
	box_shape.size = local_bounds.size
	collision.shape = box_shape
	collision.transform = visual.transform * Transform3D(Basis.IDENTITY, local_bounds.get_center())
	body.add_child(collision)
	board_root.add_child(body)
	part_nodes[part_id] = body
	part_boxes[part_id] = {
		"body": body,
		"collision": collision,
		"size": local_bounds.size,
		"part": part,
		"meshes": meshes,
		"side": side,
	}
	var world_box := (body.transform * collision.transform) * AABB(-local_bounds.size * 0.5, local_bounds.size)
	var label := Label3D.new()
	label.name = "PartLabel_%s" % part_id.validate_node_name()
	label.text = part_id
	label.font_size = 30
	label.pixel_size = 0.0007
	label.billboard = BaseMaterial3D.BILLBOARD_ENABLED
	label.no_depth_test = true
	label.render_priority = 11
	label.modulate = Color("172126")
	label.outline_modulate = Color("f5f8f8")
	label.outline_size = 8
	var label_y := world_box.position.y - 0.008 if side == "bottom" else world_box.end.y + 0.008
	label.position = Vector3(x, label_y, z)
	label.visible = false
	board_root.add_child(label)
	part_labels[part_id] = {"node": label, "side": side}
	for pin in part.pins:
		_build_pin(part, pin, width, height)

static func _part_meshes(root: Node3D) -> Array[MeshInstance3D]:
	var result: Array[MeshInstance3D] = []
	if root is MeshInstance3D:
		result.append(root as MeshInstance3D)
	for child in root.find_children("*", "MeshInstance3D", true, false):
		result.append(child as MeshInstance3D)
	return result

static func _visual_local_aabb(visual: Node3D, meshes: Array[MeshInstance3D]) -> AABB:
	var has_bounds := false
	var combined := AABB()
	for mesh in meshes:
		var rel := Transform3D.IDENTITY
		var cur: Node = mesh
		while cur != null and cur != visual:
			if cur is Node3D:
				rel = (cur as Node3D).transform * rel
			cur = cur.get_parent()
		var box := rel * mesh.get_aabb()
		combined = box if not has_bounds else combined.merge(box)
		has_bounds = true
	return combined if has_bounds else AABB(Vector3(-0.005, -0.005, -0.005), Vector3(0.01, 0.01, 0.01))

func _build_pin(part: Dictionary, pin: Dictionary, width: float, height: float) -> void:
	var part_id := str(part.id)
	var pin_name := str(pin.name)
	var key := _pin_key(part_id, pin_name)
	var x := float(pin.xMm) * MM_SCALE - width / 2.0
	var z := float(pin.yMm) * MM_SCALE - height / 2.0
	var top: StaticBody3D = null
	if pin.get("side", "both") != "bottom":
		top = _pin_mesh(part_id, pin_name, Vector3(x, _pad_level(), z), pin)
	var bottom: StaticBody3D = null
	if pin.get("carrier", true) and pin.get("side", "both") != "top":
		bottom = _pin_mesh(part_id, pin_name, Vector3(x, -_pad_level(), z), pin)
	pin_nodes[key] = {"part": part, "pin": pin, "top": top, "bottom": bottom}

func _pad_level() -> float:
	return display_thickness / 2 + 0.001 if current_board.has("copper") else TOP_Y

func _pin_mesh(part_id: String, pin_name: String, point: Vector3, pin: Dictionary) -> StaticBody3D:
	var body := StaticBody3D.new()
	body.position = point
	body.set_meta("part_id", part_id)
	body.set_meta("pin_name", pin_name)
	var mesh := MeshInstance3D.new()
	var radius := _terminal_radius()
	var termination := str(pin.get("termination", "unused"))
	var mesh_key := termination + ":" + str(radius)
	if not terminal_mesh_cache.has(mesh_key):
		var sphere := SphereMesh.new()
		sphere.radius = radius
		sphere.height = radius * 2.0
		sphere.radial_segments = 8
		sphere.rings = 4
		terminal_mesh_cache[mesh_key] = sphere
	mesh.mesh = terminal_mesh_cache[mesh_key]
	if pin.has("widthMm") and pin.has("heightMm"):
		var pad := BoxMesh.new()
		pad.size = Vector3(float(pin.widthMm)*MM_SCALE, 0.0007, float(pin.heightMm)*MM_SCALE)
		mesh.mesh = pad
		mesh.rotation.y = deg_to_rad(float(pin.get("rotationDeg", 0.0)))
	mesh.material_override = _material(_termination_color(str(pin.get("termination", "unused"))), 0.3)
	body.add_child(mesh)
	var collision := CollisionShape3D.new()
	var shape := SphereShape3D.new()
	shape.radius = radius * 1.2
	collision.shape = shape
	body.add_child(collision)
	board_root.add_child(body)
	return body

func _build_nets(width: float, height: float) -> void:
	# Each net is drawn as a spanning tree over its contacts (not a star from
	# the first contact). The underside reads like hand wiring: orthogonal runs
	# between hole rows, each net in its own lane. The component side shows
	# arched jumpers that clear the part bodies and separate crossings in depth.
	var logical: bool = current_board.get("layoutMode") == "logical"
	var pitch := float(current_board.get("pitchMm", 2.54)) * MM_SCALE
	var net_index := 0
	for net_name in current_board.nets:
		if current_board.get("powerBuses", {}).has(net_name): continue
		var contacts: Array = current_board.nets[net_name]
		if contacts.size() < 2: continue
		var points: Array[Vector2] = []
		for contact in contacts:
			var p3 := _contact_point(contact, width, height, 0.0)
			var p2 := Vector2(p3.x, p3.z)
			var seen := false
			for q in points:
				if q.distance_squared_to(p2) < 0.00000001: seen = true
			if not seen: points.append(p2)
		var edges := _spanning_edges(points)
		var lane := (float(net_index % 6) - 2.5) * 0.14 * pitch
		var stagger := float(net_index % 4) * _terminal_radius() * 0.35
		var tint := _net_tint(net_index)
		for face in ["top", "bottom"]:
			var face_sign := 1.0 if face == "top" else -1.0
			var y := (_pad_level() + _terminal_radius() * 0.9 + stagger) * face_sign
			var transforms: Array[Transform3D] = []
			for edge in edges:
				var a: Vector2 = points[edge.x]
				var b: Vector2 = points[edge.y]
				var path: Array[Vector3] = _jumper_path(a, b, y, net_index) if face == "top" and not logical else _orthogonal_path(a, b, y, lane)
				for i in range(1, path.size()):
					var direction := path[i] - path[i - 1]
					if direction.length_squared() < 0.0000001: continue
					var basis := Basis(Quaternion(Vector3.UP, direction.normalized())) * Basis.from_scale(Vector3(1.0, direction.length(), 1.0))
					transforms.append(Transform3D(basis, (path[i] + path[i - 1]) / 2.0))
			for style in ["background", "selected"]:
				var tube := CylinderMesh.new()
				tube.top_radius = _terminal_radius() * (0.45 if style == "background" else 0.88)
				tube.bottom_radius = tube.top_radius
				tube.height = 1.0
				tube.radial_segments = 6
				tube.rings = 1
				var multi := MultiMesh.new()
				multi.transform_format = MultiMesh.TRANSFORM_3D
				multi.mesh = tube
				multi.instance_count = transforms.size()
				for item_index in transforms.size(): multi.set_instance_transform(item_index, transforms[item_index])
				var path_instance := MultiMeshInstance3D.new()
				path_instance.multimesh = multi
				path_instance.material_override = _route_material(style) if style == "selected" else _net_material(tint)
				path_instance.name = "Net_%s_%s_%s" % [str(net_name).validate_node_name(), face, style]
				board_root.add_child(path_instance)
				var path_key: String = str(net_name) + "|" + face + "|" + style
				net_meshes[path_key] = path_instance
				net_path_metadata[path_key] = {"net":str(net_name), "face":face, "style":style}
		net_index += 1

## Prim's minimum spanning tree under Manhattan distance; returns index pairs.
static func _spanning_edges(points: Array[Vector2]) -> Array[Vector2i]:
	var edges: Array[Vector2i] = []
	if points.size() < 2: return edges
	var in_tree := PackedByteArray()
	in_tree.resize(points.size())
	var best := PackedFloat64Array()
	var parent := PackedInt32Array()
	best.resize(points.size())
	parent.resize(points.size())
	for i in points.size():
		best[i] = INF
		parent[i] = 0
	var current := 0
	in_tree[0] = 1
	for _step in range(points.size() - 1):
		var next := -1
		for i in points.size():
			if in_tree[i]: continue
			var d := absf(points[i].x - points[current].x) + absf(points[i].y - points[current].y)
			if d < best[i]:
				best[i] = d
				parent[i] = current
			if next < 0 or best[i] < best[next]: next = i
		in_tree[next] = 1
		edges.append(Vector2i(parent[next], next))
		current = next
	return edges

## Orthogonal three-leg route; the long leg is shifted into the net's lane so
## parallel runs of different nets sit side by side instead of on top of each other.
static func _orthogonal_path(a: Vector2, b: Vector2, y: float, lane: float) -> Array[Vector3]:
	var d := b - a
	if absf(d.x) < 0.00001 or absf(d.y) < 0.00001:
		var n := Vector2(-d.y, d.x).normalized() * lane
		return [Vector3(a.x, y, a.y), Vector3(a.x + n.x, y, a.y + n.y), Vector3(b.x + n.x, y, b.y + n.y), Vector3(b.x, y, b.y)]
	if absf(d.x) >= absf(d.y):
		var z := a.y + lane
		return [Vector3(a.x, y, a.y), Vector3(a.x, y, z), Vector3(b.x, y, z), Vector3(b.x, y, b.y)]
	var x := a.x + lane
	return [Vector3(a.x, y, a.y), Vector3(x, y, a.y), Vector3(x, y, b.y), Vector3(b.x, y, b.y)]

## Jumper arc: rises steeply from both terminals, height grows with span.
func _jumper_path(a: Vector2, b: Vector2, y: float, net_index: int) -> Array[Vector3]:
	var span := a.distance_to(b)
	var lift := clampf(span * 0.22, 3.0 * MM_SCALE, 14.0 * MM_SCALE) + float(net_index % 6) * 0.6 * MM_SCALE
	var segments := clampi(int(span / (2.0 * MM_SCALE)), 6, 18)
	var path: Array[Vector3] = []
	for i in segments + 1:
		var t := float(i) / float(segments)
		var p := a.lerp(b, t)
		path.append(Vector3(p.x, y + lift * sqrt(sin(PI * t)), p.y))
	return path

## Golden-ratio hue steps keep neighbouring nets on the board distinguishable.
static func _net_tint(net_index: int) -> Color:
	return Color.from_hsv(fposmod(0.08 + float(net_index) * 0.618034, 1.0), 0.62, 0.9)

func _net_material(color: Color) -> StandardMaterial3D:
	var key := "net:" + color.to_html()
	if material_cache.has(key): return material_cache[key]
	var result := _material(color, 0.55).duplicate() as StandardMaterial3D
	material_cache[key] = result
	return result

func _contact_point(contact: Array, width: float, height: float, y: float) -> Vector3:
	var key := _pin_key(str(contact[0]), str(contact[1]))
	var entry: Dictionary = pin_nodes.get(key, {})
	if entry.is_empty(): return Vector3.ZERO
	var pin: Dictionary = entry.pin
	return Vector3(float(pin.xMm) * MM_SCALE - width / 2.0, y, float(pin.yMm) * MM_SCALE - height / 2.0)

func _build_power_buses(width: float, height: float) -> void:
	bus_nodes.clear()
	for net_variant in current_board.get("powerBuses", {}):
		var net := str(net_variant)
		var bus: Dictionary = current_board.powerBuses[net_variant]
		var entry: Dictionary = {"net": net, "bus": bus, "trunk": [], "local": [], "labels": [], "projection": []}
		var tint := _bus_color(net)
		var bus_y := -(_pad_level() + _terminal_radius() * 1.1)
		var trunk_points := _bus_points(bus.trunkMm, width, height, bus_y)
		entry.trunk.append_array(_add_bus_route(trunk_points, tint, 0.0045, "PowerBus_%s" % net.validate_node_name()))
		var label := Label3D.new()
		label.text = "%s · underside" % net
		var entry_point := _bus_points([bus.entryMm], width, height, bus_y)[0]
		var label_side := -1.0 if "GND" in net.to_upper() or "RETURN" in net.to_upper() else 1.0
		label.position = entry_point + Vector3(label_side * 0.035, -0.006, 0.025)
		label.font_size = 28
		label.pixel_size = 0.0007
		label.billboard = BaseMaterial3D.BILLBOARD_ENABLED
		label.modulate = tint
		board_root.add_child(label)
		entry.labels.append(label)
		var feed_marker := MeshInstance3D.new()
		var feed_mesh := SphereMesh.new()
		feed_mesh.radius = 0.008
		feed_mesh.height = 0.016
		feed_marker.mesh = feed_mesh
		feed_marker.position = entry_point
		feed_marker.material_override = _unshaded(Color("f4d35e"))
		feed_marker.name = "BusEntryFeed"
		board_root.add_child(feed_marker)
		entry.trunk.append(feed_marker)
		for tap in bus.taps:
			var tap_marker := MeshInstance3D.new()
			var tap_mesh := SphereMesh.new()
			tap_mesh.radius = 0.0045
			tap_mesh.height = 0.009
			tap_marker.mesh = tap_mesh
			tap_marker.position = _bus_points([tap.atMm], width, height, bus_y)[0]
			tap_marker.material_override = _unshaded(tint.lightened(0.25))
			tap_marker.name = "PowerTap_%s" % str(tap.id).validate_node_name()
			tap_marker.set_meta("tap_id", str(tap.id))
			board_root.add_child(tap_marker)
			entry.local.append(tap_marker)
			for path in tap.pathsMm:
				var points := _bus_points(path, width, height, bus_y)
				var tap_nodes := _add_bus_route(points, tint, 0.003, "PowerTap_%s" % str(tap.id).validate_node_name())
				for node in tap_nodes: node.set_meta("tap_id", str(tap.id))
				entry.local.append_array(tap_nodes)
		bus_nodes.append(entry)

func _bus_points(points: Array, width: float, height: float, y: float) -> Array[Vector3]:
	var result: Array[Vector3] = []
	for point in points:
		result.append(Vector3(float(point[0]) * MM_SCALE - width / 2.0, y, float(point[1]) * MM_SCALE - height / 2.0))
	return result

func _add_bus_route(points: Array[Vector3], color: Color, radius: float, node_name: String) -> Array[MeshInstance3D]:
	var result: Array[MeshInstance3D] = []
	for i in range(1, points.size()):
		var delta := points[i] - points[i - 1]
		if delta.length_squared() < 0.0000001: continue
		var mesh := CylinderMesh.new()
		mesh.top_radius = radius
		mesh.bottom_radius = radius
		mesh.height = delta.length()
		mesh.radial_segments = 8
		var instance := MeshInstance3D.new()
		instance.mesh = mesh
		instance.material_override = _unshaded(color)
		instance.position = (points[i] + points[i - 1]) * 0.5
		instance.quaternion = Quaternion(Vector3.UP, delta.normalized())
		instance.name = node_name
		board_root.add_child(instance)
		result.append(instance)
	return result

func _bus_color(net: String) -> Color:
	var normalized := net.to_upper()
	if "GND" in normalized or "RETURN" in normalized or "GROUND" in normalized:
		return Color("4388d1")
	return Color("e46f36")

func _selected_bus_info() -> Dictionary:
	if selected_net == "": return {}
	for entry in bus_nodes:
		if entry.net != selected_net: continue
		for tap in entry.bus.taps:
			for contact in tap.contacts:
				if str(contact[0]) == selected_part and str(contact[1]) == selected_pin:
					return {"entry": entry, "tap": tap}
	return {}

func _refresh_list(_query: String = "") -> void:
	if destination_list == null: return
	destination_list.clear()
	list_records.clear()
	var query := filter_edit.text.strip_edges().to_lower()
	if current_board.has("items"):
		for item in current_board.items:
			var label := "%s · %s" % [item.id, item.get("label", item.id)]
			if query != "" and not label.to_lower().contains(query): continue
			destination_list.add_item(label)
			list_records.append({"type":"item", "item": item})
		return
	var board_key := str(current_board.get("layoutOf", current_board.get("id", "")))
	var lookup := JSON.stringify([board_key, selected_part, selected_pin])
	var contacts: Array = mating.get(lookup, []).duplicate()
	if trace_slot >= 0:
		contacts.sort_custom(func(a, b): return a.slot == trace_slot and b.slot != trace_slot)
	for contact in contacts:
		destination_list.add_item("→ %s.%s · %s · slot %d" % [contact.part, contact.pin, contact.label, contact.slot])
		list_records.append(contact)
	# Destinations appear first, followed by the searchable full terminal list.
	if selected_net != "":
		for contact in current_board.nets.get(selected_net, []):
			var part_id := str(contact[0])
			var pin_name := str(contact[1])
			if part_id == selected_part and pin_name == selected_pin: continue
			var label := "→ %s" % _contact_label(part_id, pin_name)
			destination_list.add_item(label)
			list_records.append({"type":"destination", "part":part_id, "pin":pin_name})
			var terminal: Dictionary = pin_nodes[_pin_key(part_id, pin_name)]
			if terminal.part.kind == "axial_resistor" and terminal.part.pins.size() == 2:
				for other in terminal.part.pins:
					if other.name == pin_name: continue
					destination_list.add_item("Through %s.%s · other resistor lead" % [part_id, other.name])
					list_records.append({"type":"destination", "part":part_id, "pin":other.name})
	var part_only := selected_part != "" and selected_pin == ""
	if list_title != null:
		list_title.text = "Terminals of %s" % selected_part if part_only else "Terminals and destinations"
	var matches: Array[Dictionary] = []
	for part in current_board.get("parts", []):
		if part_only and str(part.id) != selected_part: continue
		for pin in part.pins:
			var net := str(pin.net) if pin.get("net") != null else ""
			var label := "%s.%s · %s%s" % [str(part.id), str(pin.name), str(part.get("label", part.id)), " · " + net if net != "" else ""]
			if query != "" and not label.to_lower().contains(query) and not str(part.id).to_lower().contains(query): continue
			matches.append({"label":label, "part":str(part.id), "pin":str(pin.name)})
	for item in matches:
		destination_list.add_item(item.label)
		list_records.append({"type":"pin", "part":item.part, "pin":item.pin})

func _on_list_selected(index: int) -> void:
	if index < 0 or index >= list_records.size(): return
	var record: Dictionary = list_records[index]
	if record.type == "item":
		_inspect_item(record.item)
	elif record.type == "mate":
		trace_slot = record.slot
		var layout := str(preferred_layout.get(record.board, record.board))
		for i in bundle.boards.size():
			if bundle.boards[i].id == layout:
				_select_layout(i)
				_select_destination(record.part, record.pin)
				return
	elif record.type == "destination":
		_select_destination(record.part, record.pin)
	else:
		_select_pin(record.part, record.pin)

func _on_item_activated(index: int) -> void:
	if index < 0 or index >= list_records.size(): return
	var record := list_records[index]
	if record.type != "item" or not record.item.has("boardId"): return
	for i in layouts.size():
		if layouts[i].id == record.item.boardId:
			trace_slot = int(record.item.get("slot", -1))
			_select_layout(i)
			return

func _select_part(part_id: String) -> void:
	selected_part = part_id
	selected_pin = ""
	selected_net = ""
	_refresh_list()
	_refresh_selection()
	part_selected.emit(str(current_board.id), selected_part)

func _select_pin(part_id: String, pin_name: String) -> void:
	selected_part = part_id
	selected_pin = pin_name
	selected_net = ""
	for part in current_board.parts:
		if str(part.id) != part_id: continue
		for pin in part.pins:
			if str(pin.name) == pin_name and pin.get("net", null) != null:
				selected_net = str(pin.net)
	_refresh_list()
	_refresh_selection()
	pin_selected.emit(str(current_board.id), selected_part, selected_pin, selected_net)

func _select_destination(part_id: String, pin_name: String) -> void:
	_select_pin(part_id, pin_name)
	destination_selected.emit(str(current_board.id), selected_part, selected_pin, selected_net)

func _refresh_selection() -> void:
	if sidebar == null: return
	var summary := sidebar.get_node_or_null("SelectedSummary") as Label
	if summary == null or current_board.has("items"): return
	if selected_part == "":
		summary.text = "Select a terminal in the board or list."
	elif selected_pin == "":
		var part_entry: Dictionary = part_boxes.get(selected_part, {})
		summary.text = _part_summary(part_entry.part) if not part_entry.is_empty() else selected_part
	else:
		var coord := _pin_description(selected_part, selected_pin)
		var entry: Dictionary = pin_nodes.get(_pin_key(selected_part, selected_pin), {})
		var local_label: Variant = entry.pin.get("label") if not entry.is_empty() else null
		var description := "Unassigned · no wire"
		var board_key := str(current_board.get("layoutOf", current_board.id))
		var has_mate := mating.has(JSON.stringify([board_key, selected_part, selected_pin]))
		if selected_net != "":
			description = "Net " + (str(local_label) if local_label != null else selected_net)
			if current_board.nets[selected_net].size() > 2 and not current_board.get("powerBuses", {}).has(selected_net):
				description += "\nBranches illustrate the shared net."
		elif has_mate:
			description = "Spare conductor · mating contact available"
		elif local_label != null:
			description = "Local label " + str(local_label) + " · no carrier wire"
		summary.text = "%s\n%s\n%s" % [_contact_label(selected_part, selected_pin), coord, description]
		var bus_info := _selected_bus_info()
		if not bus_info.is_empty():
			var bus: Dictionary = bus_info.entry.bus
			var tap: Dictionary = bus_info.tap
			summary.text += "\nTap %s · underside bus\nPlanned feed at (%.2f, %.2f) mm" % [tap.id, float(bus.entryMm[0]), float(bus.entryMm[1])]

	for part_id in part_boxes:
		var box_entry: Dictionary = part_boxes[part_id]
		var highlight: bool = str(part_id) == selected_part and selected_pin == ""
		var overlay: StandardMaterial3D = _unshaded(Color("f4a623")) if highlight else null
		for mesh in box_entry.meshes:
			mesh.material_overlay = overlay

	for key in pin_nodes:
		var entry: Dictionary = pin_nodes[key]
		var active := entry.pin.get("net", null) != null and str(entry.pin.net) == selected_net and selected_net != ""
		var chosen: bool = key == _pin_key(selected_part, selected_pin)
		for side in ["top", "bottom"]:
			if entry[side] == null: continue
			var mesh := entry[side].get_child(0) as MeshInstance3D
			mesh.material_override = _unshaded(Color("f4a623") if chosen else (Color("48b4d0") if active else _termination_color(str(entry.pin.get("termination", "unused")))))
	for key in net_meshes:
		var mesh_node: MultiMeshInstance3D = net_meshes[key]
		var route: Dictionary = net_path_metadata[key]
		var face := "bottom" if underside else "top"
		var net_name := str(route.net)
		var is_active: bool = selected_net != "" and net_name == selected_net and route.style == "selected"
		var allow_guides := not copper_select.visible or copper_select.selected == 0
		var is_background: bool = selected_net == "" and show_wires and allow_guides and _is_signal_net(net_name) and route.style == "background"
		mesh_node.visible = route.face == face and (is_active or is_background)
	_refresh_bus_visibility()
	_refresh_part_labels()
	status_label.text = "%s    ·    Drag to orbit    ·    Shift-drag to pan    ·    Scroll or pinch to zoom" % (("Wire-wrap underside" if current_board.has("holeField") else "Solder side") if underside else ("Logical placement" if current_board.get("layoutMode") == "logical" else "Component side"))

func _part_summary(part: Dictionary) -> String:
	var part_id := str(part.id)
	var title := str(part.get("label", "")).strip_edges()
	var header := "%s · %s" % [part_id, title] if title != "" and title != part_id else part_id
	var side := str(part.get("side", "top"))
	var rot_val := float(part.get("rotation", part.get("rotationDeg", 0.0)))
	var rot_text := "%d°" % int(round(rot_val)) if is_equal_approx(rot_val, round(rot_val)) else "%.1f°" % rot_val
	var placement := "%s · %s · rotation %s" % [str(part.kind), side, rot_text]
	var bounds_line := "Origin (%.2f, %.2f) mm\nSize %.2f × %.2f mm" % [
		float(part.xMm), float(part.yMm), float(part.widthMm), float(part.heightMm)
	]
	var total_pins: int = part.pins.size()
	var netted_pins := 0
	for pin in part.pins:
		var net_val: Variant = pin.get("net", null)
		if net_val != null and not str(net_val).is_empty():
			netted_pins += 1
	var pins_line := "%d %s (%d with net)" % [total_pins, "pin" if total_pins == 1 else "pins", netted_pins]
	var lines: Array[String] = [header, placement, bounds_line, pins_line]
	for bom_key in ["bomId", "bom_id", "bom"]:
		var bom_val: Variant = part.get(bom_key, null)
		if bom_val != null and not str(bom_val).strip_edges().is_empty():
			lines.append("BOM %s" % str(bom_val).strip_edges())
			break
	for pair in [["partNumber", "Part"], ["mpn", "MPN"], ["value", "Value"], ["package", "Package"]]:
		var extra_val: Variant = part.get(pair[0], null)
		if extra_val != null and not str(extra_val).strip_edges().is_empty():
			lines.append("%s %s" % [pair[1], str(extra_val).strip_edges()])
	var note_val: Variant = part.get("note", null)
	if note_val != null and not str(note_val).strip_edges().is_empty():
		lines.append(str(note_val).strip_edges())
	return "\n".join(lines)

func _refresh_part_labels() -> void:
	var active_side := "bottom" if (camera != null and camera.global_position.y < 0.0) or (camera == null and underside) else "top"
	var components_visible := not copper_select.visible or copper_select.selected == 0
	for entry in part_labels.values():
		var label: Label3D = entry.node
		label.visible = show_labels and components_visible and entry.side == active_side

func _refresh_bus_visibility() -> void:
	var camera_bottom := camera != null and camera.global_position.y < 0.0
	selected_bus_net = ""
	selected_bus_tap = {}
	var selected_info := _selected_bus_info()
	if not selected_info.is_empty():
		selected_bus_net = str(selected_info.entry.net)
		selected_bus_tap = selected_info.tap
	for entry in bus_nodes:
		for node in entry.projection:
			if is_instance_valid(node): node.queue_free()
		entry.projection.clear()
		var selected: bool = entry.net == selected_bus_net
		var bottom_active := camera_bottom
		for node in entry.trunk:
			node.visible = bottom_active
			node.material_override = _unshaded(Color("ffbc4b") if selected else _bus_color(entry.net))
		for node in entry.local:
			node.visible = bottom_active
			node.material_override = _unshaded(Color("ffd66e") if selected and _node_is_chosen_tap(node, entry) else _bus_color(entry.net).darkened(0.12))
		for label in entry.labels:
			label.visible = bottom_active
		if selected and not camera_bottom:
			var width := float(current_board.widthMm) * MM_SCALE
			var height := float(current_board.heightMm) * MM_SCALE
			var tint := Color("ffbc4b")
			var y := _pad_level() + 0.006
			var trunk := _bus_points(entry.bus.trunkMm, width, height, y)
			entry.projection.append_array(_add_bus_route(trunk, tint, 0.0055, "SelectedBusProjection"))
			for path in selected_bus_tap.pathsMm:
				entry.projection.append_array(_add_bus_route(_bus_points(path, width, height, y), tint, 0.0045, "SelectedTapProjection"))
			var projected_label := Label3D.new()
			projected_label.text = "%s · underside projection" % entry.net
			projected_label.position = trunk[0] + Vector3(0, 0.005, 0)
			projected_label.font_size = 26
			projected_label.pixel_size = 0.0007
			projected_label.billboard = BaseMaterial3D.BILLBOARD_ENABLED
			projected_label.modulate = tint
			board_root.add_child(projected_label)
			entry.projection.append(projected_label)

func _node_is_chosen_tap(_node: MeshInstance3D, entry: Dictionary) -> bool:
	return entry.net == selected_bus_net and selected_bus_tap.size() > 0 and str(_node.get_meta("tap_id", "")) == str(selected_bus_tap.id)

func _pin_description(part_id: String, pin_name: String) -> String:
	var entry: Dictionary = pin_nodes.get(_pin_key(part_id, pin_name), {})
	if entry.is_empty(): return ""
	var pin: Dictionary = entry.pin
	if current_board.get("layoutMode") == "logical": return "Logical terminal"
	var location := "(%.2f mm, %.2f mm)" % [float(pin.xMm), float(pin.yMm)]
	if pin.has("hole"): location = "%s · %s" % [pin.hole, location]
	if not pin.get("carrier", true): return location + " · factory module contact"
	return location + " · " + str(pin.get("termination", "unused")) + " termination"

func _contact_label(part_id: String, pin_name: String) -> String:
	var entry: Dictionary = pin_nodes.get(_pin_key(part_id, pin_name), {})
	var reference := "%s.%s" % [part_id, pin_name]
	if entry.is_empty(): return reference
	return "%s · %s" % [reference, str(entry.part.get("label", part_id))]

func _on_viewport_input(event: InputEvent) -> void:
	if event is InputEventMouseButton:
		if event.button_index in [MOUSE_BUTTON_LEFT, MOUSE_BUTTON_MIDDLE, MOUSE_BUTTON_RIGHT]:
			if event.pressed:
				dragging = true
				drag_origin = event.position
				drag_button = event.button_index
			elif dragging and event.button_index == drag_button:
				if event.button_index == MOUSE_BUTTON_LEFT and event.position.distance_to(drag_origin) < 4.0:
					_pick(event.position)
				dragging = false
				drag_button = MOUSE_BUTTON_NONE
		elif event.button_index in [MOUSE_BUTTON_WHEEL_UP, MOUSE_BUTTON_WHEEL_DOWN] and event.pressed:
			var steps: float = event.factor if event.factor > 0 else 1.0
			_scroll_zoom(steps if event.button_index == MOUSE_BUTTON_WHEEL_UP else -steps)
	elif event is InputEventPanGesture and not is_zero_approx(event.delta.y):
		# macOS sends precise two-finger scrolling as a pan gesture.
		_scroll_zoom(-event.delta.y)
	elif event is InputEventMagnifyGesture and event.factor > 0.0:
		camera_distance = clampf(camera_distance / event.factor, 0.2, 100.0)
		_update_camera()
	elif event is InputEventMouseMotion and dragging:
		if drag_button == MOUSE_BUTTON_MIDDLE or event.shift_pressed:
			var scale := camera_distance * 0.0015
			camera_target += (-camera.global_basis.x * event.relative.x + camera.global_basis.y * event.relative.y) * scale
		else:
			camera_yaw -= event.relative.x * 0.008
			camera_pitch = clampf(camera_pitch + event.relative.y * 0.008, -PI + 0.08, PI - 0.08)
		_update_camera()

func _scroll_zoom(steps: float) -> void:
	camera_distance = clampf(camera_distance * pow(0.86, steps), 0.2, 100.0)
	_update_camera()

func _pick(screen_position: Vector2, use_physics: bool = true) -> void:
	last_pick_used_physics = false
	var point := viewport_host.get_global_rect().position + screen_position
	var local := point - viewport_host.get_global_rect().position
	var origin := camera.project_ray_origin(local)
	var direction := camera.project_ray_normal(local)
	var active_world: World3D = viewport.find_world_3d() if use_physics and viewport != null else null
	var space: PhysicsDirectSpaceState3D = active_world.direct_space_state if active_world != null else null
	if space != null:
		var pin_query := PhysicsRayQueryParameters3D.create(origin, origin + direction * 1000.0, LAYER_PINS)
		var pin_hit := space.intersect_ray(pin_query)
		if not pin_hit.is_empty():
			var collider: Object = pin_hit.collider
			if collider.has_meta("assembly_item"):
				last_pick_used_physics = true
				_inspect_item(collider.get_meta("assembly_item"))
				return
			if collider.has_meta("part_id") and collider.has_meta("pin_name"):
				last_pick_used_physics = true
				_select_pin(str(collider.get_meta("part_id")), str(collider.get_meta("pin_name")))
				return
		if not current_board.has("items"):
			var part_query := PhysicsRayQueryParameters3D.create(origin, origin + direction * 1000.0, LAYER_PARTS | LAYER_BOARD)
			var part_hit := space.intersect_ray(part_query)
			if not part_hit.is_empty():
				var body_collider: Object = part_hit.collider
				if body_collider.has_meta("part_id"):
					last_pick_used_physics = true
					_select_part(str(body_collider.get_meta("part_id")))
				return
	# Some headless/offscreen renderers have no PhysicsDirectSpaceState; ray-test
	# terminal spheres first (pins take priority), then part or assembly body boxes.
	var nearest := INF
	var picked_key := ""
	for key in pin_nodes:
		var entry: Dictionary = pin_nodes[key]
		for side in ["top", "bottom"]:
			if entry[side] == null: continue
			if not entry[side].visible: continue
			var center: Vector3 = entry[side].global_position
			var along := (center - origin).dot(direction)
			if along < 0.0 or along >= nearest: continue
			var closest := origin + direction * along
			if closest.distance_to(center) <= _terminal_radius() * 1.2:
				nearest = along
				picked_key = key
	if picked_key != "":
		var contact: Dictionary = pin_nodes[picked_key]
		_select_pin(str(contact.part.id), str(contact.pin.name))
		return
	if current_board.has("items"):
		var nearest_item := INF
		var picked_item: Dictionary = {}
		for item in current_board.items:
			var item_id := str(item.id)
			if not part_nodes.has(item_id): continue
			var mesh: MeshInstance3D = part_nodes[item_id]
			var body := mesh.get_parent() as StaticBody3D
			if body == null or not body.visible: continue
			var along := _ray_box_distance(origin, direction, body.global_transform, _vec(item.sizeMm) * MM_SCALE)
			if along < nearest_item:
				nearest_item = along
				picked_item = item
		if not picked_item.is_empty():
			_inspect_item(picked_item)
		return
	var nearest_part := INF
	if current_board.has("widthMm") and current_board.has("heightMm"):
		var board_size := Vector3(float(current_board.widthMm) * MM_SCALE, display_thickness, float(current_board.heightMm) * MM_SCALE)
		nearest_part = _ray_box_distance(origin, direction, board_root.global_transform, board_size)
	var picked_part := ""
	for part_id in part_boxes:
		var box_entry: Dictionary = part_boxes[part_id]
		var body: StaticBody3D = box_entry.body
		if not body.visible: continue
		var collision: CollisionShape3D = box_entry.collision
		var along := _ray_box_distance(origin, direction, collision.global_transform, box_entry.size)
		if along < nearest_part:
			nearest_part = along
			picked_part = str(part_id)
	if picked_part != "":
		_select_part(picked_part)

static func _ray_box_distance(origin: Vector3, direction: Vector3, box_transform: Transform3D, box_size: Vector3) -> float:
	var inv := box_transform.affine_inverse()
	var local_origin := inv * origin
	var local_dir := inv.basis * direction
	var half := box_size * 0.5
	var t_min := 0.0
	var t_max := INF
	for axis in 3:
		var o := local_origin[axis]
		var d := local_dir[axis]
		var h := half[axis]
		if absf(d) < 0.0000001:
			if o < -h or o > h:
				return INF
		else:
			var t1 := (-h - o) / d
			var t2 := (h - o) / d
			if t1 > t2:
				var tmp := t1
				t1 = t2
				t2 = tmp
			t_min = maxf(t_min, t1)
			t_max = minf(t_max, t2)
			if t_min > t_max:
				return INF
	return t_min

func _set_copper_layer(index: int) -> void:
	if is_instance_valid(copper_mesh):
		copper_mesh.free()
		copper_mesh = null
	for part in part_nodes.values(): part.visible = index == 0
	for box_entry in part_boxes.values():
		var body: StaticBody3D = box_entry.body
		body.collision_layer = LAYER_PARTS if index == 0 else 0
	if index > 0:
		var y := (_pad_level() + 0.0002) * (-1 if underside else 1)
		copper_mesh = preload("res://scripts/pcb_copper.gd").build(current_board, index-1, MM_SCALE, y)
		board_root.add_child(copper_mesh)
	_refresh_selection()

func _toggle_face() -> void:
	underside = not underside
	if copper_select.visible and copper_select.selected > 0: _set_copper_layer(copper_select.selected)
	face_button.text = "Show top side" if underside else "Show underside"
	camera_pitch = -PI / 2.0 + 0.01 if underside else PI / 2.0 - 0.01
	_update_camera()
	_refresh_selection()

func _toggle_wires(enabled: bool) -> void:
	show_wires = enabled
	wires_button.text = "Signal wires: on" if enabled else "Signal wires: off"
	_refresh_selection()

func _toggle_labels(enabled: bool) -> void:
	show_labels = enabled
	if labels_button != null:
		labels_button.text = "Labels: on" if enabled else "Labels: off"
	_refresh_part_labels()

func _fit_camera() -> void:
	if current_board.is_empty(): return
	if current_board.has("items"):
		camera_target = assembly_bounds.get_center()
		camera_distance = assembly_bounds.size.length() * 1.55
	else:
		camera_target = Vector3.ZERO
		camera_distance = maxf(float(current_board.widthMm), float(current_board.heightMm)) * MM_SCALE * 1.45
	_update_camera()

func _update_camera() -> void:
	if camera == null: return
	var previous_side := _pin_face_camera_side
	var horizontal := camera_distance * cos(camera_pitch)
	camera.position = camera_target + Vector3(sin(camera_yaw) * horizontal, sin(camera_pitch) * camera_distance, cos(camera_yaw) * horizontal)
	_update_pin_face_visibility()
	if previous_side != _pin_face_camera_side:
		_refresh_bus_visibility()
		_refresh_part_labels()
	# A board-edge up vector avoids singular view matrices close to either pole.
	camera.look_at(camera_target, Vector3.UP if current_board.has("items") and absf(camera_pitch) < PI/2-0.02 else Vector3.FORWARD)

func _update_pin_face_visibility() -> void:
	# Pads are deliberately drawn over illustrative component bodies, so their
	# materials ignore depth. Hide the far face explicitly and update only when
	# the camera crosses the board plane, rather than walking every pin per frame.
	var camera_side := 1 if camera.global_position.y > 0.0 else -1
	if camera_side == _pin_face_camera_side: return
	_pin_face_camera_side = camera_side
	for entry in pin_nodes.values():
		for side in ["top", "bottom"]:
			var marker: StaticBody3D = entry[side]
			if marker == null: continue
			var visible_face: bool = (side == "top") == (camera_side > 0)
			marker.visible = visible_face
			marker.collision_layer = 1 if visible_face else 0

func _on_board_changed(index: int) -> void:
	if index < 0 or index >= layouts.size(): return
	current_board = layouts[index]
	preferred_layout[str(current_board.get("layoutOf", current_board.id))] = current_board.id
	selected_part = ""
	selected_pin = ""
	selected_net = ""
	_show_board()
	_refresh_explorer()
	layout_changed.emit(_layout_title(current_board))

func _material(color: Color, roughness: float) -> StandardMaterial3D:
	var key := "%s:%.2f" % [color.to_html(true), roughness]
	if material_cache.has(key): return material_cache[key]
	var result := StandardMaterial3D.new()
	result.albedo_color = color
	result.roughness = roughness
	material_cache[key] = result
	return result

func _unshaded(color: Color) -> StandardMaterial3D:
	var key := "unshaded:" + color.to_html(true)
	if material_cache.has(key): return material_cache[key]
	var result := _material(color, 0.4).duplicate() as StandardMaterial3D
	result.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	result.no_depth_test = true
	result.render_priority = 10
	material_cache[key] = result
	return result

func _terminal_radius() -> float:
	return clampf(float(current_board.get("pitchMm", 2.54)) * MM_SCALE * 0.18, 0.0025, 0.012)

func _part_color(kind: String) -> Color:
	var value := kind.to_lower()
	if "cmod" in value or "module" in value: return Color("274d78")
	if "s3" in value: return Color("3b7657")
	if "resistor" in value: return Color("d3b27a")
	return Color("45505c")

func _route_material(style: String) -> StandardMaterial3D:
	var key := "route:" + style
	if material_cache.has(key): return material_cache[key]
	var result := _unshaded(Color("25b9e1") if style == "selected" else Color(0.57, 0.70, 0.78, 0.45)).duplicate() as StandardMaterial3D
	if style == "background": result.transparency = BaseMaterial3D.TRANSPARENCY_ALPHA
	material_cache[key] = result
	return result

func _is_signal_net(net_name: String) -> bool:
	var normalized := net_name.strip_edges().to_upper().replace("_", " ").replace("-", " ").replace("+", "")
	var rail_names := ["GND", "GROUND", "RETURN", "5V", "5V0", "VBUS", "VU", "3V3", "3.3V", "VCC", "VDD", "VIN", "VSYS", "POWER"]
	var rail := RegEx.create_from_string("^(VSYS|VBUS|VIN|VCC|VDD)\\d*$")
	for word in normalized.split(" ", false):
		if rail.search(word) != null: return false
	if normalized in rail_names: return false
	for word in normalized.split(" ", false):
		if word in rail_names: return false
	return true

func _termination_color(termination: String) -> Color:
	match termination:
		"wrap": return Color("d5a34c")
		"solder": return Color("c9ccd0")
		_: return Color("e9eef0")

func _pin_key(part_id: String, pin_name: String) -> String:
	return part_id + "\u001f" + pin_name
