; Using a component in markup calls its function. Lowercase names are plain HTML tags.
((jsx_opening_element name: (identifier) @call.name) (#match? @call.name "^[A-Z]"))
((jsx_self_closing_element name: (identifier) @call.name) (#match? @call.name "^[A-Z]"))
