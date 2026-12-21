extends SceneTree

var failures: Array[String] = []
var assertions := 0

func check(ok: bool, message: String) -> void:
	assertions += 1
	if not ok:
		failures.append(message)
		push_error(message)

func _initialize() -> void:
	_run.call_deferred()

func _run() -> void:
	var model := CompuTwinModel.new()
	var racks: Array = []
	var devices: Array = []
	var families := ["gb200", "gb300", "vera_rubin"]
	for index in 3:
		var family: String = families[index]
		racks.append({"id": "rack/" + family, "rack_type": family + "_nvl72", "x": index * 2, "y": 0, "z": 0, "width": 0.6, "height": 2.236, "depth": 1.2})
		devices.append({"path": "device/" + family, "name": family + "_compute_tray_0", "rack_id": "rack/" + family, "node_kind": "compute", "device_type": "compute", "x": index * 2, "y": 1.2, "z": 0, "height_u": 1, "bounds": {"center": {"x": index * 2, "y": (1.2) + 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}}, "num_ports": 8})
		devices.append({"path": "nvlink/" + family, "name": "nvlink_tray_0", "rack_id": "rack/" + family, "node_kind": "nv_switch", "device_type": "switch", "x": index * 2, "y": 0.792, "z": 0, "height_u": 1, "bounds": {"center": {"x": index * 2, "y": (0.792) + 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}}, "num_ports": 144})
	var data := {"racks": racks, "devices": devices, "panels": []}
	check(model.ingest(data, data).is_empty(), "valid hardware profile fixture")
	var scene := CompuTwinScene.new()
	root.add_child(scene)
	scene.show_model(model)
	for family in families:
		check(scene._asset_for(model.entities["rack/" + family]) == "rack_" + family + "_nvl72", family + " rack chooses its reference cabinet")
		check(scene._asset_for(model.entities["device/" + family]) == family + "_compute_tray", family + " compute selects its own tray")
		check(scene._asset_for(model.entities["nvlink/" + family]) == family + "_nvlink_tray", family + " NVLink switch inherits its rack family")
		check(not scene._load_asset(family + "_nvlink_tray").is_empty(), family + " imports a real separate NVLink tray")
		check(is_equal_approx(model.entities["nvlink/" + family].box.position.y, 0.792), "central NVLink placement comes from the engine")
		check(is_equal_approx(model.entities["device/" + family].box.position.y, 1.2), "authored device position preserved")
		var asset: Dictionary = scene._load_asset("rack_" + family + "_nvl72")
		check(not asset.is_empty(), family + " cabinet imports real exported geometry")
		check(asset.parts.size() < 24, "live cabinet omits reference equipment draw calls")
		for part in asset.parts:
			check(not str(part.name).begins_with("Reference"), "reference equipment never renders in live topology")
		var tray: Dictionary = scene._load_asset(family + "_compute_tray")
		for part in tray.parts:
			check(not str(part.name).begins_with("Ports"), "decorative sockets never claim real connector positions")
	check(model.entities.size() == 9, "reference populations do not create topology inventory")
	for invalid in ["gb200_lab_server", "backup_gb300_compute_tray_0", "vera_cpu_tray_0", "vr200_cpu_0", "unrelated"]:
		check(CompuTwinHardware.component_family({"name": invalid}).is_empty(), "unknown or CPU-only component stays generic: " + invalid)
	var inferred_racks := [{"id": "compute", "rack_type": "standard", "x": 0, "y": 0, "z": 0, "width": 0.6, "height": 2.2, "depth": 1.2},
		{"id": "gb200-in-name-only", "rack_type": "standard", "x": 2, "y": 0, "z": 0, "width": 0.6, "height": 2.2, "depth": 1.2}]
	var inferred_devices: Array = []
	for index in 18:
		inferred_devices.append({"path": "tray/" + str(index), "name": "gb200_tray_s0_" + str(index), "rack_id": "compute", "node_kind": "compute", "device_type": "compute", "x": 0, "y": index * 0.044, "z": 0, "height_u": 1, "bounds": {"center": {"x": 0, "y": (index * 0.044) + 0.022, "z": 0}, "size": {"x": 0.4826, "y": 0.044, "z": 0.75}}, "num_ports": 8})
	var inferred := {"racks": inferred_racks, "devices": inferred_devices, "panels": []}
	check(model.ingest(inferred, inferred).is_empty(), "real example component naming fixture ingests")
	check(scene._asset_for(model.racks.compute) == "rack_gb200_nvl72", "18 identified GB200 1U trays select an NVL72 cabinet")
	check(scene._asset_for(model.racks["gb200-in-name-only"]) == "rack_cabinet", "rack IDs and design names never select a vendor model")
	inferred_devices[0].name = "gb300_nvl_compute_tray_s0_0"
	model.ingest(inferred, inferred)
	check(scene._asset_for(model.racks.compute) == "rack_cabinet", "mixed families retain a generic cabinet")
	inferred_devices.resize(1)
	model.ingest(inferred, inferred)
	check(scene._asset_for(model.racks.compute) == "rack_cabinet", "a single tray cannot establish an NVL72 population")
	var source := inferred.duplicate(true)
	source.racks[0].template = "vera_rubin_nvl72"
	inferred_devices[0].name = "unlabeled-tray"
	source.devices = inferred_devices
	model.ingest(source, inferred)
	check(scene._asset_for(model.racks.compute) == "rack_vera_rubin_nvl72", "exact source rack template selects the family even when layout omits template")
	check(scene._asset_for(model.entities["tray/0"]) == "vera_rubin_compute_tray", "compute trays inherit an explicitly declared rack profile")
	check(model.entities.size() == 3 and model.entities["tray/0"].data.num_ports == 8, "visual profiles preserve live inventory and connector facts")
	scene.free()
	if failures.is_empty():
		print("COMPUTWIN_HARDWARE_PROFILES_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d hardware profile assertions failed" % [failures.size(), assertions])
		quit(1)
