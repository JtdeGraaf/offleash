# What Offleash could show next

Ideas for things to look at besides code, before and now. Nothing here is decided. Tried on 2026-12-28 on one Windows PC
with an ordinary graphics card, with small made-up projects; the numbers come from that.

"Fits" says how much is there already. **Small**: a new entry in the settings or one reader in `previews/`. **Medium**: a
part of its own on what exists. **Large**: something Offleash can't do yet.

## First: one way to use any running program

Web pages can be used in both versions at once. Games, 3D models and desktop programs need the same four things: a picture
again and again, the mouse and keys passed on, what is under the mouse, and a log. Build that once, apart from the browser.
Then each kind of program only adds how it starts and a short script.

## Godot: play both versions

A small script goes into the copy of the game, and the game itself stays as it is. Tried with Godot 4.6.2 and GDScript:

| Question | Result |
| --- | --- |
| Do two games run fast enough? | Yes, about 60 pictures a second or more each, at 1280x720 |
| Do clicks, typing and held keys arrive in both? | Yes |
| Can it tell what is under the mouse? | Yes, a button or a 3D object by its name in the scene, so a comment can be about it |
| Do both show the same moment? | Yes, when both take the same steps and start with the same seed. Only a blinking cursor differed |
| Does it get in the way? | Not on a hidden desktop. A normal start takes the keyboard from the user |

Not tried: a C# game, Linux, a gamepad, and games that make their own seed. Those will differ in what is random.

## 3D models: turn both at once

- **With Blender kept open:** a picture of 245,000 triangles takes 16 ms, so turning is smooth. Reads every kind of file
  that Offleash shows now.
- **With a viewer in the browser:** 12 ms for the same model without the graphics card. Needs no Blender for `.glb`, `.gltf`,
  `.obj` and `.stl`, but a library to draw them has to be added.
- For both: turn, zoom, only lines, and a list of what changed, such as triangles, materials, size and names.

## Desktop programs

On Windows a program can run on a hidden desktop while Offleash takes its picture and passes on clicks. Tried with Offleash
itself: 14 ms for a picture, and the menu opened after a click. Each version needs its own data folder, or both write to the
same files. Not tried: typing, dragging, and programs that read the mouse directly. Linux needs another way.

## Backend and data

| Idea | What the reviewer sees | Fits |
| --- | --- | --- |
| API description | New, changed and removed addresses and fields from an OpenAPI file, with what breaks callers on top | Small |
| Same request to both versions | Two answers next to each other: status, fields, time. Offleash already starts two versions of a server | Medium |
| Saved requests | Runs the `.http` files of a repository on both, and shows only the answers that differ | Medium |
| GraphQL and Protobuf | The same as the API description, for `.graphql` and `.proto` | Small |
| Database | Tables and columns before and after the migrations, as a list of what changed | Medium |
| Query plans | How the database runs a changed query, before and now | Large |
| Messages | The fields of events on a queue, from AsyncAPI or Avro files | Small |

Both versions use the same database. So only requests that read are sent without a question, and a test database comes first
for all others.

## Other files and screens

| Idea | What the reviewer sees | Fits |
| --- | --- | --- |
| Storybook | Every changed component in both versions, without looking for its page | Medium |
| Mail templates | The mail as it arrives, wide and on a phone | Small |
| PDF and Office files | The pages that changed, next to each other | Small |
| Diagrams | Mermaid, PlantUML and draw.io as a drawing | Small |
| Notebooks | Code and results of a `.ipynb`, without the noise around them | Small |
| Tables | Changed cells of a `.csv` or `.xlsx` | Small |
| Translations | All languages of a text in one row, with what is missing | Small |
| Terminal programs | What the same command prints in both versions | Medium |
| Phone apps | An Android emulator for each version | Large |
| Infrastructure | What a Terraform or Kubernetes change does, from a saved plan | Medium |
| Speed | Start time, memory and size of the build, before and now | Medium |
| Unity and Unreal | A picture of a scene. Slow to start and needs a licence on the PC | Large |

## Order to build

1. The shared part for running programs, with Godot on it. The hidden desktop also helps the Godot pictures of today.
2. 3D models with Blender kept open. A viewer in the browser when someone without Blender needs it.
3. The API description, then the same request to both versions.
4. Desktop programs, on Windows first.
