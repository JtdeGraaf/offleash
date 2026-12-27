"""Makes a picture of a 3D file: blender.py -- <file> <picture> <width> <height>"""

import sys

import bpy
from mathutils import Vector

IMPORTERS = {
    "glb": lambda file: bpy.ops.import_scene.gltf(filepath=file),
    "gltf": lambda file: bpy.ops.import_scene.gltf(filepath=file),
    "fbx": lambda file: bpy.ops.import_scene.fbx(filepath=file),
    "obj": lambda file: bpy.ops.wm.obj_import(filepath=file),
    "stl": lambda file: bpy.ops.wm.stl_import(filepath=file),
    "ply": lambda file: bpy.ops.wm.ply_import(filepath=file),
}
FROM_ABOVE = Vector((-1, 1.6, -1))


def open_file(file):
    ending = file.rsplit(".", 1)[-1].lower()
    if ending == "blend":
        bpy.ops.wm.open_mainfile(filepath=file, load_ui=False, use_scripts=False)
        return
    bpy.ops.wm.read_factory_settings(use_empty=True)
    IMPORTERS[ending](file)


def look_at_everything(scene):
    camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    scene.collection.objects.link(camera)
    camera.rotation_euler = FROM_ABOVE.to_track_quat("-Z", "Y").to_euler()
    scene.camera = camera
    for thing in scene.objects:
        thing.select_set(thing.type in {"MESH", "CURVE", "SURFACE", "META", "FONT"})
    if not bpy.context.selected_objects:
        sys.exit("there is nothing to see in this file")
    bpy.context.view_layer.update()
    bpy.ops.view3d.camera_to_view_selected()


file, picture, width, height = sys.argv[sys.argv.index("--") + 1 :]
open_file(file)
scene = bpy.context.scene
if scene.camera is None:
    look_at_everything(scene)
scene.render.engine = "BLENDER_WORKBENCH"
scene.display.shading.color_type = "MATERIAL"
scene.render.resolution_x = int(width)
scene.render.resolution_y = int(height)
scene.render.resolution_percentage = 100
scene.render.image_settings.file_format = "PNG"
scene.render.filepath = picture
bpy.ops.render.render(write_still=True)
