---
name: Offleash
description: A calm dark review tool that feels at home next to IntelliJ and Rider
---

<!-- SEED: established with Jan before implementation; re-run /impeccable document once there are screens to capture the actual components. -->

# Design System: Offleash

## Overview

The standard dark code review tool, done very well. It should feel at home next to IntelliJ and Rider's New UI, and
their level of finish is the bar. No special look or gimmick: Jan saw several and chose this one. The code is the most
important thing on screen; everything around it stays quiet.

The chosen sketch is [docs/design/review-view.html](docs/design/review-view.html). Its content is made up. The theme
file has the exact values.

## Colors

All values live in `crates/offleash-window/assets/themes/offleash-dark.json`, never here and never in code.

- **Neutral greys** for everything around the code: the darkest for code, one step lighter for the tab bar and side
  panel, two steps lighter for the selected row.
- **Soft blue** for links, focus and the main button. Nothing decorative is blue.
- **Green and red** only for added and removed code, and for success and failure.

Added and removed lines also differ in shape (a solid and a dashed edge), so colour is never the only signal. Text has
at least 4.5:1 contrast, also on added and removed lines.

## Typography

One of the system's own fonts for the interface and one monospace font for code, line numbers and nothing else. Weight and
grey level make the hierarchy; sizes stay close together.

## Layout

A tab for each open review on top, groups on the left, code on the right. Compact rows. In a narrow window beside a
terminal, the list goes above the code instead of squeezing it.

## Elevation & Depth

Flat. Grey steps and one-pixel borders separate areas. Only things that float, like menus and tooltips, have a shadow.

## Shapes

Small rounded corners on rows, buttons and comments. Panels and code lines have square edges.

## Do's and Don'ts

- **Do** use GPUI Kit's own components and theme names before drawing something new.
- **Do** design every state: hover, focus, selected, empty, loading and error.
- **Do** make everything reachable by keyboard.
- **Don't** write a colour, font, size of text or corner radius in Rust. Add it to the theme file.
- **Don't** use motion except to show that something changed.
