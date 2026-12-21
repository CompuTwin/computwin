class_name CompuTwinEditorSession
extends Node
## Passive state published atomically by the editor. No requests call back into
## VS Code; a newer generation describes a saved target or its pending state.

signal changed(state: Dictionary)
signal closed

const SESSION_VERSION := 1
var path := ""
var generation := -1
var last_text := ""
var timer := Timer.new()

func _ready() -> void:
	add_child(timer)
	timer.wait_time = 0.2
	timer.timeout.connect(poll)
	timer.start()
	poll()

func poll() -> void:
	if not FileAccess.file_exists(path):
		timer.stop()
		closed.emit()
		return
	var file := FileAccess.open(path, FileAccess.READ)
	if file == null: return
	var text := file.get_as_text()
	if text == last_text: return
	last_text = text
	var parser := JSON.new()
	if parser.parse(text) != OK:
		changed.emit({"status": "error", "message": "Invalid editor viewer session."})
		return
	var state: Variant = parser.data
	if state is Dictionary and state.get("version") != SESSION_VERSION:
		changed.emit({"status": "error", "message": "unsupported editor viewer session format: found %s, accepted %d" % [written_number(state.get("version")), SESSION_VERSION]})
		return
	if not state is Dictionary or not state.get("generation") is float \
		or state.generation != floor(state.generation) or state.generation < 0 \
		or state.get("status") not in ["ready", "waiting", "error", "closed"] \
		or not state.get("message") is String or not state.get("source") is String:
		changed.emit({"status": "error", "message": "Invalid editor viewer session."})
		return
	if state.generation <= generation: return
	generation = int(state.generation)
	if state.status == "closed":
		timer.stop()
		closed.emit()
	elif state.status == "ready" and not state.source.is_absolute_path():
		changed.emit({"status": "error", "message": "The editor supplied no absolute design path."})
	else:
		changed.emit(state)

## A number as it was written in the JSON: whole numbers have no fraction.
static func written_number(value: Variant) -> String:
	if value is float and value == floor(value): return str(int(value))
	return str(value)
