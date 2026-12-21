extends VBoxContainer
## One model-backed hierarchy page at a time. Never assigns internal geometry.
signal chosen(entity: Dictionary)

const HIERARCHY_FORMAT := "computwin.viewer-hierarchy.v1"

var api: CompuTwinAPI
var session := ""
var rows: Array = []
var parents: Array[Dictionary] = []
var current: Dictionary = {}
var offset := 0
var next_offset: Variant = null
var epoch := 0
var hall_select := OptionButton.new()
var items := ItemList.new()
var detail := Label.new()
var back_button := Button.new()
var next_button := Button.new()
var open_button := Button.new()
var heading := Label.new()

func _ready() -> void:
	add_theme_constant_override("separation", 8)
	add_child(hall_select)
	hall_select.item_selected.connect(func(index): _choose_hall(index))
	add_child(heading)
	items.custom_minimum_size = Vector2(600, 280)
	items.size_flags_vertical = Control.SIZE_EXPAND_FILL
	add_child(items)
	items.item_selected.connect(_selected)
	items.item_activated.connect(descend)
	var controls := HBoxContainer.new()
	add_child(controls)
	back_button.text = "Back"
	next_button.text = "Next page"
	open_button.text = "Open selected"
	controls.add_child(back_button)
	controls.add_child(open_button)
	controls.add_child(next_button)
	back_button.pressed.connect(back)
	next_button.pressed.connect(next_page)
	open_button.pressed.connect(func():
		var selected := items.get_selected_items()
		if not selected.is_empty(): descend(selected[0]))
	detail.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	detail.custom_minimum_size = Vector2(600, 100)
	add_child(detail)
	reset()

func reset() -> void:
	epoch += 1
	session = ""
	parents.clear()
	current.clear()
	_clear_rows()
	heading.text = "Modeled hierarchy"
	detail.text = "Select a modeled hall. Geometry: unknown for hierarchy and internal components."

func _clear_rows() -> void:
	rows.clear()
	items.clear()
	next_offset = null
	next_button.hide()
	open_button.disabled = true
	back_button.disabled = parents.is_empty()

func open_halls(halls: Array) -> void:
	reset()
	hall_select.clear()
	for hall in halls:
		if hall is String and not hall.is_empty():
			hall_select.add_item(hall)
	if hall_select.item_count == 1:
		await _choose_hall(0)
	elif hall_select.item_count > 1:
		hall_select.add_item("Select a hall…", -1)
		hall_select.select(hall_select.item_count - 1)
	else:
		detail.text = "No modeled hall identity is available."

func _choose_hall(index: int) -> void:
	if hall_select.get_item_id(index) == -1: return
	reset()
	await _load({"path": hall_select.get_item_text(index), "component": null}, 0)

func _load(parent: Dictionary, start: int) -> void:
	epoch += 1
	var request_epoch := epoch
	_clear_rows()
	detail.text = "Loading modeled children…"
	var path := "/api/hierarchy/children?path=" + str(parent.path).uri_encode() + "&offset=%d&limit=100" % start
	if parent.get("component") != null: path += "&component=" + str(parent.component).uri_encode()
	if not session.is_empty(): path += "&session=" + session.uri_encode()
	var reply: Dictionary = await api.request(path)
	if request_epoch != epoch: return
	if not reply.get("ok", false):
		session = ""
		parents.clear()
		current.clear()
		detail.text = str(reply.get("error", "Hierarchy unavailable")) + ". Reopen the modeled hall to retry."
		back_button.disabled = true
		return
	var data: Variant = reply.get("data")
	if data is Dictionary and data.get("format") != HIERARCHY_FORMAT:
		_reject("unsupported viewer hierarchy format: found %s, accepted %s" % [str(data.get("format")), HIERARCHY_FORMAT])
		return
	if not data is Dictionary or not data.get("session") is String or str(data.session).is_empty() or data.get("parent") != parent or data.get("internal_topology") not in ["modeled", "not_modeled"] or not data.get("children") is Array:
		_reject("Unsupported or mismatched hierarchy reply")
		return
	if not session.is_empty() and session != data.session:
		_reject("Hierarchy session changed")
		return
	var children: Array = data.children
	for child in children:
		if not child is Dictionary or child.get("geometry") != "unknown" or child.get("type") not in ["hierarchy", "component"]:
			_reject("Invalid hierarchy child")
			return
		var keys := ["path", "local_id", "kind"] if child.type == "hierarchy" else ["owner_path", "component_id", "kind"]
		for key in keys:
			if not child.get(key) is String or str(child[key]).is_empty():
				_reject("Missing exact hierarchy identity")
				return
		if child.type == "component" and (child.owner_path != parent.path or data.internal_topology != "modeled"):
			_reject("Foreign component owner or unmodeled internal topology")
			return
	var total: Variant = data.get("total")
	if typeof(total) not in [TYPE_INT, TYPE_FLOAT] or total != int(total) or total < start + children.size() or data.get("coverage") not in ["modeled", "not_modeled"]:
		_reject("Invalid hierarchy coverage or count")
		return
	var after: Variant = data.get("next_offset")
	var page_end := start + children.size()
	if (after == null and page_end != total) or (after != null and (typeof(after) not in [TYPE_INT, TYPE_FLOAT] or after != int(after) or after != page_end or after <= start or after >= total)):
		_reject("Invalid hierarchy continuation")
		return
	session = data.session
	current = parent.duplicate()
	offset = start
	rows = children
	next_offset = after
	heading.text = str(parent.path) + (" · " + str(parent.component) if parent.get("component") != null else "")
	for child in rows:
		var id := str(child.path) if child.type == "hierarchy" else str(child.component_id)
		items.add_item(str(child.kind) + " · " + id)
	next_button.visible = next_offset != null
	back_button.disabled = parents.is_empty()
	detail.text = "%d modeled children on this page. Geometry: unknown. Double-click or open a selected child." % rows.size()
	if data.get("coverage") == "not_modeled": detail.text = "Hierarchy children not modeled. Geometry: unknown."
	if data.get("internal_topology") == "not_modeled": detail.text += " Internal topology not modeled for this owner."

func _reject(message: String) -> void:
	session = ""
	parents.clear()
	current.clear()
	_clear_rows()
	detail.text = message + ". Reopen the modeled hall to retry."

func _selected(index: int) -> void:
	if index < 0 or index >= rows.size(): return
	var child: Dictionary = rows[index]
	var identity := str(child.path) if child.type == "hierarchy" else str(child.owner_path) + " · " + str(child.component_id)
	detail.text = str(child.kind) + "\n" + identity + "\nGeometry: unknown"
	if child.type == "component": detail.text += "\nSpecification: " + (str(child.specification_id) if child.get("specification_id") is String else "unknown")
	open_button.disabled = false
	chosen.emit(child.duplicate(true))

func descend(index: int) -> void:
	if index < 0 or index >= rows.size() or session.is_empty(): return
	var child: Dictionary = rows[index]
	parents.append({"parent": current.duplicate(), "offset": offset})
	var target := {"path": child.path, "component": null} if child.type == "hierarchy" else {"path": child.owner_path, "component": child.component_id}
	await _load(target, 0)

func next_page() -> void:
	if next_offset == null or session.is_empty(): return
	await _load(current.duplicate(), int(next_offset))

func back() -> void:
	if parents.is_empty() or session.is_empty(): return
	var previous: Dictionary = parents.pop_back()
	await _load(previous.parent, previous.offset)
