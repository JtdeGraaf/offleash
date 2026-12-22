(class_declaration name: (type_identifier) @type.name) @type
(abstract_class_declaration name: (type_identifier) @type.name) @type
(interface_declaration name: (type_identifier) @type.name) @type

(function_declaration name: (identifier) @method.name) @method
(generator_function_declaration name: (identifier) @method.name) @method
(method_definition name: (property_identifier) @method.name) @method
(public_field_definition
  name: (property_identifier) @method.name
  value: [(arrow_function) (function_expression)]) @method
(variable_declarator
  name: (identifier) @method.name
  value: [(arrow_function) (function_expression)]) @method

(call_expression function: (identifier) @call.name)
(call_expression
  function: (member_expression
    object: (_) @call.receiver
    property: (property_identifier) @call.name))
(new_expression constructor: (identifier) @call.name)
