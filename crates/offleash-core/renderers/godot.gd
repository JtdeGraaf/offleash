# Makes a picture of a scene: --script godot.gd -- <scene> <picture>
extends SceneTree

const FRAMES_TO_SETTLE = 4


func _initialize():
	var asked = OS.get_cmdline_user_args()
	var resource = load(asked[0])
	if resource == null:
		quit(1)
		return
	var scene = resource.instantiate()
	var view = SubViewport.new()
	view.size = Vector2i(
		ProjectSettings.get_setting("display/window/size/viewport_width"),
		ProjectSettings.get_setting("display/window/size/viewport_height")
	)
	view.transparent_bg = true
	view.render_target_update_mode = SubViewport.UPDATE_ALWAYS
	root.add_child(view)
	view.add_child(scene)
	var is_main = is_main_scene(resource)
	# A part of a game is often drawn around the zero point.
	var is_loose = scene is Node2D and not is_main and view.get_camera_2d() == null
	if is_loose:
		view.canvas_transform.origin = view.size / 2.0
	for frame in FRAMES_TO_SETTLE:
		await process_frame
	var is_small = scene is Control and (scene.size.x < view.size.x or scene.size.y < view.size.y)
	var is_part = is_loose or (is_small and not is_main)
	if not is_part:
		# Then where things are on the screen matters too.
		view.transparent_bg = false
		await process_frame
	await RenderingServer.frame_post_draw
	var picture = view.get_texture().get_image()
	if is_part:
		picture = without_empty_edges(picture)
	picture.save_png(asked[1])
	quit()


func is_main_scene(resource):
	var main = ProjectSettings.get_setting("application/run/main_scene", "")
	if main == "":
		return false
	# It can be written as an id.
	var main_scene = load(main)
	return main_scene != null and main_scene.resource_path == resource.resource_path


func without_empty_edges(picture):
	var used = picture.get_used_rect()
	return picture.get_region(used) if used.has_area() else picture
