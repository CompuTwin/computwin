class_name CompuTwinHardware
extends RefCounted
## Visual family selection only. Never alters authored bounds or inventory.

const LABELS := {"gb200": "GB200 NVL72", "gb300": "GB300 NVL72", "vera_rubin": "Vera Rubin NVL72"}
const ALIASES := {
	"gb200": ["gb200", "gb200_nvl72", "nvidia_gb200_nvl72", "dgx_gb200"],
	"gb300": ["gb300", "gb300_nvl72", "gb300_nvl72_su", "nvidia_gb300_nvl72", "dgx_gb300"],
	"vera_rubin": ["vera_rubin_nvl72", "nvidia_vera_rubin_nvl72", "dgx_vera_rubin_nvl72", "vr200_nvl72"]}
const COMPONENT_PATTERNS := {
	"gb200": "^gb200_(?:tray|compute_tray|compute)(?:_s[0-9]+)?_[0-9]+$",
	"gb300": "^gb300_(?:nvl_compute_tray|compute_tray|compute)(?:_s[0-9]+)?_[0-9]+$",
	"vera_rubin": "^(?:vera_rubin|vr200)_(?:compute_tray|compute|tray)(?:_s[0-9]+)?_[0-9]+$"}

static func _normalized(value: Variant) -> String:
	return value.strip_edges().to_lower().replace("-", "_").replace(" ", "_") if value is String else ""

static func declared_family(data: Dictionary) -> String:
	var found: Dictionary = {}
	for field in ["rack_type", "template", "part", "model"]:
		var value := _normalized(data.get(field))
		for family in ALIASES:
			if value in ALIASES[family]: found[family] = true
	return str(found.keys()[0]) if found.size() == 1 else ""

static func component_family(data: Dictionary) -> String:
	var explicit := declared_family(data)
	if not explicit.is_empty(): return explicit
	var name := _normalized(data.get("name"))
	for family in COMPONENT_PATTERNS:
		if RegEx.create_from_string(COMPONENT_PATTERNS[family]).search(name) != null:
			return family
	return ""

static func assign(model: CompuTwinModel) -> void:
	var source_racks: Dictionary = {}
	var source_devices: Dictionary = {}
	for record in model.fabric.get("racks", []): source_racks[str(record.get("id", ""))] = record
	for record in model.fabric.get("devices", []): source_devices[str(record.get("path", ""))] = record
	var children: Dictionary = {}
	var compute_counts: Dictionary = {}
	for entry in model.entities.values():
		entry.hardware_profile = ""
		if entry.kind != "device" or str(entry.data.get("node_kind", "")) != "compute": continue
		compute_counts[entry.rack] = compute_counts.get(entry.rack, 0) + 1
		var data: Dictionary = source_devices.get(entry.id, entry.data)
		var family := component_family(data)
		entry.hardware_profile = family
		if not family.is_empty():
			if not children.has(entry.rack): children[entry.rack] = {}
			children[entry.rack][family] = children[entry.rack].get(family, 0) + (1 if int(entry.data.get("height_u", 0)) == 1 else 0)
	for entry in model.racks.values():
		var declared := declared_family(source_racks.get(entry.id, entry.data))
		var candidates: Dictionary = children.get(entry.id, {}).duplicate()
		if not declared.is_empty(): candidates[declared] = candidates.get(declared, 0)
		# Names alone identify an NVL72 cabinet only with the full 18 x 1U
		# population; a lone GB200 tray could belong to a different enclosure.
		if candidates.size() == 1:
			var family := str(candidates.keys()[0])
			if not declared.is_empty() or (candidates[family] == 18 and compute_counts.get(entry.id, 0) == 18):
				entry.hardware_profile = family
	for entry in model.entities.values():
		if entry.kind == "device" and str(entry.data.get("node_kind", "")) in ["compute", "nv_switch", "nvswitch"] and entry.hardware_profile.is_empty():
			entry.hardware_profile = model.racks.get(entry.rack, {}).get("hardware_profile", "")
