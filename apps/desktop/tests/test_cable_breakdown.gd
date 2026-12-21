extends SceneTree
## Run: godot --headless --path apps/desktop --script res://tests/test_cable_breakdown.gd

const Breakdown = preload("res://scripts/cable_breakdown.gd")
var failures: Array[String] = []
var assertions := 0

func check(condition: bool, message: String) -> void:
	assertions += 1
	if not condition:
		failures.append(message)
		push_error(message)

func count(rows: Array, label: String) -> int:
	for row in rows:
		if row.label == label: return row.count
	return 0

func metadata() -> Dictionary:
	return {"cable_count": 12, "devices": [
		{"path": "device whose name says spine", "node_kind": "compute", "ports": [{"path": "opaque port A"}]},
		{"path": "opaque switch", "node_kind": "switch", "tier": "leaf", "ports": [{"path": "opaque port B"}]},
	], "panels": [{"id": "opaque panel", "ports_front": ["front exact"], "ports_back": ["back exact"]}],
	"transceivers": [{"id": "cage exact", "device_path": "device whose name says spine", "bind_port": "opaque port A", "connectors": ["lane exact"]}]}

func connectors() -> Array:
	return [{"id": "hash A", "parent": "cage exact"}, {"id": "hash B", "bind_port": "opaque port B"},
		{"id": "panel face unknown", "parent": "opaque panel"}]

func _initialize() -> void:
	var rows := [
		{"id": "trunk.misleading", "connector_a": "hash A", "connector_b": "front exact", "strand_count": 12, "length_m": 3.0, "medium": "fiber"},
		{"id": "patch.src.other", "connector_a": "front exact", "connector_b": "hash A", "strand_count": 2.0, "length_m": 0.0, "medium": "fiber"},
		{"id": "plain", "connector_a": "hash B", "connector_b": "back exact", "strand_count": 0, "length_m": 25.5, "medium": "copper", "cable_type": "DAC"},
		{"id": "spine.leaf.compute.front", "connector_a": "leaf.path.front", "connector_b": "spine.path.back", "strand_count": null, "length_m": null},
		{"id": "trunk.named", "connector_a": "lane exact", "connector_b": "panel face unknown", "strand_count": 4, "length_m": 1.0, "cable_class": "custom[b]class"},
	]
	var summary := Breakdown.summarize(rows, 8, metadata(), connectors())
	check(summary.scoped_count == 5 and summary.loaded_count == 8 and summary.materialized_count == 12, "Scoped, loaded and materialized coverage remain distinct")
	check(summary.total_strands == 18 and summary.known_strands_count == 4, "Strand sum counts known zero and records missing measurements separately")
	check(is_equal_approx(summary.total_length_m, 29.5) and summary.known_length_count == 4, "Installed length sums actual supplied lengths including zero")
	check(count(summary.by_medium, "fiber") == 2 and count(summary.by_medium, "Unknown medium") == 2, "Medium histogram includes unknown records")
	check(count(summary.by_strands, "0 strands") == 1 and count(summary.by_strands, "Unknown strands") == 1, "Strand histogram preserves zero and unknown as different values")
	check(count(summary.by_length, "0 m") == 1 and count(summary.by_length, ">0–1 m") == 1 and count(summary.by_length, ">1–3 m") == 1 and count(summary.by_length, ">25–50 m") == 1, "Length histogram places boundary and positive measurements correctly")
	check(count(summary.by_length, "Unknown length") == 1, "Missing length gets explicit histogram row")
	check(count(summary.by_kind, "Name category · Trunk") == 1 and count(summary.by_kind, "Type · DAC") == 1, "Legacy name category is distinguished from explicit type metadata")
	check(count(summary.by_kind, "Class · custom[b]class") == 1, "Explicit cable class takes precedence over misleading name prefix")
	check(summary.name_category_count == 2, "Only actually name-derived categories are counted as such")
	check(count(summary.by_roles, "Compute device ↔ Panel front") == 2, "Role pairs use metadata and aggregate reversed endpoints equally")
	check(count(summary.by_roles, "Leaf switch ↔ Panel back") == 1, "Switch tier and panel back membership produce exact endpoint roles")
	check(count(summary.by_roles, "Unknown endpoint ↔ Unknown endpoint") == 1, "Topology-like endpoint names never manufacture connectivity roles")
	check(count(summary.by_roles, "Compute device ↔ Panel (face unspecified)") == 1, "Explicit panel parent without face membership remains face-unspecified")
	check(summary.known_role_pairs == 4, "Role coverage excludes unclassified endpoints")
	for key in ["by_medium", "by_strands", "by_length", "by_kind", "by_roles"]:
		var total := 0
		for row in summary[key]: total += row.count
		check(total == rows.size(), "Every scoped record contributes exactly once to " + key)
	var text := Breakdown.to_text(summary)
	for heading in ["Cable coverage", "Scoped totals", "Length histogram", "Medium", "Strands per cable", "Cable kind / name category", "Endpoint roles"]:
		check(text.contains("[b]" + heading + "[/b]"), "Readable report includes " + heading)
	check(text.contains("Scoped · 5") and text.contains("Loaded · 8") and text.contains("Materialized · 12"), "Count display has no decimal suffixes")
	check(text.contains("Not loaded · 4 (reason not supplied)") and not text.contains("Internal / Filtered"), "Unloaded records are not assumed internal or conflated with selected scope")
	check(text.contains("custom[lb]b]class") and not text.contains("Class · custom[b]class"), "Metadata cannot inject BBCode formatting")
	check(text.contains("Name categories describe cable labels, not connectivity"), "Name-derived categories carry their interpretation limit")

	var invalid_rows := [{"strand_count": -1, "length_m": -1}, {"strand_count": 2.5, "length_m": NAN}, {"strand_count": INF, "length_m": INF}, {"strand_count": "12", "length_m": "3"}, {"strand_count": true, "length_m": false}]
	var invalid := Breakdown.summarize(invalid_rows, 5, {"cable_count": -1})
	check(invalid.known_strands_count == 0 and invalid.total_strands == 0, "Invalid/nonintegral strand measurements never contribute to totals")
	check(invalid.known_length_count == 0 and invalid.total_length_m == 0, "Invalid length measurements never contribute to totals")
	check(count(invalid.by_strands, "Unknown strands") == 5 and count(invalid.by_length, "Unknown length") == 5, "Malformed measurements are visibly unknown")
	check(invalid.materialized_count == null, "Invalid materialized count does not imply completeness")
	var empty := Breakdown.summarize([], 8, {})
	check(empty.scoped_count == 0 and empty.materialized_count == null, "Empty scope remains distinct from eight loaded records")
	check(Breakdown.to_text(empty).contains("No cables in this scope.") and Breakdown.to_text(empty).contains("Materialized · Not reported"), "Empty/missing data has explicit readable state")
	var contradictory := Breakdown.summarize(rows, 2, {"cable_count": 1})
	check(Breakdown.to_text(contradictory).contains("Scoped rows exceed") and Breakdown.to_text(contradictory).contains("Loaded rows exceed"), "Inconsistent coverage is not silently clamped to complete")

	var collision_base := metadata()
	collision_base.devices.append({"path": "conflicting device", "node_kind": "switch", "tier": "spine", "ports": [{"path": "opaque port A"}]})
	var roles := Breakdown.endpoint_roles(collision_base, connectors())
	check(roles["hash A"] == Breakdown.CONFLICT_ROLE, "Contradictory exact ownership remains unknown instead of arbitrary last winner")
	check(roles.get(" leaf.path.front", Breakdown.UNKNOWN_ROLE) == Breakdown.UNKNOWN_ROLE, "Opaque endpoint identities are not trimmed or rewritten")
	var unspecified := Breakdown.summarize([{"connector_a": "untyped port", "connector_b": "untyped port"}], 1, {"devices": [{"path": "untyped device", "ports": [{"path": "untyped port"}]}], "panels": null, "transceivers": null})
	check(unspecified.known_role_pairs == 0 and unspecified.by_roles[0].label.contains("device role unspecified"), "Known device identity without role metadata remains explicitly unclassified")
	var reversed := rows.duplicate()
	reversed.reverse()
	check(Breakdown.summarize(reversed, 8, metadata(), connectors()) == summary, "Histogram order is deterministic and independent of cable iteration order")
	var boundaries: Array = []
	for length in [0, 1, 3, 5, 10, 25, 50, 51]: boundaries.append({"length_m": length})
	var bins := Breakdown.summarize(boundaries, 8, {})
	for row in bins.by_length: check(row.count == 1, "Every length boundary lands in exactly its documented bin: " + row.label)
	var overflow := Breakdown.summarize([{"length_m": 1e308}, {"length_m": 1e308}], 2, {})
	check(overflow.total_length_m == null and Breakdown.to_text(overflow).contains("Sum exceeds numeric range"), "Overflowing length sum is explicit instead of an infinite installed length")
	if failures.is_empty():
		print("COMPUTWIN_CABLE_BREAKDOWN_TEST_PASS %d assertions" % assertions)
		quit(0)
	else:
		push_error("%d / %d cable breakdown assertions failed" % [failures.size(), assertions])
		quit(1)
