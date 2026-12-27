(class_declaration name: (identifier) @type.name) @type
(interface_declaration name: (identifier) @type.name) @type
(enum_declaration name: (identifier) @type.name) @type
(record_declaration name: (identifier) @type.name) @type

(method_declaration name: (identifier) @method.name) @method
(constructor_declaration name: (identifier) @method.name) @method
(compact_constructor_declaration name: (identifier) @method.name) @method

(method_invocation !object name: (identifier) @call.name)
(method_invocation object: (_) @call.receiver name: (identifier) @call.name)
(method_reference . (_) @call.receiver (identifier) @call.name .)

(object_creation_expression type: (type_identifier) @call.name) @call.new
(object_creation_expression type: (generic_type (type_identifier) @call.name)) @call.new
(object_creation_expression type: (scoped_type_identifier (type_identifier) @call.name .)) @call.new

(field_declaration
  type: (_) @variable.type
  declarator: (variable_declarator name: (identifier) @variable.name))
((local_variable_declaration
  type: (_) @variable.type
  declarator: (variable_declarator name: (identifier) @variable.name))
  (#not-eq? @variable.type "var"))
(local_variable_declaration
  declarator: (variable_declarator
    name: (identifier) @variable.name
    value: (object_creation_expression type: (_) @variable.type)))
(formal_parameter type: (_) @variable.type name: (identifier) @variable.name)
((enhanced_for_statement type: (_) @variable.type name: (identifier) @variable.name)
  (#not-eq? @variable.type "var"))

; An imported name stands for its own type, so a call on `List` doesn't lead into this repository.
(import_declaration
  (scoped_identifier name: (identifier) @variable.name @variable.type))

(class_declaration name: (identifier) @child.name (superclass (_) @child.parent))
(class_declaration name: (identifier) @child.name (super_interfaces (type_list (_) @child.parent)))
(record_declaration name: (identifier) @child.name (super_interfaces (type_list (_) @child.parent)))
(enum_declaration name: (identifier) @child.name (super_interfaces (type_list (_) @child.parent)))
(interface_declaration
  name: (identifier) @child.name
  (extends_interfaces (type_list (_) @child.parent)))

(type_identifier) @mention
(method_invocation object: (identifier) @mention)
(field_access object: (identifier) @mention)
(method_reference . (identifier) @mention)
