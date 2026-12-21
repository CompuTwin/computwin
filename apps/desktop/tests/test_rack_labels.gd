extends SceneTree

var failures: Array[String] = []
func check(value: bool, message: String) -> void:
	if not value:
		failures.append(message)
		push_error(message)

func rack(id: String, row: String, rack_type: String) -> Dictionary:
	return {"id": id, "row": row, "rack_type": rack_type, "x": 0, "y": 0, "z": 0, "width": 1, "height": 2, "depth": 1}

func _initialize() -> void:
	var model := CompuTwinModel.new()
	var types := ["configured.riscv-hall.compute-rack-11.v1", "configured.riscv-hall.compute-rack-12.v1", "configured.riscv-hall.compute-rack-21.v1", "configured.riscv-hall.compute-rack-22.v1", "configured.riscv-hall.leaf-rack.v1", "configured.riscv-hall.spine-rack.v1", "configured.riscv-hall.leaf-rack.v1.evil", ""]
	var racks := []
	for i in types.size():
		racks.append(rack("opaque/%d/rack" % i, "hall/rows[%d]/row" % i, types[i]))
	var unknown := rack("compute/leaf/spine", "", "")
	unknown.erase("row")
	unknown.erase("rack_type")
	racks.append(unknown)
	racks.append(rack("site-a/shared/opaque/rack", "site-a/shared/row", ""))
	racks.append(rack("site-b/shared/opaque/rack", "site-b/shared/row", ""))
	var layout := {"racks": racks, "devices": [], "panels": []}
	check(model.ingest(layout, layout).is_empty(), "fixture must load")
	var labels := {}
	for i in racks.size():
		var id: String = racks[i].id
		var label: String = model.entities[id].label
		var role := "compute" if i < 4 else ("leaf" if i == 4 else ("spine" if i == 5 else "unknown"))
		check(label.to_lower().contains(role), "exact type must determine role: " + id)
		check(label.contains(id), "label must retain exact rack identity: " + id)
		if racks[i].has("row"):
			check(label.contains(racks[i].row), "label must retain exact row identity: " + id)
		else:
			check(label.contains("row unknown"), "missing row must stay unknown")
		check(not labels.has(label), "duplicate labels hide distinct racks")
		labels[label] = true
	for spec in [["RT591_FULL_LAYOUT", 32, 8, 2], ["RT591_CHANGED_LAYOUT", 24, 6, 2]]:
		var path := OS.get_environment(spec[0])
		if path.is_empty(): continue
		var actual: Variant = JSON.parse_string(FileAccess.get_file_as_string(path))
		check(actual is Dictionary, "retained layout must be valid JSON")
		if not actual is Dictionary: continue
		var imported := CompuTwinModel.new()
		check(imported.ingest(actual, actual).is_empty(), "retained layout must load")
		var counts := {"Compute rack": 0, "Leaf rack": 0, "Spine rack": 0, "Rack role unknown": 0}
		var observed := {}
		for entry in imported.racks.values():
			var identity: String = entry.id
			var label: String = entry.label
			var role := CompuTwinModel._rack_role(str(entry.data.get("rack_type", "")))
			counts[role] += 1
			check(label.contains(identity) and label.contains(str(entry.data.row)), "real rack/row identity lost: " + identity)
			check(not observed.has(label), "real rack label collision: " + identity)
			observed[label] = true
		check(counts["Compute rack"] == spec[1] and counts["Leaf rack"] == spec[2] and counts["Spine rack"] == spec[3] and counts["Rack role unknown"] == 0, "retained model role populations differ")
		print("RACK_LABELS_LAYOUT ", spec[0], " ", JSON.stringify(counts))
	if failures.is_empty():
		print("RACK_LABELS_PASS")
		quit(0)
	else:
		print("RACK_LABELS_FAIL %d" % failures.size())
		quit(1)
