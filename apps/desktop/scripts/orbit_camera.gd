class_name CompuTwinCamera
extends Camera3D

signal picked(screen_position: Vector2)
signal activated(screen_position: Vector2)
var pivot := Vector3.ZERO
var goal_pivot := Vector3.ZERO
var distance := 8.0
var goal_distance := 8.0
var yaw := 0.65
var goal_yaw := 0.65
var pitch := 0.42
var goal_pitch := 0.42
var home_bounds := AABB(Vector3(-2, 0, -2), Vector3(4, 2, 4))
var dragging := false
var moved := false
var press_position := Vector2.ZERO
var pan_mode := false
var drag_button := MOUSE_BUTTON_NONE

func _ready() -> void:
	fov = 45
	near = 0.02
	far = 20000
	current = true

func frame(box: AABB, instant: bool = false) -> void:
	goal_pivot = box.get_center()
	var aspect := maxf(0.4, get_viewport().get_visible_rect().size.aspect())
	var vertical_angle := deg_to_rad(fov / 2.0)
	var limiting_angle := atan(tan(vertical_angle) * minf(aspect * 0.9, 0.9))
	goal_distance = maxf(1.0, box.size.length() * 0.6 / sin(limiting_angle))
	if instant:
		pivot = goal_pivot
		distance = goal_distance
		_update_transform()

func reset_view() -> void:
	goal_yaw = 0.65
	goal_pitch = 0.42
	frame(home_bounds)

func set_view(view: String) -> void:
	goal_yaw = 0.0
	goal_pitch = PI / 2.0 - 0.005 if view == "top" else 0.05

func _process(delta: float) -> void:
	var weight := 1.0 - exp(-12.0 * delta)
	pivot = pivot.lerp(goal_pivot, weight)
	distance = lerpf(distance, goal_distance, weight)
	yaw = lerpf(yaw, goal_yaw, weight)
	pitch = lerpf(pitch, goal_pitch, weight)
	_update_transform()

func _update_transform() -> void:
	position = pivot + Vector3(sin(yaw) * cos(pitch), sin(pitch), cos(yaw) * cos(pitch)) * distance
	look_at(pivot, Vector3.UP)

func _unhandled_input(event: InputEvent) -> void:
	# Some controls pass unconsumed wheel/gesture events through to the scene.
	if get_viewport().gui_get_hovered_control() != null:
		return
	if event is InputEventMouseButton:
		if event.button_index == MOUSE_BUTTON_WHEEL_UP and event.pressed:
			_zoom(event.factor if event.factor > 0 else 1.0)
		elif event.button_index == MOUSE_BUTTON_WHEEL_DOWN and event.pressed:
			_zoom(-event.factor if event.factor > 0 else -1.0)
		elif event.button_index in [MOUSE_BUTTON_LEFT, MOUSE_BUTTON_MIDDLE, MOUSE_BUTTON_RIGHT]:
			if event.pressed:
				if event.button_index == MOUSE_BUTTON_LEFT and event.double_click and not event.shift_pressed:
					dragging = false
					drag_button = MOUSE_BUTTON_NONE
					activated.emit(event.position)
					return
				dragging = true
				drag_button = event.button_index
				moved = false
				press_position = event.position
				pan_mode = event.button_index == MOUSE_BUTTON_MIDDLE or event.shift_pressed
			elif dragging and event.button_index == drag_button:
				if not moved and not pan_mode and event.button_index == MOUSE_BUTTON_LEFT:
					picked.emit(event.position)
				dragging = false
				drag_button = MOUSE_BUTTON_NONE
	elif event is InputEventMouseMotion and dragging:
		if event.position.distance_to(press_position) > 3:
			moved = true
		if pan_mode:
			var scale := distance * 0.0014
			goal_pivot += (-global_basis.x * event.relative.x + global_basis.y * event.relative.y) * scale
		else:
			goal_yaw -= event.relative.x * 0.006
			goal_pitch = clampf(goal_pitch + event.relative.y * 0.006, -0.1, PI / 2.0 - 0.005)
	elif event is InputEventPanGesture:
		# macOS precise mouse/trackpad scrolling arrives as a pan gesture.
		_zoom(-event.delta.y)
	elif event is InputEventMagnifyGesture and event.factor > 0:
		goal_distance = clampf(goal_distance / event.factor, 0.12, 10000)

func _zoom(steps: float) -> void:
	goal_distance = clampf(goal_distance * pow(0.86, steps), 0.12, 10000)

func _input(event: InputEvent) -> void:
	# GUI controls can consume releases after a viewport drag crosses a sidebar.
	if event is InputEventMouseButton and not event.pressed and event.button_index == drag_button:
		if get_viewport().gui_get_hovered_control() != null:
			dragging = false
			drag_button = MOUSE_BUTTON_NONE
