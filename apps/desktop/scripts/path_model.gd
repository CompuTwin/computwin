class_name CompuTwinPath
extends RefCounted
## The Path panel's model (RT-ARCH-819 stage a). The engine answers `GET /api/path`; this
## script only turns the answer into rows and text. It never searches, orders or measures a path.

const FIGURE_UNKNOWN := "unknown"
const FIGURE_UNAVAILABLE := "unavailable"

## The request path for one path query. Repeated failures repeat their parameter.
static func request_path(from_port: String, to_port: String, alternative: int, routing: String, fail_scopes: Array, fail_cables: Array) -> String:
	var query: Array[String] = ["from=" + from_port.uri_encode(), "to=" + to_port.uri_encode()]
	if alternative > 0: query.append("alternative=%d" % alternative)
	if not routing.is_empty() and routing != "any": query.append("routing=" + routing.uri_encode())
	for scope in fail_scopes: query.append("fail_scope=" + str(scope).uri_encode())
	for cable in fail_cables: query.append("fail_cable=" + str(cable).uri_encode())
	return "/api/path?" + "&".join(query)

## One figure of a hop or of the totals as text. Unknown and unavailable figures are said, never
## shown as zero.
static func figure_text(figure: Variant, unit: String) -> String:
	if not figure is Dictionary: return FIGURE_UNAVAILABLE
	if figure.has("value"):
		var value: Variant = figure.value
		if (value is int or value is float) and is_finite(float(value)):
			return "%s %s" % [_number(float(value)), unit]
		return FIGURE_UNAVAILABLE
	if figure.has("unknown"): return "%s (%s)" % [FIGURE_UNKNOWN, str(figure.unknown)]
	return FIGURE_UNAVAILABLE

static func _number(value: float) -> String:
	if is_equal_approx(value, round(value)): return str(int(round(value)))
	return "%.3f" % value

## A cable length in exact nanometers as text; a hop with no mechanical length says so.
static func length_text(hop: Dictionary) -> String:
	var length: Variant = hop.get("length_nm")
	if length is int or length is float:
		return "%s m" % _number(float(length) / 1e9)
	if hop.get("length_unknown", false): return "length unknown"
	return "-"

static func kind_text(hop: Dictionary) -> String:
	match str(hop.get("relation", "")):
		"physical-cable": return "cable"
		"internal-forwarding": return "forwarding"
		"internal-link": return "internal link"
	return str(hop.get("relation", "hop"))

## The last two segments of a path, enough to read a hop in a narrow list.
static func short_name(path: String) -> String:
	var segments := path.split("/")
	if segments.size() <= 2: return path
	return "/".join(segments.slice(segments.size() - 2))

static func hop_name(hop: Dictionary) -> String:
	var cable: Variant = hop.get("cable_name")
	if cable is String and not cable.is_empty() and str(hop.get("relation", "")) == "physical-cable":
		return short_name(cable)
	return "%s -> %s" % [short_name(str(hop.get("from_path", ""))), short_name(str(hop.get("to_path", "")))]

## The hop list as display rows: kind, name, length, latency, loss, and the full text.
static func rows(response: Dictionary) -> Array:
	var result: Array = []
	for hop in response.get("hops", []):
		var row := {
			"index": int(hop.get("index", result.size())),
			"kind": kind_text(hop),
			"name": hop_name(hop),
			"length": length_text(hop),
			"latency": figure_text(hop.get("latency_ps"), "ps"),
			"loss": figure_text(hop.get("loss_mdb"), "mdB"),
			"cable_ids": hop.get("cable_ids", []),
			"from_entity": hop.get("from_entity"),
			"to_entity": hop.get("to_entity"),
		}
		row["text"] = "%d  %s  %s  %s  latency %s  loss %s" % [int(row.index) + 1, row.kind, row.name, row.length, row.latency, row.loss]
		result.append(row)
	return result

static func totals_text(response: Dictionary) -> String:
	var totals: Dictionary = response.get("totals", {})
	var length: Variant = totals.get("cable_length_nm")
	var length_part := "cable length unknown" if length == null else "cable length %s m" % _number(float(length) / 1e9)
	return "%d hops · %s · latency %s · loss %s" % [int(totals.get("hops", 0)), length_part, figure_text(totals.get("latency_ps"), "ps"), figure_text(totals.get("loss_mdb"), "mdB")]

## "alternative 2 of 16"; a capped count says so ("at least").
static func alternative_text(response: Dictionary) -> String:
	var alternatives: Dictionary = response.get("alternatives", {})
	var count := int(alternatives.get("count", 0))
	var complete: bool = alternatives.get("complete", true)
	return "alternative %d of %s%d" % [int(alternatives.get("index", 0)) + 1, "" if complete else "at least ", count]

## The alternative index after stepping by `direction` (-1 or 1), clamped to the engine's count.
static func stepped(response: Dictionary, direction: int) -> int:
	var alternatives: Dictionary = response.get("alternatives", {})
	var index := int(alternatives.get("index", 0))
	var count := int(alternatives.get("count", 1))
	return clampi(index + direction, 0, maxi(0, count - 1))

static func can_step(response: Dictionary, direction: int) -> bool:
	return stepped(response, direction) != int(response.get("alternatives", {}).get("index", 0))

## What the engine says failed: scopes and cables as given back.
static func failed_state(response: Dictionary) -> Dictionary:
	var failed: Variant = response.get("failed", {})
	if not failed is Dictionary: failed = {}
	return {"scopes": failed.get("scopes", []), "cables": failed.get("cables", []), "paths_removed": bool(failed.get("paths_removed", false))}

static func failed_text(response: Dictionary) -> String:
	var state := failed_state(response)
	var units: Array = []
	units.append_array(state.scopes)
	units.append_array(state.cables)
	if units.is_empty(): return ""
	return "Failed: " + ", ".join(units)

## The layout entities the path touches, in path order, as the engine lists them.
static func entities(response: Dictionary) -> Array[String]:
	var result: Array[String] = []
	for id in response.get("entities", []): result.append(str(id))
	return result

## Every cable id of the path, once, by hop and then by the hop’s membership order.
static func cable_ids(response: Dictionary) -> Array[String]:
	var result: Array[String] = []
	for hop in response.get("hops", []):
		for id in hop.get("cable_ids", []):
			if not result.has(str(id)): result.append(str(id))
	return result

## A refused query (HTTP 422) carries the engine's wording and the failed state.
static func refusal_text(result: Dictionary) -> String:
	return str(result.get("error", "No path."))

static func document_error(data: Dictionary) -> String:
	if not data.get("hops") is Array: return "Invalid path document: missing hops."
	if not data.get("alternatives") is Dictionary: return "Invalid path document: missing alternatives."
	if not data.get("totals") is Dictionary: return "Invalid path document: missing totals."
	return ""
