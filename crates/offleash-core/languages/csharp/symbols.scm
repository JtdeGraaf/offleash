(class_declaration name: (identifier) @type.name) @type
(interface_declaration name: (identifier) @type.name) @type
(struct_declaration name: (identifier) @type.name) @type
(record_declaration name: (identifier) @type.name) @type
(enum_declaration name: (identifier) @type.name) @type

(method_declaration name: (identifier) @method.name) @method
(constructor_declaration name: (identifier) @method.name) @method
(local_function_statement name: (identifier) @method.name) @method

(invocation_expression function: (identifier) @call.name)
(invocation_expression function: (generic_name (identifier) @call.name))
(invocation_expression
  function: (member_access_expression
    expression: (_) @call.receiver
    name: [(identifier) @call.name (generic_name (identifier) @call.name)]))
(invocation_expression
  function: (member_binding_expression
    name: [(identifier) @call.name (generic_name (identifier) @call.name)]) @call.receiver)

(object_creation_expression type: (identifier) @call.name)
(object_creation_expression type: (generic_name (identifier) @call.name))
