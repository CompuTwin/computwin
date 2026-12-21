class_name CompuTwinCableBreakdown
extends RefCounted
## Aggregate supplied scope rows. Identity and ownership are never parsed from names.

const UNKNOWN_ROLE := "Unknown endpoint"
const CONFLICT_ROLE := "Unknown endpoint (conflicting metadata)"
const LENGTH_LIMITS := [0.0, 1.0, 3.0, 5.0, 10.0, 25.0, 50.0, INF]
const LENGTH_LABELS := ["0 m", ">0–1 m", ">1–3 m", ">3–5 m", ">5–10 m", ">10–25 m", ">25–50 m", ">50 m"]

static func summarize(scoped_rows: Array, loaded_count: int, base: Dictionary, connector_rows: Array = []) -> Dictionary:
	var result := {"scoped_count": scoped_rows.size(), "loaded_count": loaded_count,
		"materialized_count": int(base.cable_count) if _whole(base.get("cable_count")) else null,
		"total_strands": 0, "known_strands_count": 0, "total_length_m": 0.0,
		"known_length_count": 0, "known_role_pairs": 0, "name_category_count": 0,
		"by_medium": {}, "by_strands": {}, "by_length": {}, "by_kind": {}, "by_roles": {}}
	var roles := endpoint_roles(base, connector_rows)
	for value in scoped_rows:
		var cable: Dictionary = value if value is Dictionary else {}
		var medium := _text(cable.get("medium"))
		_increment(result.by_medium, medium if not medium.is_empty() else "Unknown medium")
		var strands: Variant = cable.get("strand_count")
		if _whole(strands):
			result.known_strands_count += 1
			if result.total_strands != null:
				result.total_strands = result.total_strands + int(strands) if int(strands) <= 9223372036854775807 - result.total_strands else null
			_increment(result.by_strands, "%d strands" % int(strands))
		else:
			_increment(result.by_strands, "Unknown strands")
		var length: Variant = cable.get("length_m")
		if _nonnegative(length):
			result.known_length_count += 1
			if result.total_length_m != null:
				var sum := float(result.total_length_m) + float(length)
				result.total_length_m = sum if is_finite(sum) else null
			for index in LENGTH_LIMITS.size():
				if float(length) <= LENGTH_LIMITS[index]:
					_increment(result.by_length, LENGTH_LABELS[index])
					break
		else:
			_increment(result.by_length, "Unknown length")
		var kind := _kind(cable)
		_increment(result.by_kind, kind)
		if kind.begins_with("Name category · "): result.name_category_count += 1
		var a: String = roles.get(_identity(cable.get("connector_a")), UNKNOWN_ROLE)
		var b: String = roles.get(_identity(cable.get("connector_b")), UNKNOWN_ROLE)
		if not a.begins_with("Unknown endpoint") and not b.begins_with("Unknown endpoint"):
			result.known_role_pairs += 1
		# An unordered role pair groups reversed physical segments identically.
		_increment(result.by_roles, "%s ↔ %s" % ([a, b] if a <= b else [b, a]))
	for key in ["by_medium", "by_strands", "by_kind", "by_roles"]:
		result[key] = _sorted_rows(result[key])
	var lengths: Array[Dictionary] = []
	for label in LENGTH_LABELS + ["Unknown length"]:
		if result.by_length.has(label): lengths.append({"label": label, "count": result.by_length[label]})
	result.by_length = lengths
	return result

static func endpoint_roles(base: Dictionary, connector_rows: Array) -> Dictionary:
	var roles: Dictionary = {}
	var parents: Dictionary = {}
	var panels: Dictionary = {}
	for device in _records(base.get("devices")):
		if not device is Dictionary: continue
		var kind := _text(device.get("node_kind")).to_lower()
		var role := UNKNOWN_ROLE
		match kind:
			"switch":
				var tier := _text(device.get("tier"))
				role = tier.capitalize() + " switch" if not tier.is_empty() else "Switch"
			"compute": role = "Compute device"
			"gpu": role = "GPU"
			"nvswitch": role = "NVSwitch"
			_: role = "Unknown endpoint (device role unspecified)"
		_assign(parents, _identity(device.get("path")), role)
		for port in _records(device.get("ports")):
			if port is Dictionary: _assign(roles, _identity(port.get("path")), role)
	for panel in _records(base.get("panels")):
		if not panel is Dictionary: continue
		var id := _identity(panel.get("id"))
		if not id.is_empty(): panels[id] = true
		for face in ["front", "back"]:
			for port in _records(panel.get("ports_" + face)):
				_assign(roles, _identity(port), "Panel " + face)
	for transceiver in _records(base.get("transceivers")):
		if not transceiver is Dictionary: continue
		var via_device: String = parents.get(_identity(transceiver.get("device_path")), UNKNOWN_ROLE)
		var via_port: String = roles.get(_identity(transceiver.get("bind_port")), UNKNOWN_ROLE)
		var role := _combine(via_device, via_port)
		_assign(parents, _identity(transceiver.get("id")), role)
		for connector in _records(transceiver.get("connectors")):
			_assign(roles, _identity(connector), role)
	for connector in connector_rows:
		if not connector is Dictionary: continue
		var id := _identity(connector.get("id"))
		var parent := _identity(connector.get("parent"))
		var role := _combine(roles.get(_identity(connector.get("bind_port")), UNKNOWN_ROLE), parents.get(parent, UNKNOWN_ROLE))
		role = _combine(roles.get(id, UNKNOWN_ROLE), role)
		if role == UNKNOWN_ROLE and panels.has(parent): role = "Panel (face unspecified)"
		_assign(roles, id, role)
	return roles

static func to_text(summary: Dictionary) -> String:
	var total := int(summary.scoped_count)
	var text := "[b]Cable coverage[/b]\nScoped · %d\nLoaded · %d\nMaterialized · %s\n" % [total, int(summary.loaded_count), str(summary.materialized_count) if summary.materialized_count != null else "Not reported"]
	if int(summary.loaded_count) < total:
		text += "[color=#edb18f]Scoped rows exceed the loaded count; coverage metadata is inconsistent.[/color]\n"
	if summary.materialized_count != null:
		if int(summary.materialized_count) < int(summary.loaded_count):
			text += "[color=#edb18f]Loaded rows exceed the materialized total; coverage metadata is inconsistent.[/color]\n"
		elif int(summary.materialized_count) > int(summary.loaded_count):
			text += "Not loaded · %d (reason not supplied)\n" % (int(summary.materialized_count) - int(summary.loaded_count))
	text += "\n[b]Scoped totals[/b]\nStrands · %s across %d / %d cables with recorded counts\n" % [str(summary.total_strands) if summary.total_strands != null else "Sum exceeds numeric range", int(summary.known_strands_count), total]
	text += "Installed length · %s across %d / %d cables with recorded lengths\n" % [("%.3f m" % float(summary.total_length_m)) if summary.total_length_m != null else "Sum exceeds numeric range", int(summary.known_length_count), total]
	text += "Both endpoint roles known · %d / %d cables\n" % [int(summary.known_role_pairs), total]
	for section in [["Length histogram", "by_length"], ["Medium", "by_medium"], ["Strands per cable", "by_strands"], ["Cable kind / name category", "by_kind"], ["Endpoint roles", "by_roles"]]:
		text += "\n[b]%s[/b]\n" % section[0]
		if summary[section[1]].is_empty(): text += "No cables in this scope.\n"
		for row in summary[section[1]]:
			text += "%s · %d\n" % [_escape(row.label), int(row.count)]
	if int(summary.name_category_count) > 0:
		text += "\nName categories describe cable labels, not connectivity. Endpoint roles use exact engine ownership metadata.\n"
	return text

static func _kind(cable: Dictionary) -> String:
	for field in ["kind", "cable_kind", "cable_type", "cable_class"]:
		var value := _text(cable.get(field))
		if not value.is_empty(): return "%s · %s" % [{"kind": "Kind", "cable_kind": "Kind", "cable_type": "Type", "cable_class": "Class"}[field], value]
	var id := _identity(cable.get("id"))
	var lower := id.to_lower()
	for pair in [["patch.src.", "Source patch"], ["patch.dst.", "Destination patch"], ["patch.", "Patch"], ["trunk.", "Trunk"], ["nvlink.", "NVLink"], ["direct.", "Direct"]]:
		if lower.begins_with(pair[0]): return "Name category · " + pair[1]
	return "Unspecified kind"

static func _identity(value: Variant) -> String:
	return value if value is String else ""

static func _records(value: Variant) -> Array:
	return value if value is Array else []

static func _text(value: Variant) -> String:
	return value.strip_edges() if value is String else ""

static func _nonnegative(value: Variant) -> bool:
	return (value is int or value is float) and is_finite(float(value)) and float(value) >= 0

static func _whole(value: Variant) -> bool:
	return _nonnegative(value) and float(value) <= 9007199254740991.0 and float(value) == floor(float(value))

static func _assign(target: Dictionary, id: String, role: String) -> void:
	if not id.is_empty(): target[id] = _combine(target.get(id, UNKNOWN_ROLE), role)

static func _combine(a: String, b: String) -> String:
	if a == UNKNOWN_ROLE: return b
	if b == UNKNOWN_ROLE: return a
	return a if a == b else CONFLICT_ROLE

static func _increment(rows: Dictionary, label: String) -> void:
	rows[label] = rows.get(label, 0) + 1

static func _sorted_rows(counts: Dictionary) -> Array[Dictionary]:
	var rows: Array[Dictionary] = []
	for label in counts: rows.append({"label": label, "count": counts[label]})
	rows.sort_custom(func(a: Dictionary, b: Dictionary): return a.count > b.count if a.count != b.count else a.label < b.label)
	return rows

static func _escape(value: String) -> String:
	return value.replace("[", "[lb]")
