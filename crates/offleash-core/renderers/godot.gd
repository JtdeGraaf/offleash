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
	# A part of a game is often drawn around the zero point.
	if scene is Node2D and view.get_camera_2d() == null:
		view.canvas_transform.origin = view.size / 2.0
	for frame in FRAMES_TO_SETTLE:
		await process_frame
	await RenderingServer.frame_post_draw
	without_empty_edges(view.get_texture().get_image()).save_png(asked[1])
	quit()


func without_empty_edges(picture):
	var used = picture.get_used_rect()
	return picture.get_region(used) if used.has_area() else picture
