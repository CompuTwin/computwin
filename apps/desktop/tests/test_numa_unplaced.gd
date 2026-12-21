extends SceneTree

# RT-ARCH-128 box 2b: the real engine layout of examples/designs/numa (one host of
# unknown height, no rack) is explicit unplaced inventory, not omitted geometry or
# an invented rack. scripts/desktop/check.py captures /api/fabric/base and
# /api/layout from `computwin view` and passes their paths in the environment.

var failures: Array[String] = []
var assertions := 0

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func load_json(variable: String) -> Dictionary:
	var path := OS.get_environment(variable)
	check(not path.is_empty(), "%s names the captured engine response" % variable)
	var text := FileAccess.get_file_as_string(path)
	var value = JSON.parse_string(text)
	check(value is Dictionary, "%s holds a JSON object" % variable)
	return value if value is Dictionary else {}

func _initialize() -> void:
	var base := load_json("COMPUTWIN_NUMA_BASE")
	var layout := load_json("COMPUTWIN_NUMA_LAYOUT")
	var model := CompuTwinModel.new()
	check(model.ingest(base, layout).is_empty(), "the real NUMA layout is accepted")
	check(layout.get("unplaced_devices", []).size() == 1, "the engine reports exactly one unplaced device")
	check(model.unplaced_count == 1, "the desktop counts exactly one unplaced device")
	check(model.racks.is_empty(), "no rack is invented for the unplaced host")
	check(model.positioned_counts.devices == 0, "no device receives geometry")
	check(model.errors.is_empty(), "the unknown-height host is not dropped as invalid geometry")
	var path: String = layout.unplaced_devices[0].path if layout.get("unplaced_devices", []).size() == 1 else ""
	check(model.entities.has(path), "the unplaced host %s stays inspectable" % path)
	if model.entities.has(path):
		var host = model.entities[path]
		check(host.unplaced, "the host is marked unplaced")
		check(host.label.contains("unplaced"), "the host label says unplaced")
		check(not host.data.has("x") and not host.data.has("rack_id"), "the host has no manufactured coordinates or rack")
		var scene := CompuTwinScene.new()
		scene._ready()
		check(scene._asset_for(host) == "unplaced_diagram", "the host renders as an unplaced diagram, not a chassis")
		scene.free()
	# Negative controls: assigning the host a rack or a coordinate without a
	# placement is rejected rather than displayed as placed geometry.
	for field in ["rack_id", "x"]:
		var mutated := layout.duplicate(true)
		mutated.unplaced_devices[0][field] = "invented-rack" if field == "rack_id" else 0.0
		check(not CompuTwinModel.new().ingest(base, mutated).is_empty(), "an unplaced host with %s is rejected" % field)
	if failures.is_empty():
		print("COMPUTWIN_NUMA_UNPLACED_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d NUMA unplaced assertions failed" % [failures.size(), assertions])
		quit(1)
