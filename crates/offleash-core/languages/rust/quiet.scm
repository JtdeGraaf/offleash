; Reading these tells nothing about what the code does.
(line_comment) @quiet
(block_comment) @quiet
; What is public can be used from outside.
((use_declaration) @quiet
  (#not-match? @quiet "^pub"))
(mod_item !body) @quiet
