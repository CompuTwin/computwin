class_name CompuTwinDetail
extends RefCounted

static func escape(value: Variant) -> String:
	return str(value).replace("[", "[lb]")

static func field(label: String, value: Variant) -> String:
	if value == null: return ""
	return "[b]%s[/b]\n%s\n\n" % [label, escape(value)]

# Exact readable length from meters: millimeters below one meter (RT-ARCH-797).
static func length_text(meters: float) -> String:
	if absf(meters) < 1.0: return "%s mm" % String.num(meters * 1000.0, 6)
	return "%s m" % String.num(meters, 9)

static func cable_link(id: Variant) -> String:
	return "[url=cable:%s]%s[/url]" % [str(id).uri_encode(), escape(id)]

static func cables(port: Dictionary) -> String:
	var text := ""
	for id in port.get("cable_ids", []): text += cable_link(id) + "\n"
	for id in port.get("trunk_cable_ids", []): text += "Trunk · " + cable_link(id) + "\n"
	return text

static func cable(data: Dictionary, connectors: Dictionary = {}, geometry: Dictionary = {}) -> String:
	var text := field("Identity", data.get("id"))
	for side in ["a", "b"]:
		var id := str(data.get("connector_" + side, ""))
		var connector: Dictionary = connectors.get(id, {})
		var label := str(nonempty(connector.get("bind_port"), nonempty(connector.get("parent"), "Binding unavailable")))
		text += field("Endpoint " + side.to_upper(), label + "\n" + id)
	if data.get("length_m") != null: text += field("Installed length", length_text(float(data.length_m)))
	if data.get("strand_count") != null: text += field("Strands", int(data.strand_count))
	for key in ["medium", "cable_class", "cable_type", "bundle"]:
		text += field(key.replace("_", " ").capitalize(), data.get(key))
	if geometry.is_empty(): return text + "Loading cable route…"
	match geometry.get("route_kind", "unavailable"):
		"assigned_pathway":
			text += field("Cable run", "Assigned pathway")
			text += field("Pathway segments", "\n".join(geometry.get("pathway_segments", [])))
		"layout_guidance":
			text += field("Cable run", "Layout guidance · cabinet exits, risers and row crossings")
			text += "Installation clearances, bend radii and slack still need review.\n\n"
		_:
			return text + field("Routing unavailable", geometry.get("route_reason", "Engine did not supply a route."))
	if geometry.get("route_length_m") != null:
		var run_length := float(geometry.route_length_m)
		text += field("Run length", "%.2f m" % run_length)
		if data.get("length_m") != null and run_length > float(data.length_m) + 0.01:
			text += "[color=#edb18f]Run exceeds the recorded cable length by %.2f m.[/color]\n" % (run_length - float(data.length_m))
	return text

static func detail(data: Dictionary) -> String:
	var text := field("Identity", data.get("path", data.get("id")))
	if data.get("ports") is Array:
		text += "[b]Ports · %d[/b]\n" % data.ports.size()
		for port in data.ports:
			text += "\n[b]Port %d · %s[/b]\n" % [int(port.get("index", 0)) + 1, escape(port.get("direction", ""))]
			text += escape(nonempty(port.get("peer_device_name"), nonempty(port.get("connected_to")))) + "\n"
			text += cables(port)
			for key in ["connector_type", "strand_count", "medium"]:
				if port.get(key) != null: text += "%s · %s\n" % [key.replace("_", " ").capitalize(), escape(int(port[key]) if key == "strand_count" else port[key])]
		if not data.get("faceplate") is Dictionary:
			text += "\n[color=#edb18f]Physical faceplate layout unavailable: no exact catalog geometry matches this switch.[/color]\n"
		for cage in data.get("transceivers", []):
			text += "\n[b]Cage %s · %s[/b]\n" % [escape(cage.get("port_label", "")), escape(cage.get("form_factor", ""))]
			for connector in cage.get("connectors", []):
				text += "\n%s · %s\n" % [escape(connector.get("label", "Connector")), escape(nonempty(connector.get("connected_to")))]
				text += cables(connector)
				if connector.get("lane_ports") is Array:
					text += "Lanes · %s\n" % escape(", ".join(connector.lane_ports))
	elif data.get("nics") is Array:
		text += "[b]Network interfaces · %d[/b]\n" % data.nics.size()
		for nic in data.nics:
			text += "\n[b]NIC %d[/b]\n%s\n" % [int(nic.get("index", 0)), escape(nic.get("port_path", ""))]
			text += escape(nonempty(nic.get("connected_to"))) + "\n" + cables(nic)
		var nv: Variant = data.get("nvlink_summary")
		if nv is Dictionary:
			text += "\n[b]NVLink internals[/b]\n%d GPUs · %d NVSwitches\n%d lanes\n" % [int(nv.get("gpu_count", 0)), int(nv.get("nvswitch_count", 0)), int(nv.get("total_nvlink_lanes", 0))]
			for gpu in nv.get("gpus", []):
				text += "\nGPU %d · %s\n" % [int(gpu.get("index", 0)), escape(gpu.get("path", ""))]
				for connection in gpu.get("nvlink_connections", []):
					var peer: String = str(connection.get("peer_port", connection.get("nvswitch_port", "")))
					var bridge: String = " (GPU bridge)" if connection.get("peer_kind") == "gpu" else ""
					text += "%s → %s%s\n" % [escape(connection.get("gpu_port", "")), escape(peer), bridge]
	elif data.get("wiring") is Array:
		text += field("Rack", data.get("rack_id")) + field("Connector", data.get("connector_type"))
		text += "%d front positions · %d back positions\n\n[b]Front / back wiring[/b]\n" % [int(data.get("positions", 0)), int(data.get("back_positions", 0))]
		for wire in data.wiring:
			text += "\n[b]Front %d ↔ back %d[/b]\n" % [int(wire.get("front_position", 0)), int(wire.get("back_position", 0))]
			for side in ["front", "back"]:
				text += "%s · %s\n" % [side.capitalize(), escape(nonempty(wire.get(side + "_peer")))]
				if wire.get(side + "_cable_id") != null: text += cable_link(wire[side + "_cable_id"]) + "\n"
			if wire.get("strand_count") != null: text += "%d strands\n" % int(wire.strand_count)
	return text

static func logical(data: Dictionary) -> String:
	var text := field("Source device", data.get("source_device")) + field("Destination device", data.get("target_device"))
	text += "%d ports · %d strands\n" % [int(data.get("port_count", 0)), int(data.get("total_strands", 0))]
	for connection in data.get("connections", []):
		text += "\n[b]Port connection[/b]\n%s\n→ %s\n" % [escape(connection.get("source_port", "")), escape(connection.get("target_port", ""))]
		text += "%d strands · %s\n" % [int(connection.get("strands", 0)), escape(connection.get("medium", ""))]
		if connection.get("total_length_nm") != null: text += "%s total physical length\n" % length_text(float(connection.total_length_nm) / 1e9)
		for segment in connection.get("physical_path", []):
			text += "\n[b]%s · %s[/b]\n" % [escape(segment.get("kind", "Segment")), escape(segment.get("role", ""))]
			if segment.get("cable_id") != null: text += cable_link(segment.cable_id) + "\n"
			text += "%s\n→ %s\n" % [escape(segment.get("connector_a", "")), escape(segment.get("connector_b", ""))]
			if segment.get("panel_id") != null: text += "Panel · %s\n" % escape(segment.panel_id)
	return text

static func evidence(value: Variant, depth: int = 0) -> String:
	# Readable names and values, preserving source evidence without a JSON dump.
	if value is Dictionary:
		var text := ""
		for key in value:
			text += "[b]%s[/b]\n%s\n" % [escape(str(key).replace("_", " ").capitalize()), evidence(value[key], depth + 1)]
		return text
	if value is Array:
		var text := ""
		for item in value: text += "• " + evidence(item, depth + 1) + "\n"
		return text
	return "Not recorded" if value == null else escape(value)

static func nonempty(value: Variant, fallback: Variant = "Unconnected") -> Variant:
	return fallback if value == null or str(value).is_empty() else value

static func connector(data: Dictionary, cage_label: String) -> String:
	var text := "[b]Cage %s · connector %s[/b]\n\n" % [escape(cage_label), escape(data.get("label", "Unspecified"))]
	text += field("Connector identity", data.get("path"))
	text += field("Peer", nonempty(data.get("peer_device_name"), nonempty(data.get("connected_to"))))
	text += cables(data)
	text += "\n[b]Lane ports[/b]\n"
	for lane in data.get("lane_ports", []): text += escape(lane) + "\n"
	for key in ["connector_type", "medium", "direction"]: text += field(key.replace("_", " ").capitalize(), data.get(key))
	if data.get("strand_count") != null: text += field("Strands", int(data.strand_count))
	return text
