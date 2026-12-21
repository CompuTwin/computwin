extends SceneTree

var failures: Array[String] = []
var assertions := 0

func _initialize() -> void:
	_run.call_deferred()

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func find_grid(node: Node) -> GridContainer:
	if node is GridContainer: return node
	for child in node.get_children():
		var found := find_grid(child)
		if found != null: return found
	return null

func _run() -> void:
	var app = load("res://main.tscn").instantiate()
	root.add_child(app)
	await process_frame
	app.selected_id = "switch/opaque"
	var data := {
		"name": "Catalog switch", "path": "switch/opaque", "num_ports": 4,
		"faceplate": {"rows": 2, "columns": 2, "ports": [
			{"index": 3, "label": "P4", "row": 0, "column": 1},
			{"index": 1, "label": "P2", "row": 1, "column": 0}]},
		"ports": [
			{"index": 1, "path": "switch/opaque.p1", "connected_to": null, "cable_ids": []},
			{"index": 3, "path": "switch/opaque.p3", "connected_to": "peer.p0", "cable_ids": ["exact/cable four"]}],
		"transceivers": [{"port_index": 3, "port_label": "P4", "connectors": [
			{"port_index": 3, "connector_index": 0, "label": "A", "path": "lane:A", "connected_to": "peer.A", "cable_ids": ["breakout/A"]},
			{"port_index": 3, "connector_index": 1, "label": "B", "path": "lane:B", "connected_to": "peer.B", "cable_ids": ["breakout/B"]}]}]}
	app._show_faceplate(data)
	var grid := find_grid(app.faceplate_dialog)
	check(grid != null and grid.columns == 2, "catalog column count preserved")
	check(grid.get_child_count() == 4, "catalog rows and empty slots preserved")
	check(grid.get_child(0).get_child_count() == 0, "missing catalog slot remains empty")
	check(grid.get_child(1).get_child(0).text == "P4", "catalog row/column used rather than sorting by index")
	check(grid.get_child(2).get_child(0).text == "P2", "second row preserves exact catalog placement")
	check(grid.get_child(1).get_child_count() == 3, "transceiver breakout connectors rendered in cage")
	grid.get_child(1).get_child(1).pressed.emit()
	check(app.inspector_text.text.contains("Cage P4 · connector A") and not app.inspector_text.text.contains("Port 1"), "breakout names exact cage instead of fabricated index")
	check(app.inspector_text.text.contains("breakout%2FA"), "first breakout selects its own exact cable")
	grid.get_child(1).get_child(2).pressed.emit()
	check(app.inspector_text.text.contains("breakout%2FB") and not app.inspector_text.text.contains("breakout%2FA"), "distinct breakout closure preserves correct connectivity")
	grid.get_child(1).get_child(0).pressed.emit()
	check(app.inspector_text.text.contains("exact%2Fcable%20four"), "port click preserves opaque cable identity")
	grid.get_child(2).get_child(0).pressed.emit()
	check(app.inspector_text.text.contains("Unconnected") and not app.inspector_text.text.contains("<null>"), "unconnected state is readable")
	check(not app.inspector_text.text.contains("exact%2Fcable"), "unconnected port does not reuse previous port connectivity")
	app._show_faceplate({"name": "Unknown switch", "path": "unknown", "ports": [], "transceivers": []})
	check(find_grid(app.faceplate_dialog) == null, "missing catalog geometry never fabricates a port grid")

	var rack_rows := []
	for spec in [["rack/a", "opaque hall/a", "opaque row"], ["rack/b", "opaque hall/b", "opaque row"], ["rack/no-row", "opaque hall/a", null]]:
		rack_rows.append({"id": spec[0], "hall_id": spec[1], "row": spec[2], "x": rack_rows.size(), "y": 0, "z": 0, "width": 0.6, "height": 2, "depth": 1})
	app.model.ingest({"racks": rack_rows}, {"racks": rack_rows, "devices": [], "panels": []})
	app.scene.show_model(app.model)
	app.fabric_loaded = true
	app.selected_id = ""
	app.drift = {}
	app.logical = {}
	app.lane_errors.clear()
	app._overview()
	check(app.inspector_text.text.contains("Loading observation report") and not app.inspector_text.text.contains("No observation report"), "pending drift never claims report absence")
	check(app.inspector_text.text.contains("2 named rows") and app.inspector_text.text.contains("1 rack has no row metadata"), "rows counted by exact hall/row metadata; unassigned racks explicit")
	app._change_tab("drift")
	check(app.scope_label.text.contains("Loading") and not app.scope_label.text.contains("No drift report"), "drift explorer reports loading while its response is pending")
	app.lane_errors.drift = "Invalid drift document: missing available"
	app._overview()
	app._populate_list()
	check(app.scope_label.text.contains("missing available") and not app.scope_label.text.contains("No drift report"), "drift explorer preserves response failures without claiming report absence")
	check(app.inspector_text.text.contains("Unavailable") and app.inspector_text.text.contains("missing available") and not app.inspector_text.text.contains("No observation report"), "malformed drift reports its reason without an absence claim")
	app.lane_errors.clear()
	app.drift = {"available": false, "diffs": []}
	app._populate_list()
	check(app.scope_label.text.contains("No drift report"), "only an explicit unavailable report claims absence in the explorer")
	app.drift = {"available": true, "diffs": []}
	app._populate_list()
	check(app.scope_label.text.contains("0 matches") and not app.scope_label.text.contains("No drift report"), "an attached report without differences remains a loaded report")
	app.drift = {"available": false, "diffs": []}
	app.logical = {"nodes": [{"path": "a"}, {"path": "b"}], "links": [], "shown_links": 0, "total_links": 0}
	app._overview()
	check(app.inspector_text.text.contains("No observation report attached"), "explicit unavailable report alone claims no attached report")
	check(app.inspector_text.text.contains("2 nodes"), "logical overview reports actual supplied node count")
	app.logical.erase("nodes")
	app._overview()
	check(app.inspector_text.text.contains("Node count unavailable") and not app.inspector_text.text.contains("0 nodes"), "missing logical nodes never become a fabricated zero")
	app.logical = {}
	app.lane_errors.logical = "Topology unavailable"
	app._overview()
	check(not app.inspector_text.text.contains("0 nodes") and app.inspector_text.text.contains("Topology unavailable"), "failed logical lane does not claim zero nodes")
	app.selected_hall = "opaque hall/a"
	app._overview()
	check(app.inspector_text.text.contains("1 named row") and not app.inspector_text.text.contains("2 named rows"), "row count respects exact hall filter")
	app.selected_rack = "rack/a"
	app._overview()
	check(app.inspector_text.text.contains("1 positioned rack") and not app.inspector_text.text.contains("no row metadata"), "row summary respects exact rack scope")
	app.queue_free()
	await process_frame
	if failures.is_empty():
		print("COMPUTWIN_DESKTOP_FACEPLATE_TEST_PASS %d assertions" % assertions)
		quit(0)
	else: quit(1)
