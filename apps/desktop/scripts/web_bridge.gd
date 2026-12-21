class_name CompuTwinWebBridge
extends Node
## Browser transport adapter. Passive state enters presentation; API calls go
## through the extension's owned engine. No web CORS or loopback permissions.

signal state_changed(state: Dictionary)
class Pending:
	extends RefCounted
	signal completed(result: Dictionary)

var host: JavaScriptObject
var state_callback: JavaScriptObject
var reply_callback: JavaScriptObject
var sequence := 0
var pending: Dictionary = {}

func _ready() -> void:
	host = JavaScriptBridge.get_interface("computwinHost")
	state_callback = JavaScriptBridge.create_callback(_state)
	reply_callback = JavaScriptBridge.create_callback(_reply)
	host.attach(state_callback, reply_callback)

func _state(arguments: Array) -> void:
	var parser := JSON.new()
	if arguments.size() != 1 or parser.parse(str(arguments[0])) != OK or not parser.data is Dictionary: return
	state_changed.emit(parser.data)

func _reply(arguments: Array) -> void:
	var parser := JSON.new()
	if arguments.size() != 1 or parser.parse(str(arguments[0])) != OK or not parser.data is Dictionary: return
	var data: Dictionary = parser.data
	var id := int(data.get("id", -1))
	if not pending.has(id): return
	var operation: Pending = pending[id]
	pending.erase(id)
	operation.completed.emit(data.result)

func request(path: String, payload: Variant = null, binary := false) -> Dictionary:
	sequence += 1
	var operation := Pending.new()
	pending[sequence] = operation
	host.request(JSON.stringify({"id": sequence, "path": path, "payload": payload, "binary": binary}))
	return await operation.completed

func reload() -> void:
	host.reload()

func rendered(counts: Dictionary) -> void:
	host.rendered(JSON.stringify(counts))
