(impl_item type: (type_identifier) @type.name) @type @type.addition
(impl_item type: (generic_type type: (type_identifier) @type.name)) @type @type.addition
(trait_item name: (type_identifier) @type.name) @type

(function_item name: (identifier) @method.name) @method
(function_signature_item name: (identifier) @method.name) @method

(call_expression function: (identifier) @call.name)
(call_expression
  function: (field_expression value: (_) @call.receiver field: (field_identifier) @call.name))
(call_expression
  function: (scoped_identifier path: (_) @call.receiver name: (identifier) @call.name))
(call_expression
  function: (generic_function function: (identifier) @call.name))
(call_expression
  function: (generic_function
    function: (scoped_identifier path: (_) @call.receiver name: (identifier) @call.name)))
(call_expression
  function: (generic_function
    function: (field_expression value: (_) @call.receiver field: (field_identifier) @call.name)))

(struct_item name: (type_identifier) @type.name) @type
(enum_item name: (type_identifier) @type.name) @type

(parameter pattern: (identifier) @variable.name type: (_) @variable.type)
(field_declaration name: (field_identifier) @variable.name type: (_) @variable.type)
(let_declaration pattern: (identifier) @variable.name type: (_) @variable.type)
(let_declaration
  pattern: (identifier) @variable.name
  value: (call_expression function: (scoped_identifier path: (identifier) @variable.type)))

(impl_item trait: (_) @child.parent type: (type_identifier) @child.name)
(impl_item
  trait: (_) @child.parent
  type: (generic_type type: (type_identifier) @child.name))
(trait_item
  name: (type_identifier) @child.name
  bounds: (trait_bounds [(type_identifier) (generic_type) (scoped_type_identifier)] @child.parent))

(const_item name: (identifier) @constant.name)
(static_item name: (identifier) @constant.name)

(type_identifier) @mention
(scoped_identifier path: (identifier) @mention)
(scoped_type_identifier path: (identifier) @mention)
