class_name CompuTwinModel
extends RefCounted

var fabric: Dictionary = {}
var layout: Dictionary = {}
var entities: Dictionary = {}
var ordered_ids: Array[String] = []
var racks: Dictionary = {}
var halls: Array[String] = []
var cables: Array = []
var connectors: Array = []
var cable_by_id: Dictionary = {}
var cable_positions: Dictionary = {}
var connector_racks: Dictionary = {}
var connector_by_id: Dictionary = {}
var entity_cables: Dictionary = {}
var cable_missing_positions: Dictionary = {}
var bounds := AABB()
var errors: Array[String] = []
var inventory_counts := {"racks": 0, "devices": 0, "panels": 0, "rack_equipment": 0}
var diagram_count := 0
var unplaced_count := 0
var positioned_counts := {"racks": 0, "devices": 0, "panels": 0, "rack_equipment": 0}

func ingest(base: Dictionary, positions: Dictionary) -> String:
	fabric = base
	layout = positions
	entities.clear()
	ordered_ids.clear()
	racks.clear()
	halls.clear()
	errors.clear()
	unplaced_count = 0
	diagram_count = 0
	var have_bounds := false
	for required in ["racks", "devices", "panels"]:
		if not positions.get(required) is Array:
			return "Layout is missing its %s array." % required
	for rack in positions.racks:
		if not rack is Dictionary:
			errors.append("Rack omitted: expected an object.")
			continue
		var id := str(rack.get("id", ""))
		var hall := str(rack.get("hall_id", "")) if rack.get("hall_id") != null else ""
		var dimensions := Vector3(float(rack.get("width", 0)), float(rack.get("height", 0)), float(rack.get("depth", 0)))
		if not _valid_position(rack) or id.is_empty() or not dimensions.is_finite() or dimensions.x <= 0 or dimensions.y <= 0 or dimensions.z <= 0:
			errors.append("Rack omitted: invalid identity, position, or dimensions.")
			continue
		var box := bottom_center_box(position_of(rack), dimensions)
		var row := str(rack.get("row", "")) if rack.get("row") != null else ""
		var role := _rack_role(str(rack.get("rack_type", "")))
		var concise_role := role.trim_suffix(" rack")
		var rack_short := _rack_identity_short(id)
		var label := "%s %s %s · %s" % [concise_role, _identity_suffix(row, 1, "row") if not row.is_empty() else "row unknown", rack_short, id]
		if not row.is_empty(): label += " · " + row
		var entry := {"id": id, "kind": "rack", "label": label, "data": rack, "box": box, "hall": hall, "rack": id}
		if rack.get("position_kind") == "diagram":
			entry.label += " · diagram placement"
			entry.diagram = true
			diagram_count += 1
		_insert(entry)
		racks[id] = entry
		if not halls.has(hall):
			halls.append(hall)
		bounds = bounds.merge(box) if have_bounds else box
		have_bounds = true
	for kind in ["device", "panel", "rack_equipment"]:
		var collection: String = {"device": "devices", "panel": "panels", "rack_equipment": "rack_equipment"}[kind]
		for item in positions.get(collection, []):
			if not item is Dictionary:
				errors.append("%s omitted: expected an object." % kind.capitalize())
				continue
			var id := str(item.get("id" if kind == "panel" else "path", ""))
			var rack_id := str(item.get("rack_id", "")) if item.get("rack_id") != null else ""
			if id.is_empty() or not _valid_position(item) or not _finite_number(item.get("height_u")) or float(item.height_u) <= 0:
				errors.append("%s omitted: invalid identity, position, or height." % kind.capitalize())
				continue
			if not valid_bounds(item.get("bounds")):
				errors.append("Engine geometry unavailable: " + id)
				continue
			if kind == "rack_equipment" and (item.get("node_kind") != "rack_equipment" or item.get("role") not in ["cooling", "power"] or not racks.has(rack_id) or not item.get("surfaces", []).is_empty()):
				errors.append("Passive equipment omitted: invalid role, owner, or network geometry.")
				continue
			var box := geometry_box(item.bounds)
			var surfaces: Array = []
			for surface in item.get("surfaces", []):
				if surface is Dictionary and valid_bounds(surface.get("bounds")):
					surfaces.append(surface)
				else: errors.append("Invalid engine port geometry: " + id)
			var entry := {"id": id, "kind": kind, "label": str(item.get("name", _label(id))), "data": item, "box": box, "surfaces": surfaces, "hall": racks.get(rack_id, {}).get("hall", ""), "rack": rack_id}
			if item.get("position_kind") == "diagram":
				entry.label += " · diagram placement"
				entry.diagram = true
				diagram_count += 1
			_insert(entry)
			bounds = bounds.merge(box) if have_bounds else box
			have_bounds = true
	# Unplaced inventory uses display-only diagram boxes. Never copy these
	# presentation coordinates into the engine record or assign a rack owner.
	var diagram_origin := bounds.end.x + 2.0 if have_bounds else 0.0
	for item in positions.get("unplaced_devices", []):
		if not item is Dictionary or str(item.get("path", "")).is_empty():
			return "Unplaced inventory contains an invalid identity."
		var id := str(item.path)
		if entities.has(id) or item.get("rack_id") != null or item.has("x") or item.has("y") or item.has("z"):
			return "Unplaced inventory contains ownership or physical coordinates: " + id
		var box := AABB(Vector3(diagram_origin + float(unplaced_count % 8) * 1.5, 0, float(unplaced_count / 8) * 1.0), Vector3(1, 0.4, 0.6))
		_insert({"id": id, "kind": "device", "label": str(item.get("name", id)) + " · unplaced diagram", "data": item, "box": box, "surfaces": [], "hall": "", "rack": "", "unplaced": true})
		unplaced_count += 1
		bounds = bounds.merge(box) if have_bounds else box
		have_bounds = true
	CompuTwinHardware.assign(self)
	halls.sort()
	for collection in ["racks", "devices", "panels", "rack_equipment"]:
		inventory_counts[collection] = fabric.get(collection, positions.get(collection, [])).size()
		positioned_counts[collection] = 0
		for record in fabric.get(collection, []):
			var key := "id" if collection in ["racks", "panels"] else "path"
			var id := str(record.get(key, ""))
			if not id.is_empty() and not entities.has(id):
				errors.append("Inventory has no valid positioned geometry: " + id)
	for entry in entities.values():
		if entry.get("unplaced", false): continue
		positioned_counts[{"rack": "racks", "device": "devices", "panel": "panels", "rack_equipment": "rack_equipment"}[entry.kind]] += 1
	return "" if have_bounds else "The engine supplied no positioned racks, devices, or panels."

static func valid_bounds(value: Variant) -> bool:
	if not value is Dictionary or not value.get("center") is Dictionary or not value.get("size") is Dictionary: return false
	return _valid_position(value.center) and _valid_position(value.size) and float(value.size.x) > 0 and float(value.size.y) > 0 and float(value.size.z) > 0

static func geometry_box(value: Dictionary) -> AABB:
	var size := position_of(value.size)
	return AABB(position_of(value.center) - size / 2, size)

func _insert(entry: Dictionary) -> void:
	if entities.has(entry.id):
		errors.append("Duplicate layout identity omitted: " + str(entry.id))
		return
	entities[entry.id] = entry
	ordered_ids.append(entry.id)

func ingest_cables(data: Dictionary) -> String:
	if not data.get("cables") is Array:
		return "Cable response is missing its cables array."
	cables = data.cables
	connectors = data.get("connectors", [])
	cable_by_id.clear()
	cable_positions.clear()
	connector_racks.clear()
	connector_by_id.clear()
	cable_missing_positions.clear()
	var port_racks: Dictionary = {}
	var parent_racks: Dictionary = {}
	for device in fabric.get("devices", []):
		var rack_id := str(device.get("rack_id", "")) if device.get("rack_id") != null else ""
		parent_racks[str(device.get("path", ""))] = rack_id
		for port in device.get("ports", []): port_racks[str(port.get("path", ""))] = rack_id
	for panel in fabric.get("panels", []): parent_racks[str(panel.get("id", ""))] = str(panel.get("rack_id", ""))
	for transceiver in fabric.get("transceivers", []):
		parent_racks[str(transceiver.get("id", ""))] = port_racks.get(str(transceiver.get("bind_port", "")), "")
	for connector in data.get("connectors", []):
		connector_by_id[str(connector.get("id", ""))] = connector
		connector_racks[str(connector.get("id", ""))] = port_racks.get(str(connector.get("bind_port", "")), parent_racks.get(str(connector.get("parent", "")), ""))
	for cable in cables:
		var id := str(cable.get("id", ""))
		if not id.is_empty():
			cable_by_id[id] = cable
	_index_entity_cables()
	return ""

func _index_entity_cables() -> void:
	entity_cables.clear()
	var parents: Dictionary = {}
	var ports: Dictionary = {}
	var devices: Dictionary = {}
	for device in fabric.get("devices", []):
		var id := str(device.get("path", ""))
		_record_owner(devices, id, id)
		_record_owner(parents, id, id)
		for port in device.get("ports", []) + device.get("nvlink_ports", []):
			_record_owner(ports, str(port.get("path", "")), id)
	for panel in fabric.get("panels", []):
		var id := str(panel.get("id", ""))
		_record_owner(parents, id, id)
		for port in panel.get("ports_front", []) + panel.get("ports_back", []):
			_record_owner(ports, str(port), id)
	for transceiver in fabric.get("transceivers", []):
		var device_path := str(transceiver.get("device_path", "")) if transceiver.get("device_path") != null else ""
		var owner := str(devices.get(device_path, "")) if not device_path.is_empty() else str(ports.get(str(transceiver.get("bind_port", "")), ""))
		if owner.is_empty(): continue
		_record_owner(parents, str(transceiver.get("id", "")), owner)
		_record_owner(ports, str(transceiver.get("bind_port", "")), owner)
		for lane in transceiver.get("connector_lane_ports", []):
			if lane != null: _record_owner(ports, str(lane), owner)
	var connector_owners: Dictionary = {}
	for connector in connectors:
		var parent := str(connector.get("parent", ""))
		var port := str(connector.get("bind_port", ""))
		var parent_owner := str(parents.get(parent, ""))
		var port_owner := str(ports.get(port, ""))
		# Conflicting or ambiguous authored evidence must never select a neighbor.
		if parents.has(parent) and parent_owner.is_empty(): continue
		if ports.has(port) and port_owner.is_empty(): continue
		if not parent_owner.is_empty() and not port_owner.is_empty() and parent_owner != port_owner: continue
		var owner := parent_owner if not parent_owner.is_empty() else port_owner
		_record_owner(connector_owners, str(connector.get("id", "")), owner)
	for cable in cables:
		var id := str(cable.get("id", ""))
		if id.is_empty(): continue
		for side in ["connector_a", "connector_b"]:
			var owner := str(connector_owners.get(str(cable.get(side, "")), ""))
			if owner.is_empty(): continue
			if not entity_cables.has(owner): entity_cables[owner] = []
			if not entity_cables[owner].has(id): entity_cables[owner].append(id)

static func _record_owner(owners: Dictionary, id: String, owner: String) -> void:
	if id.is_empty() or owner.is_empty(): return
	owners[id] = "" if owners.has(id) and owners[id] != owner else owner

func cables_for_entity(id: String) -> Array[String]:
	var result: Array[String] = []
	result.assign(entity_cables.get(id, []))
	return result

func ingest_cable_positions(data: Dictionary) -> String:
	if not data.get("cables") is Array or not data.get("not_found") is Array:
		return "Cable-position response is invalid."
	for missing in data.not_found:
		cable_missing_positions[str(missing)] = true
		cable_positions.erase(str(missing))
	for cable in data.cables:
		var id := str(cable.get("cable_id", ""))
		if not cable_by_id.has(id):
			continue
		var a := Vector3(float(cable.get("ax", NAN)), float(cable.get("ay", NAN)), float(cable.get("az", NAN)))
		var b := Vector3(float(cable.get("bx", NAN)), float(cable.get("by", NAN)), float(cable.get("bz", NAN)))
		cable_positions.erase(id)
		if a.is_finite() and b.is_finite():
			var geometry := _cable_route(cable.get("routing"), a, b)
			geometry.a = a
			geometry.b = b
			cable_positions[id] = geometry
			cable_missing_positions.erase(id)
	return ""

static func _cable_route(value: Variant, a: Vector3, b: Vector3) -> Dictionary:
	var result := {"points": PackedVector3Array(), "route_kind": "unavailable",
		"route_reason": "Engine did not provide cable routing.", "route_supplied": false,
		"pathway_segments": [], "route_length_m": null}
	if not value is Dictionary: return result
	if value.get("kind") == "unavailable":
		if value.get("reason") is String and not value.reason.is_empty():
			result.route_reason = value.reason
			result.route_supplied = true
		return result
	result.route_reason = "Engine returned invalid cable route geometry."
	if value.get("kind") not in ["layout_guidance", "assigned_pathway"]: return result
	if not value.get("points") is Array or value.points.size() < 2: return result
	var points := PackedVector3Array()
	for point in value.points:
		if not point is Array or point.size() != 3: return result
		if not _finite_number(point[0]) or not _finite_number(point[1]) or not _finite_number(point[2]): return result
		var vector := Vector3(float(point[0]), float(point[1]), float(point[2]))
		if not vector.is_finite(): return result
		points.append(vector)
	if not points[0].is_equal_approx(a) or not points[-1].is_equal_approx(b): return result
	var segments: Variant = value.get("pathway_segments", [])
	if not segments is Array: return result
	for segment in segments:
		if not segment is String or segment.is_empty(): return result
	result.points = points
	result.route_kind = value.kind
	result.route_reason = ""
	result.route_supplied = true
	result.pathway_segments = segments
	if _finite_number(value.get("length_m")) and float(value.length_m) > 0:
		result.route_length_m = float(value.length_m)
	return result

func filtered_ids(query: String = "", hall: String = "*", rack: String = "") -> Array[String]:
	var found: Array[String] = []
	var needle := query.strip_edges().to_lower()
	for id in ordered_ids:
		var entity: Dictionary = entities[id]
		if hall != "*" and entity.hall != hall:
			continue
		if not rack.is_empty() and entity.rack != rack:
			continue
		if not needle.is_empty() and not (id.to_lower().contains(needle) or str(entity.label).to_lower().contains(needle) or str(entity.data.get("tier", "")).to_lower().contains(needle)):
			continue
		found.append(id)
	return found

func pick(origin: Vector3, direction: Vector3, visible: Array[String]) -> String:
	# Prefer a precise inner device hit over the containing rack envelope.
	var chosen := ""
	var nearest := INF
	var rack_chosen := ""
	var rack_nearest := INF
	for id in visible:
		var entity: Dictionary = entities[id]
		var box: AABB = entity.box
		var hit: Variant = box.intersects_ray(origin, direction)
		if hit == null:
			continue
		var distance := origin.distance_to(hit)
		if entity.kind == "rack":
			if distance < rack_nearest:
				rack_nearest = distance
				rack_chosen = id
		elif distance < nearest:
			nearest = distance
			chosen = id
	# A nearer unrelated cabinet occludes a device in the cabinet behind it.
	if not chosen.is_empty() and not rack_chosen.is_empty() and entities[chosen].rack != rack_chosen and rack_nearest + 0.001 < nearest:
		return rack_chosen
	return chosen if not chosen.is_empty() else rack_chosen

static func bottom_center_box(position: Vector3, size: Vector3) -> AABB:
	return AABB(position - Vector3(size.x / 2.0, 0, size.z / 2.0), size)

static func position_of(data: Dictionary) -> Vector3:
	return Vector3(float(data.x), float(data.y), float(data.z))

static func _valid_position(data: Dictionary) -> bool:
	return _finite_number(data.get("x")) and _finite_number(data.get("y")) and _finite_number(data.get("z"))

static func _finite_number(value: Variant) -> bool:
	return (value is int or value is float) and is_finite(float(value))

static func _identity_suffix(identity: String, parts: int, trailing: String) -> String:
	var segments := identity.split("/")
	if segments.size() > 1 and segments[-1] == trailing:
		segments.remove_at(segments.size() - 1)
	return "/".join(segments.slice(maxi(0, segments.size() - parts)))

static func _rack_identity_short(identity: String) -> String:
	var segments := identity.split("/")
	if segments.size() > 1 and segments[-1] == "rack":
		segments.remove_at(segments.size() - 1)
	if segments.size() > 1 and segments[-2].begins_with("racks["):
		return segments[-2]
	return segments[-1] if not segments.is_empty() else identity

static func _rack_role(rack_type: String) -> String:
	match rack_type:
		"configured.riscv-hall.compute-rack-11.v1", "configured.riscv-hall.compute-rack-12.v1", "configured.riscv-hall.compute-rack-21.v1", "configured.riscv-hall.compute-rack-22.v1":
			return "Compute rack"
		"configured.riscv-hall.leaf-rack.v1":
			return "Leaf rack"
		"configured.riscv-hall.spine-rack.v1":
			return "Spine rack"
		_:
			return "Rack role unknown"

static func _label(id: String) -> String:
	var leaf := id.get_slice("/", id.get_slice_count("/") - 1)
	return leaf.get_slice(".", leaf.get_slice_count(".") - 1)

func cable_in_scope(cable: Dictionary, hall: String = "*", rack: String = "") -> bool:
	if hall == "*" and rack.is_empty(): return true
	for side in ["connector_a", "connector_b"]:
		var endpoint_rack := str(connector_racks.get(str(cable.get(side, "")), ""))
		if not racks.has(endpoint_rack): continue
		if (rack.is_empty() or endpoint_rack == rack) and (hall == "*" or racks[endpoint_rack].hall == hall): return true
	return false

func cable_search_text(cable: Dictionary) -> String:
	var text := JSON.stringify(cable)
	for side in ["connector_a", "connector_b"]:
		var connector: Dictionary = connector_by_id.get(str(cable.get(side, "")), {})
		text += " " + str(connector.get("bind_port", "")) + " " + str(connector.get("parent", ""))
	return text.to_lower()
