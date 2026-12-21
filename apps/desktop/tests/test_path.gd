extends SceneTree
## Run: godot --headless --path apps/desktop --script res://tests/test_path.gd
## The Path panel's model (RT-ARCH-819 stage a): rows from an engine response, unknown and
## unavailable figures said as such and never as zero, alternative stepping, the failed state,
## and the scene's path marks.

const PathModel = preload("res://scripts/path_model.gd")
var failures: Array[String] = []
var assertions := 0

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func response() -> Dictionary:
	return {
		"from": {"path": "hosts[0]/server/nic0", "entity": "hosts[0]/server", "node_type": "ComputeNic"},
		"to": {"path": "hosts[7]/server/nic0", "entity": "hosts[7]/server", "node_type": "ComputeNic"},
		"routing": "any",
		"alternatives": {"index": 1, "count": 16, "complete": true},
		"hops": [
			{"index": 0, "relation": "physical-cable", "from_path": "hosts[0]/server/nic0", "to_path": "leaf_a/p0",
				"from_entity": "hosts[0]/server", "to_entity": "leaf_a", "cable_name": "hosts[0]/first_leaf/cable",
				"cable_ids": ["hosts[0]/first_leaf/cable"], "length_nm": 2000000000, "length_unknown": false,
				"latency_ps": {"value": 10000}, "loss_mdb": {"value": 350}},
			{"index": 1, "relation": "internal-forwarding", "from_path": "leaf_a/p0", "to_path": "leaf_a#crossbar",
				"from_entity": "leaf_a", "to_entity": "leaf_a", "cable_name": null, "cable_ids": [], "length_nm": null,
				"length_unknown": false, "latency_ps": {"unknown": "forwarding_latency of rt_leaf16 mode eth"}, "loss_mdb": {"unavailable": "no loss model"}},
			{"index": 2, "relation": "physical-cable", "from_path": "leaf_a/p8", "to_path": "spine/p0",
				"from_entity": "leaf_a", "to_entity": "spine", "cable_name": "fabric/links[0]/cable",
				"cable_ids": ["fabric/links[0]/cable"], "length_nm": null, "length_unknown": true,
				"latency_ps": {"unknown": "length"}, "loss_mdb": {"value": 0}},
		],
		"entities": ["hosts[0]/server", "leaf_a", "spine"],
		"totals": {"hops": 3, "cable_segments": 2, "cable_length_nm": null,
			"latency_ps": {"unknown": "length"}, "loss_mdb": {"unavailable": "no loss model"}},
		"failed": {"scopes": ["spine"], "cables": ["hosts[3]/first_leaf/cable"], "paths_removed": false},
	}

func _initialize() -> void:
	var data := response()
	check(PathModel.document_error(data).is_empty(), "a complete engine response is a valid path document")
	check(not PathModel.document_error({"hops": []}).is_empty(), "a response without alternatives or totals is rejected")

	var rows := PathModel.rows(data)
	check(rows.size() == 3, "one row per hop")
	check(rows[0].kind == "cable" and rows[1].kind == "forwarding", "kind of each hop")
	check(rows[0].length == "2 m", "an exact length in nanometers shows in meters: " + rows[0].length)
	check(rows[1].length == "-", "a hop with no mechanical length shows no length")
	check(rows[2].length == "length unknown", "a cable of unknown length says so")
	check(rows[0].latency == "10000 ps" and rows[0].loss == "350 mdB", "stated figures show their values: %s / %s" % [rows[0].latency, rows[0].loss])
	check(rows[1].latency.begins_with("unknown") and rows[1].latency.contains("forwarding_latency"), "an unknown figure is shown as unknown with the fact it lacks: " + rows[1].latency)
	check(rows[1].loss == "unavailable", "an unavailable figure is shown as unavailable: " + rows[1].loss)
	check(rows[2].loss == "0 mdB", "a stated zero is shown as zero")
	check(not rows[1].latency.contains("0 ps") and not rows[1].loss.contains(" 0"), "unknown is never shown as zero")
	check(PathModel.figure_text({"unavailable": "x"}, "ps") == "unavailable", "an unavailable figure is not a value")
	check(PathModel.figure_text(null, "ps") == "unavailable", "a missing figure is not a value")
	check(PathModel.figure_text({"value": 2.5}, "ps") == "2.500 ps", "a fractional value keeps its fraction")
	check(rows[0].text.contains("latency 10000 ps") and rows[0].text.contains("first_leaf/cable"), "the row text carries the cable name: " + rows[0].text)

	var totals := PathModel.totals_text(data)
	check(totals.contains("3 hops") and totals.contains("cable length unknown") and totals.contains("latency unknown (length)") and totals.contains("loss unavailable"), "totals keep unknown and unavailable: " + totals)
	var known := response()
	known.totals.cable_length_nm = 16000000000
	check(PathModel.totals_text(known).contains("cable length 16 m"), "a known total length is shown")

	check(PathModel.alternative_text(data) == "alternative 2 of 16", "alternative text is 1-based: " + PathModel.alternative_text(data))
	var capped := response()
	capped.alternatives = {"index": 0, "count": 4096, "complete": false}
	check(PathModel.alternative_text(capped) == "alternative 1 of at least 4096", "a capped count says at least: " + PathModel.alternative_text(capped))
	check(PathModel.stepped(data, 1) == 2 and PathModel.stepped(data, -1) == 0, "stepping moves by one")
	var first := response()
	first.alternatives.index = 0
	check(PathModel.stepped(first, -1) == 0 and not PathModel.can_step(first, -1) and PathModel.can_step(first, 1), "stepping stops at the first alternative")
	var last := response()
	last.alternatives.index = 15
	check(PathModel.stepped(last, 1) == 15 and not PathModel.can_step(last, 1) and PathModel.can_step(last, -1), "stepping stops at the last alternative")
	var single := response()
	single.alternatives = {"index": 0, "count": 1, "complete": true}
	check(not PathModel.can_step(single, 1) and not PathModel.can_step(single, -1), "a single path has nothing to step to")

	var failed := PathModel.failed_state(data)
	check(failed.scopes == ["spine"] and failed.cables == ["hosts[3]/first_leaf/cable"] and not failed.paths_removed, "the failed state is what the engine returned")
	check(PathModel.failed_text(data) == "Failed: spine, hosts[3]/first_leaf/cable", "failed text lists scopes then cables: " + PathModel.failed_text(data))
	check(PathModel.failed_text({"failed": {"scopes": [], "cables": []}}) == "", "no failures say nothing")
	check(PathModel.refusal_text({"error": "every path between 'a' and 'b' uses a failed unit (failed: spine)"}).contains("uses a failed unit"), "the engine's words are kept")

	check(PathModel.entities(data) == ["hosts[0]/server", "leaf_a", "spine"], "entities of the path in path order")
	check(PathModel.cable_ids(data) == ["hosts[0]/first_leaf/cable", "fabric/links[0]/cable"], "cable ids of the path, once each")

	var query := PathModel.request_path("a/p0", "b/p[1]", 0, "any", [], [])
	check(query == "/api/path?from=a%2Fp0&to=b%2Fp%5B1%5D", "a plain query: " + query)
	query = PathModel.request_path("a/p0", "b/p1", 3, "valley-free", ["spine", "rack x"], ["c/1"])
	check(query.contains("alternative=3") and query.contains("routing=valley-free") and query.contains("fail_scope=spine&fail_scope=rack%20x") and query.contains("fail_cable=c%2F1"), "failures repeat their parameter: " + query)

	# The scene draws the engine's path: marks on the path, others dimmed, failed units apart.
	var model := CompuTwinModel.new()
	var layout := {"racks": [], "devices": [], "panels": []}
	for index in 3:
		layout.devices.append({"path": "dev%d" % index, "name": "dev%d" % index, "node_kind": "switch", "x": index, "y": 0, "z": 0, "height_u": 1,
			"bounds": {"center": {"x": index, "y": 0.5, "z": 0}, "size": {"x": 0.4, "y": 0.04, "z": 0.7}}})
	check(model.ingest({"racks": [], "devices": [], "panels": []}, layout) == "", "a three-device layout ingests")
	var scene := CompuTwinScene.new()
	root.add_child(scene)
	scene.show_model(model)
	var dimmed := 0
	for child in scene.geometry.get_children():
		if child is MultiMeshInstance3D: dimmed += int(child.transparency > 0.0)
	check(dimmed == 0 and not scene.path_dimmed, "nothing is dimmed without a path")
	var on_path: Array[String] = ["dev0", "dev1"]
	var failed_units: Array[String] = ["dev2"]
	scene.show_path(on_path, failed_units)
	check(scene.path_marks.get_child_count() == 3, "one mark per path entity and failed unit: %d" % scene.path_marks.get_child_count())
	dimmed = 0
	for child in scene.geometry.get_children():
		if child is MultiMeshInstance3D: dimmed += int(child.transparency > 0.0)
	check(dimmed > 0 and scene.path_dimmed, "everything else is dimmed while a path is shown")
	var no_path: Array[String] = []
	scene.show_path(no_path, failed_units)
	check(not scene.path_dimmed and scene.path_marks.get_child_count() == 1, "failed units alone do not dim the scene")
	scene.show_path(on_path, failed_units)
	scene.clear_path()
	check(scene.path_marks.get_child_count() == 0 and not scene.path_dimmed, "clearing the path restores the scene")

	if failures.is_empty():
		print("COMPUTWIN_PATH_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d path assertions failed" % failures.size())
		quit(1)
