# Makes a picture of a scene: --script godot.gd -- <scene> <picture> <width> <height>
extends SceneTree

const FRAMES_TO_SETTLE = 4


func _initialize():
	var asked = OS.get_cmdline_user_args()
	var resource = load(asked[0])
	if resource == null:
		quit(1)
		return
	var scene = resource.instantiate()
	remove_scripts(scene)
	var view = SubViewport.new()
	view.size = Vector2i(int(asked[2]), int(asked[3]))
	view.render_target_update_mode = SubViewport.UPDATE_ALWAYS
	root.add_child(view)
	view.add_child(scene)
	for frame in FRAMES_TO_SETTLE:
		await process_frame
	await RenderingServer.frame_post_draw
	view.get_texture().get_image().save_png(asked[1])
	quit()


# Those inside a scene file are still there after the files with scripts are left out.
func remove_scripts(node):
	node.set_script(null)
	for child in node.get_children(true):
		remove_scripts(child)
