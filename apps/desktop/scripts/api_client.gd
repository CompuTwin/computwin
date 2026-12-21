class_name CompuTwinAPI
extends Node

var base_url := ""
var web_bridge: CompuTwinWebBridge
var timeout_seconds := 60.0

func configure(url: String) -> String:
	var normalized := url.strip_edges().trim_suffix("/")
	if not (normalized.begins_with("http://") or normalized.begins_with("https://")):
		return "The engine address must use http:// or https://."
	base_url = normalized
	return ""

func request(path: String, payload: Variant = null) -> Dictionary:
	if web_bridge != null: return await web_bridge.request(path, payload)
	if base_url.is_empty():
		return {"ok": false, "error": "Open a topology to connect to the engine.", "status": 0}
	var http := HTTPRequest.new()
	http.timeout = timeout_seconds
	http.use_threads = true
	add_child(http)
	var headers := PackedStringArray(["Accept: application/json"])
	var method := HTTPClient.METHOD_GET
	var body := ""
	if payload != null:
		method = HTTPClient.METHOD_POST
		body = JSON.stringify(payload)
		headers.append("Content-Type: application/json")
	var started := http.request(base_url + path, headers, method, body)
	if started != OK:
		http.queue_free()
		return {"ok": false, "error": "Could not start engine request (%s)." % error_string(started), "status": 0}
	var response: Array = await http.request_completed
	http.queue_free()
	var result: int = response[0]
	var status: int = response[1]
	var bytes: PackedByteArray = response[3]
	return decode_response(result, status, bytes.get_string_from_utf8())

static func decode_response(result: int, status: int, body: String) -> Dictionary:
	if result != HTTPRequest.RESULT_SUCCESS:
		return {"ok": false, "error": "Engine connection failed (network result %d). Check that CompuTwin is still running, then retry." % result, "status": status}
	var parser := JSON.new()
	var parsed := parser.parse(body)
	if status < 200 or status >= 300:
		var message := "Engine returned HTTP %d." % status
		if parsed == OK and parser.data is Dictionary:
			message = str(parser.data.get("error", message))
		elif not body.strip_edges().is_empty():
			message += " " + body.substr(0, 400)
		if status == 503:
			message += " This capability is unavailable for the current input."
		var document: Dictionary = parser.data if parsed == OK and parser.data is Dictionary else {}
		return {"ok": false, "error": message, "status": status, "data": document}
	if parsed != OK or not parser.data is Dictionary:
		return {"ok": false, "error": "The engine returned an invalid JSON document.", "status": status}
	return {"ok": true, "data": parser.data, "status": status}

static func document_error(kind: String, data: Dictionary) -> String:
	var required: Dictionary = {}
	match kind:
		"logical": required = {"links": TYPE_ARRAY, "total_links": TYPE_FLOAT, "shown_links": TYPE_FLOAT}
		"drift": required = {"available": TYPE_BOOL, "diffs": TYPE_ARRAY}
		"failure": required = {"cable_id": TYPE_STRING, "causes_partition": TYPE_BOOL, "isolated_vertices": TYPE_FLOAT, "lost_pairs": TYPE_FLOAT, "original_components": TYPE_FLOAT, "resulting_components": TYPE_FLOAT, "severity": TYPE_FLOAT, "lost_required_pairs": TYPE_FLOAT}
		"logical_detail": required = {"source_device": TYPE_STRING, "target_device": TYPE_STRING, "connections": TYPE_ARRAY, "port_count": TYPE_FLOAT, "total_strands": TYPE_FLOAT}
	for field in required:
		var value: Variant = data.get(field)
		if required[field] == TYPE_FLOAT:
			if not ((value is float or value is int) and is_finite(float(value)) and float(value) >= 0):
				return "Invalid %s document: missing or invalid %s." % [kind, field]
		elif typeof(value) != required[field]:
			return "Invalid %s document: missing or invalid %s." % [kind, field]
	if kind == "drift" and data.get("available", false):
		if not data.get("summary") is Dictionary: return "Invalid drift document: available report has no summary."
		for field in ["matched", "missing", "unexpected", "conflicts", "stale", "total_desired", "total_observed"]:
			var value: Variant = data.summary.get(field)
			if not ((value is float or value is int) and float(value) >= 0): return "Invalid drift summary: missing or invalid %s." % field
	return ""
