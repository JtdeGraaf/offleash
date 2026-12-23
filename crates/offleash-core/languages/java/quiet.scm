; Reading these tells nothing about what the code does.
(line_comment) @quiet
(block_comment) @quiet
(import_declaration) @quiet
; An annotation on a package counts for all code in it.
((package_declaration) @quiet
  (#not-match? @quiet "^@"))
