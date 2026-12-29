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
# By name, as Offleash calls them.
var held_keys = {}
var held_buttons = 0
# A step was done, and Offleash still waits for how it looks.
var owes_moment = false


func _enter_tree():
	# Both versions get the same luck.
	seed(1)


func _ready():
	process_mode = Node.PROCESS_MODE_ALWAYS
	# Else nothing is drawn while nothing changes.
	OS.low_processor_usage_mode = false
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
	if owes_moment:
		RenderingServer.force_draw()
	if owes_moment:
		show_moment()
	var length = line.get_u32()
	if line.get_status() != StreamPeerTCP.STATUS_CONNECTED:
		get_tree().quit()
		return
	var step = JSON.parse_string(line.get_utf8_string(length))
	owes_moment = true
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
			press_button(BUTTONS[input.button], input.isDown, input.clicks > 1)
		"scroll":
			move_to(in_window(input.at))
			for one in [[input.down, MOUSE_BUTTON_WHEEL_DOWN, MOUSE_BUTTON_WHEEL_UP], [input.right, MOUSE_BUTTON_WHEEL_RIGHT, MOUSE_BUTTON_WHEEL_LEFT]]:
				if one[0] != 0:
					press_button(one[1] if one[0] > 0 else one[2], true)
					press_button(one[1] if one[0] > 0 else one[2], false)
		"key":
			var key = InputEventKey.new()
			key.keycode = keycode_of(input.name)
			key.physical_keycode = key.keycode
			key.echo = input.isDown and held_keys.has(input.name)
			add_modifiers(key)
			key.unicode = input.text.unicode_at(0) if input.text else 0
			key.pressed = input.isDown
			if input.isDown:
				held_keys[input.name] = true
			else:
				held_keys.erase(input.name)
			Input.parse_input_event(key)


# Godot only knows letters, numbers and longer names by their name.
func keycode_of(name):
	return name.to_upper().unicode_at(0) if name.length() == 1 else OS.find_keycode_from_string(name)


func add_modifiers(event):
	event.shift_pressed = held_keys.has("shift")
	event.ctrl_pressed = held_keys.has("ctrl")
	event.alt_pressed = held_keys.has("alt")


func move_to(spot):
	var move = InputEventMouseMotion.new()
	move.position = spot
	move.global_position = spot
	move.relative = spot - last_spot
	move.button_mask = held_buttons
	add_modifiers(move)
	last_spot = spot
	Input.parse_input_event(move)


func press_button(button, is_down, is_double = false):
	var mask = 1 << (button - 1)
	held_buttons = held_buttons | mask if is_down else held_buttons & ~mask
	var press = InputEventMouseButton.new()
	press.position = last_spot
	press.global_position = last_spot
	press.button_index = button
	press.pressed = is_down
	press.double_click = is_down and is_double
	press.button_mask = held_buttons
	add_modifiers(press)
	Input.parse_input_event(press)


# A game can draw smaller or larger than its window, and with bars around it.
func in_window(place):
	return get_tree().root.get_final_transform() * in_view(place)


func in_view(place):
	var root = get_tree().root
	return Vector2(place.x, place.y) * root.get_visible_rect().size / root.get_texture().get_size()


func show_moment():
	# A game can draw more often.
	if not owes_moment:
		return
	owes_moment = false
	var found = null if point_at == null else find_under(in_view(point_at))
	say(JSON.stringify({"pointedAt": found}).to_utf8_buffer())
	say(get_tree().root.get_texture().get_image().save_jpg_to_buffer(PICTURE_QUALITY))


func say(message):
	line.put_u32(message.size())
	line.put_data(message)


# The name in the scene. A menu is in front of the world behind it.
func find_under(spot):
	var root = get_tree().root
	# Older ones can't tell.
	var control = root.gui_get_hovered_control() if root.has_method("gui_get_hovered_control") else null
	if control:
		return name_of(control)
	var sprite = find_sprite(top_of_scene(), spot)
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
	var path = str(top_of_scene().get_path_to(node))
	# A node that was made by code has a name that nobody knows.
	return "%s in %s" % [node.get_class(), node.get_parent().name] if str(node.name).begins_with("@") else path


# Some games change scenes in their own way.
func top_of_scene():
	var scene = get_tree().current_scene
	return scene if scene else get_tree().root
