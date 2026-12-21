extends SceneTree
## Real engine reload in a persistent desktop, including invalid-input recovery.
var app: Node3D
var failures: Array[String] = []
var directory := ""
var source := ""
var feed := ""
var baseline := ""
var sequence := 0
var stopped_pids: Array[int] = []

func _initialize() -> void:
	_run.call_deferred()

func check(value: bool, message: String) -> void:
	if not value:
		failures.append(message)
		push_error(message)

func write(path: String, content: String) -> void:
	var file := FileAccess.open(path, FileAccess.WRITE)
	file.store_string(content)
	file.close()

func relative_path(from_directory: String, to_directory: String) -> String:
	var from_parts := from_directory.simplify_path().split("/", false)
	var to_parts := to_directory.simplify_path().split("/", false)
	var common := 0
	while common < from_parts.size() and common < to_parts.size() and from_parts[common] == to_parts[common]:
		common += 1
	var parts: Array[String] = []
	for _i in range(from_parts.size() - common): parts.append("..")
	for index in range(common, to_parts.size()): parts.append(to_parts[index])
	return "/".join(parts)

func publish(status: String, message := "Saved test definition") -> void:
	sequence += 1
	write(feed + ".next", JSON.stringify({"version": 1, "generation": sequence, "status": status, "source": source, "message": message}))
	DirAccess.rename_absolute(feed + ".next", feed)

func wait_for(condition: Callable) -> bool:
	var deadline := Time.get_ticks_msec() + 60000
	while not condition.call():
		if Time.get_ticks_msec() > deadline: return false
		await create_timer(0.05).timeout
	return true

func _run() -> void:
	directory = OS.get_environment("COMPUTWIN_EDITOR_TEST_DIR")
	if directory.is_empty():
		push_error("Set COMPUTWIN_EDITOR_TEST_DIR to a fresh test directory")
		quit(1)
		return
	DirAccess.make_dir_recursive_absolute(directory)
	var project := directory.path_join("machine with spaces")
	DirAccess.make_dir_recursive_absolute(project)
	source = project.path_join("design.v")
	feed = directory.path_join("editor.json")
	# One accepted session version; any other is rejected with the common message.
	var probe := CompuTwinEditorSession.new()
	probe.path = feed
	var messages: Array[String] = []
	probe.changed.connect(func(state: Dictionary): messages.append(str(state.get("message"))))
	write(feed, JSON.stringify({"version": 2, "generation": 1, "status": "ready", "source": source, "message": "x"}))
	probe.poll()
	check(messages == ["unsupported editor viewer session format: found 2, accepted 1"], "another session version is rejected with the common message")
	probe.free()
	DirAccess.remove_absolute(feed)
	var repository := ProjectSettings.globalize_path("res://../..").simplify_path()
	var native := repository.path_join("examples/designs/minimal-leaf-spine")
	baseline = FileAccess.get_file_as_string(native.path_join("design.v"))
	# Manifest paths must be relative: the shared libraries and specifications are
	# reached through a relative path from the project; the Verilog source and its
	# Tcl constraints are copied so the test edits them.
	var up := relative_path(project, repository)
	write(project.path_join("design.json"), JSON.stringify({
		"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
		"library_dirs": [up + "/libraries/devices", up + "/libraries/topologies"],
		"specifications": [up + "/specifications/illustrative.json"],
		"constraints": ["constraints.tcl"], "parameters": {}, "parameter_domains": {}, "objectives": []}))
	write(project.path_join("constraints.tcl"), FileAccess.get_file_as_string(native.path_join("constraints.tcl")))
	write(source, baseline)
	publish("ready")
	app = load("res://main.tscn").instantiate()
	app.editor_session_path = feed
	root.add_child(app)
	check(await wait_for(func(): return app.fabric_loaded), "initial saved machine loads")
	var initial: int = app.model.inventory_counts.devices
	var previous_pid: int = app.owned_pid
	check(initial == 11, "real baseline contains eleven devices")
	publish("waiting", "Unsaved machine edits")
	check(await wait_for(func(): return not app.fabric_loaded), "unsaved state invalidates readiness")
	check(app.busy_body.text.contains("previous saved"), "retained geometry is explicitly stale")
	stopped_pids.append(previous_pid)
	check(app.owned_pid == -1, "unsaved state releases backend")
	write(source, baseline.replace("i<8; i=i+1", "i<4; i=i+1"))
	publish("ready")
	check(await wait_for(func(): return app.fabric_loaded), "saved edit reloads in the same desktop")
	check(app.model.inventory_counts.devices < initial, "changed machine produces changed rendered inventory")
	previous_pid = app.owned_pid
	write(source, "module design; this is not valid verilog\n")
	publish("ready")
	check(await wait_for(func(): return app.busy_title.text == "Design could not be opened"), "invalid edit reports engine error")
	check(not app.fabric_loaded, "invalid edit is not represented as current")
	stopped_pids.append(previous_pid)
	write(source, baseline)
	publish("ready")
	check(await wait_for(func(): return app.fabric_loaded), "corrected file recovers without reopening window")
	check(app.model.inventory_counts.devices == initial, "recovered inventory matches corrected definition")
	previous_pid = app.owned_pid
	stopped_pids.append(previous_pid)
	# The app's own handler runs first: it stops the backend and requests quit.
	app.editor_session.closed.connect(_finish)
	publish("closed")
	await create_timer(5).timeout
	check(false, "editor closure was not consumed")
	quit(1)

func _finish() -> void:
	check(app.owned_pid == -1, "closing editor releases backend")
	if failures.is_empty():
		print("COMPUTWIN_EDITOR_STOPPED_PIDS " + JSON.stringify(stopped_pids))
		print("COMPUTWIN_EDITOR_SESSION_PASS")
	quit(0 if failures.is_empty() else 1)
