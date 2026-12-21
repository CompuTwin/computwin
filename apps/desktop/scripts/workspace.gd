class_name CompuTwinWorkspace
extends HSplitContainer
## A dedicated viewport between independently collapsible, resizable sidebars.

signal layout_changed

const DEFAULT_EXPLORER_WIDTH := 240
const DEFAULT_INSPECTOR_WIDTH := 280
const SETTINGS_PATH := "user://workspace.cfg"

var explorer := PanelContainer.new()
var inspector := PanelContainer.new()
## Dedicated slots for embeddable tools that temporarily replace the fabric panels.
var explorer_host := VBoxContainer.new()
var inspector_host := VBoxContainer.new()
var inspector_split := HSplitContainer.new()
var center := VBoxContainer.new()
var viewport_container := SubViewportContainer.new()
var viewport := SubViewport.new()
var world := Node3D.new()
var viewport_only := false
var previous_visibility := Vector2i.ONE
var explorer_width := DEFAULT_EXPLORER_WIDTH
var inspector_width := DEFAULT_INSPECTOR_WIDTH

func _init() -> void:
	name = "Workspace"
	explorer.name = "Explorer"
	explorer.custom_minimum_size.x = 200
	explorer.size_flags_horizontal = Control.SIZE_FILL
	add_child(explorer)
	inspector_split.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	add_child(inspector_split)
	center.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	center.custom_minimum_size.x = 360
	center.add_theme_constant_override("separation", 0)
	inspector_split.add_child(center)
	inspector.name = "Inspector"
	inspector.custom_minimum_size.x = 240
	inspector.size_flags_horizontal = Control.SIZE_FILL
	inspector_split.add_child(inspector)
	for host in [explorer_host, inspector_host]:
		host.name = "ToolHost"
		host.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		host.size_flags_vertical = Control.SIZE_EXPAND_FILL
		host.hide()
	explorer.add_child(explorer_host)
	inspector.add_child(inspector_host)
	viewport_container.name = "SceneViewport"
	viewport_container.stretch = true
	viewport_container.size_flags_vertical = Control.SIZE_EXPAND_FILL
	center.add_child(viewport_container)
	viewport.size = Vector2i(360, 300)
	viewport.own_world_3d = true
	viewport.msaa_3d = Viewport.MSAA_2X
	viewport.render_target_update_mode = SubViewport.UPDATE_ALWAYS
	viewport_container.add_child(viewport)
	viewport.add_child(world)
	for split in [self, inspector_split]:
		split.add_theme_constant_override("separation", 6)
		split.add_theme_constant_override("minimum_grab_thickness", 6)
		split.drag_ended.connect(_remember_sizes)
	_apply_widths()

func _ready() -> void:
	# Automated checks must never load or overwrite a user's native layout.
	if DisplayServer.get_name() != "headless": restore_layout()

func _apply_widths() -> void:
	split_offset = explorer_width
	inspector_split.split_offset = -inspector_width

func _remember_sizes() -> void:
	await get_tree().process_frame
	if explorer.visible: explorer_width = roundi(explorer.size.x)
	if inspector.visible: inspector_width = roundi(inspector.size.x)
	_persist()

func toggle_panel(panel: String) -> void:
	viewport_only = false
	if panel == "explorer": explorer.visible = not explorer.visible
	elif panel == "inspector": inspector.visible = not inspector.visible
	layout_changed.emit()
	_persist()

func toggle_viewport_only() -> void:
	if viewport_only:
		explorer.visible = bool(previous_visibility.x)
		inspector.visible = bool(previous_visibility.y)
	else:
		previous_visibility = Vector2i(int(explorer.visible), int(inspector.visible))
		explorer.hide()
		inspector.hide()
	viewport_only = not viewport_only
	layout_changed.emit()
	_persist()

func reset_layout() -> void:
	viewport_only = false
	explorer.show()
	inspector.show()
	explorer_width = DEFAULT_EXPLORER_WIDTH
	inspector_width = DEFAULT_INSPECTOR_WIDTH
	_apply_widths()
	layout_changed.emit()
	_persist()

func _persist() -> void:
	if DisplayServer.get_name() != "headless": save_layout()

func save_layout(path: String = SETTINGS_PATH) -> Error:
	var settings := ConfigFile.new()
	# Split offsets retain the requested width while a pane is hidden/clamped.
	settings.set_value("panels", "explorer_width", split_offset)
	settings.set_value("panels", "inspector_width", -inspector_split.split_offset)
	settings.set_value("panels", "explorer_visible", bool(previous_visibility.x) if viewport_only else explorer.visible)
	settings.set_value("panels", "inspector_visible", bool(previous_visibility.y) if viewport_only else inspector.visible)
	return settings.save(path)

func restore_layout(path: String = SETTINGS_PATH) -> Error:
	var settings := ConfigFile.new()
	var error := settings.load(path)
	if error != OK: return error
	explorer_width = clampi(int(settings.get_value("panels", "explorer_width", DEFAULT_EXPLORER_WIDTH)), 200, 480)
	inspector_width = clampi(int(settings.get_value("panels", "inspector_width", DEFAULT_INSPECTOR_WIDTH)), 240, 480)
	explorer.visible = bool(settings.get_value("panels", "explorer_visible", true))
	inspector.visible = bool(settings.get_value("panels", "inspector_visible", true))
	viewport_only = false
	_apply_widths()
	layout_changed.emit()
	return OK
