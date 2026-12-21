extends SceneTree
## Keep a real app-owned backend open so the driver can terminate this process.
func _initialize() -> void:
	_run.call_deferred()

func _run() -> void:
	var app: Node3D = load("res://main.tscn").instantiate()
	root.add_child(app)
	var deadline := Time.get_ticks_msec() + 60000
	while (app.owned_pid <= 0 if not OS.get_environment("COMPUTWIN_OWNER_STARTUP").is_empty() else not app.fabric_loaded):
		if Time.get_ticks_msec() >= deadline:
			push_error("owned backend did not load")
			quit(1)
			return
		await create_timer(0.05).timeout
	var receipt_path := OS.get_environment("COMPUTWIN_OWNER_RECEIPT")
	var file := FileAccess.open(receipt_path + ".next", FileAccess.WRITE)
	file.store_string(JSON.stringify({"owned_backend_pid": app.owned_pid, "api_url": app.api.base_url}))
	file.close()
	DirAccess.rename_absolute(receipt_path + ".next", receipt_path)
	if OS.get_environment("COMPUTWIN_OWNER_EXIT") == "normal":
		# The driver creates the close file when it is done with the session.
		var close_file := OS.get_environment("COMPUTWIN_OWNER_CLOSE_FILE")
		if not close_file.is_empty():
			while not FileAccess.file_exists(close_file):
				await create_timer(0.05).timeout
		app.notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
