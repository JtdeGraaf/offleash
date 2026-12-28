# Lets Offleash use a game step by step. It is an autoload, so the game itself stays as it is.
# What is said over the line is in `live_programs.rs`.
extends Node

# In milliseconds.
const LONGEST_CONNECT = 5000
const PICTURE_QUALITY = 0.85
const FAR = 10000.0
const BUTTONS = {"left": MOUSE_BUTTON_LEFT, "right": MOUSE_BUTTON_RIGHT, "middle": MOUSE_BUTTON_MIDDLE}

var line = StreamPeerTCP.new()
var point_at = null
var last_spot = Vector2.ZERO


func _enter_tree():
	# Both versions get the same luck.
	seed(1)


func _ready():
	process_mode = Node.PROCESS_MODE_ALWAYS
	line.connect_to_host("127.0.0.1", int(OS.get_environment("OFFLEASH_PORT")))
	var until = Time.get_ticks_msec() + LONGEST_CONNECT
	while line.get_status() == StreamPeerTCP.STATUS_CONNECTING and Time.get_ticks_msec() < until:
		line.poll()
		OS.delay_msec(1)
	if line.get_status() != StreamPeerTCP.STATUS_CONNECTED:
		push_error("Offleash does not answer")
		get_tree().quit(1)
		return
	line.set_no_delay(true)
	line.put_data(OS.get_environment("OFFLEASH_SECRET").to_ascii_buffer())
	RenderingServer.frame_post_draw.connect(show_moment)
	get_tree().process_frame.connect(take_step)


# Waits here, so the game stands still until the next step.
func take_step():
	var length = line.get_u32()
	if line.get_status() != StreamPeerTCP.STATUS_CONNECTED:
		get_tree().quit()
		return
	var step = JSON.parse_string(line.get_utf8_string(length))
	point_at = step.pointAt
	for input in step.inputs:
		do_input(input)
	if point_at != null:
		move_to(in_window(point_at))
	# So what is under the mouse is known in this step already.
	Input.flush_buffered_events()


func do_input(input):
	match input.kind:
		"move":
			move_to(in_window(input.to))
		"button":
			move_to(in_window(input.at))
			press_button(BUTTONS[input.button], input.isDown)
		"scroll":
			move_to(in_window(input.at))
			for one in [[input.down, MOUSE_BUTTON_WHEEL_DOWN, MOUSE_BUTTON_WHEEL_UP], [input.right, MOUSE_BUTTON_WHEEL_RIGHT, MOUSE_BUTTON_WHEEL_LEFT]]:
				if one[0] != 0:
					press_button(one[1] if one[0] > 0 else one[2], true)
					press_button(one[1] if one[0] > 0 else one[2], false)
		"key":
			var key = InputEventKey.new()
			key.keycode = OS.find_keycode_from_string(input.name)
			key.physical_keycode = key.keycode
			key.echo = input.isDown and Input.is_key_pressed(key.keycode)
			key.shift_pressed = Input.is_key_pressed(KEY_SHIFT)
			key.ctrl_pressed = Input.is_key_pressed(KEY_CTRL)
			key.alt_pressed = Input.is_key_pressed(KEY_ALT)
			key.unicode = input.text.unicode_at(0) if input.text else 0
			key.pressed = input.isDown
			Input.parse_input_event(key)


func move_to(spot):
	var move = InputEventMouseMotion.new()
	move.position = spot
	move.global_position = spot
	move.relative = spot - last_spot
	last_spot = spot
	Input.parse_input_event(move)


func press_button(button, is_down):
	var press = InputEventMouseButton.new()
	press.position = last_spot
	press.global_position = last_spot
	press.button_index = button
	press.pressed = is_down
	Input.parse_input_event(press)


# A game can draw smaller or larger than its window.
func in_window(place):
	var root = get_tree().root
	return Vector2(place.x, place.y) * Vector2(root.size) / root.get_texture().get_size()


func in_view(place):
	var root = get_tree().root
	return Vector2(place.x, place.y) * root.get_visible_rect().size / root.get_texture().get_size()


func show_moment():
	var found = null if point_at == null else find_under(in_view(point_at))
	say(JSON.stringify({"pointedAt": found}).to_utf8_buffer())
	say(get_tree().root.get_texture().get_image().save_jpg_to_buffer(PICTURE_QUALITY))


func say(message):
	line.put_u32(message.size())
	line.put_data(message)


# The name in the scene. A menu is in front of the world behind it.
func find_under(spot):
	var root = get_tree().root
	var control = root.gui_get_hovered_control()
	if control:
		return name_of(control)
	var sprite = find_sprite(get_tree().current_scene, spot)
	if sprite:
		return name_of(sprite)
	var camera = root.get_camera_3d()
	if camera == null:
		return null
	var from = camera.project_ray_origin(spot)
	var to = from + camera.project_ray_normal(spot) * FAR
	var closest = null
	var least = INF
	for id in RenderingServer.instances_cull_ray(from, to, camera.get_world_3d().scenario):
		var node = instance_from_id(id)
		var distance = from.distance_to(node.global_transform * node.get_aabb().get_center())
		if distance < least:
			least = distance
			closest = node
	return name_of(closest) if closest else null


# The last one is drawn over the others.
func find_sprite(node, spot):
	if node is CanvasItem and not node.visible:
		return null
	var children = node.get_children()
	children.reverse()
	for child in children:
		var found = find_sprite(child, spot)
		if found:
			return found
	if not (node is Node2D and node.has_method("get_rect")):
		return null
	var inside = node.get_global_transform_with_canvas().affine_inverse() * spot
	return node if node.get_rect().has_point(inside) else null


func name_of(node):
	return str(get_tree().current_scene.get_path_to(node))
