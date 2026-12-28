# What Offleash could show next

Ideas for things to look at besides code, before and now. Nothing here is decided.
The work is in the epic [#130](https://github.com/JtdeGraaf/offleash/issues/130), and each part links to its issue. Tried on 2026-12-28 on one Windows PC
with an ordinary graphics card, with small made-up projects; the numbers come from that.

"Fits" says how much is there already. **Small**: a new entry in the settings or one reader in `previews/`. **Medium**: a
part of its own on what exists. **Large**: something Offleash can't do yet.

## First: one way to use any running program

Web pages can be used in both versions at once. Games, 3D models and desktop programs need the same four things: a picture
again and again, the mouse and keys passed on, what is under the mouse, and a log. Build that once, apart from the browser.
Then each kind of program only adds how it starts and a short script. Issue: [#132](https://github.com/JtdeGraaf/offleash/issues/132).

## Godot: play both versions

Built: "Try both versions" under the pictures of a scene. A small script goes into the copy of the game, and the game itself
stays as it is. Tried with Godot 4.6.2 and 4.7.2, with GDScript and C#:

| Question | Result |
| --- | --- |
| Do two games run fast enough? | Yes, about 60 pictures a second or more each, at 1280x720 |
| Do clicks, typing and held keys arrive in both? | Yes |
| Can it tell what is under the mouse? | Yes, a button or a 3D object by its name in the scene, so a comment can be about it |
| Do both show the same moment? | Yes, when both take the same steps and start with the same seed. Only a blinking cursor differed |
| Does it get in the way? | Not on a hidden desktop. A normal start takes the keyboard from the user |

Not tried: Linux, a gamepad, and games that hold on to the mouse. A game that makes its own seed, or uses the random numbers
of .NET, differs in what is random. Issues: [#133](https://github.com/JtdeGraaf/offleash/issues/133), and [#131](https://github.com/JtdeGraaf/offleash/issues/131) for the keyboard focus.
On Linux the window still opens as always: [#152](https://github.com/JtdeGraaf/offleash/issues/152).

## 3D models: turn both at once

- **With Blender kept open:** a picture of 245,000 triangles takes 16 ms, so turning is smooth. Reads every kind of file
  that Offleash shows now.
- **With a viewer in the browser:** 12 ms for the same model without the graphics card. Needs no Blender for `.glb`, `.gltf`,
  `.obj` and `.stl`, but a library to draw them has to be added.
- For both: turn, zoom, only lines, and a list of what changed, such as triangles, materials, size and names.

Issue: [#134](https://github.com/JtdeGraaf/offleash/issues/134).

## Desktop programs

On Windows a program can run on a hidden desktop while Offleash takes its picture and passes on clicks. Tried with Offleash
itself: 14 ms for a picture, and the menu opened after a click. Each version needs its own data folder, or both write to the
same files. Not tried: typing, dragging, and programs that read the mouse directly. Linux needs another way. Issue: [#138](https://github.com/JtdeGraaf/offleash/issues/138).

## Backend: only OpenAPI

Nothing for each language or framework. A backend that has an OpenAPI description gets all of this, whatever it is written in:

1. **What changed for callers.** New, changed and removed addresses and fields, with what breaks callers on top. The
   description is a file in the repository, or an address that the running server gives it on. Offleash can already start
   two versions of a server, so it can ask both. The file is small work ([#135](https://github.com/JtdeGraaf/offleash/issues/135)), the address medium ([#136](https://github.com/JtdeGraaf/offleash/issues/136)).
2. **The same request to both versions.** The description says what can be asked, so Offleash can make the form for it. The
   two answers are next to each other: status, fields and time. Medium work ([#137](https://github.com/JtdeGraaf/offleash/issues/137)).

Both versions use the same database, so only requests that read are sent without a question. A backend without a
description gets nothing extra; its code is reviewed as now.

## Other files and screens

| Idea | What the reviewer sees | Fits | Issue |
| --- | --- | --- | --- |
| Storybook | Every changed component in both versions, without looking for its page | Medium | [#139](https://github.com/JtdeGraaf/offleash/issues/139) |
| Mail templates | The mail as it arrives, wide and on a phone | Small | [#140](https://github.com/JtdeGraaf/offleash/issues/140) |
| PDF and Office files | The pages that changed, next to each other | Small | [#141](https://github.com/JtdeGraaf/offleash/issues/141) |
| Diagrams | Mermaid, PlantUML and draw.io as a drawing | Small | [#142](https://github.com/JtdeGraaf/offleash/issues/142) |
| Notebooks | Code and results of a `.ipynb`, without the noise around them | Small | [#143](https://github.com/JtdeGraaf/offleash/issues/143) |
| Tables | Changed cells of a `.csv` or `.xlsx` | Small | [#144](https://github.com/JtdeGraaf/offleash/issues/144) |
| Translations | All languages of a text in one row, with what is missing | Small | [#145](https://github.com/JtdeGraaf/offleash/issues/145) |
| Terminal programs | What the same command prints in both versions | Medium | [#146](https://github.com/JtdeGraaf/offleash/issues/146) |
| Phone apps | An Android emulator for each version | Large | [#147](https://github.com/JtdeGraaf/offleash/issues/147) |
| Infrastructure | What a Terraform or Kubernetes change does, from a saved plan | Medium | [#148](https://github.com/JtdeGraaf/offleash/issues/148) |
| Speed | Start time, memory and size of the build, before and now | Medium | [#149](https://github.com/JtdeGraaf/offleash/issues/149) |
| Unity and Unreal | A picture of a scene. Slow to start and needs a licence on the PC | Large | [#150](https://github.com/JtdeGraaf/offleash/issues/150) |

## Order to build

1. The shared part for running programs, with Godot on it. The hidden desktop also helps the Godot pictures of today.
2. 3D models with Blender kept open. A viewer in the browser when someone without Blender needs it.
3. OpenAPI: what changed for callers, then the same request to both versions.
4. Desktop programs, on Windows first.
