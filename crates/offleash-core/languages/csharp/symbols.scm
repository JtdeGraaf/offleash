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
  function: (conditional_access_expression
    condition: (_) @call.receiver
    (member_binding_expression
      name: [(identifier) @call.name (generic_name (identifier) @call.name)])))

(object_creation_expression type: (identifier) @call.name) @call.new
(object_creation_expression type: (generic_name (identifier) @call.name)) @call.new

(parameter type: (_) @variable.type name: (identifier) @variable.name)
(property_declaration type: (_) @variable.type name: (identifier) @variable.name)
((variable_declaration
  type: (_) @variable.type
  (variable_declarator name: (identifier) @variable.name))
  (#not-eq? @variable.type "var"))
(variable_declaration
  (variable_declarator
    name: (identifier) @variable.name
    (object_creation_expression type: (_) @variable.type)))

(class_declaration
  name: (identifier) @child.name
  (base_list [(identifier) (generic_name) (qualified_name)] @child.parent))
(interface_declaration
  name: (identifier) @child.name
  (base_list [(identifier) (generic_name) (qualified_name)] @child.parent))
(struct_declaration
  name: (identifier) @child.name
  (base_list [(identifier) (generic_name) (qualified_name)] @child.parent))
(record_declaration
  name: (identifier) @child.name
  (base_list [(identifier) (generic_name) (qualified_name)] @child.parent))
(record_declaration
  name: (identifier) @child.name
  (base_list (primary_constructor_base_type type: (_) @child.parent)))

(_ type: (identifier) @mention)
(_ returns: (identifier) @mention)
(generic_name (identifier) @mention)
(type_argument_list (identifier) @mention)
(nullable_type (identifier) @mention)
(base_list (identifier) @mention)
(member_access_expression expression: (identifier) @mention)
