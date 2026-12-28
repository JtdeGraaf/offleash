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
(pair
  key: (property_identifier) @method.name
  value: [(arrow_function) (function_expression)]) @method

(call_expression function: (identifier) @call.name)
(call_expression
  function: (member_expression
    object: (_) @call.receiver
    property: (property_identifier) @call.name))
(new_expression constructor: (identifier) @call.name) @call.new

(required_parameter
  pattern: (identifier) @variable.name
  type: (type_annotation (_) @variable.type))
(optional_parameter
  pattern: (identifier) @variable.name
  type: (type_annotation (_) @variable.type))
(variable_declarator
  name: (identifier) @variable.name
  type: (type_annotation (_) @variable.type))
(variable_declarator
  name: (identifier) @variable.name
  value: (new_expression constructor: (identifier) @variable.type))
(public_field_definition
  name: (property_identifier) @variable.name
  type: (type_annotation (_) @variable.type))

(class_declaration
  name: (type_identifier) @child.name
  (class_heritage (extends_clause value: (_) @child.parent)))
(class_declaration
  name: (type_identifier) @child.name
  (class_heritage (implements_clause (_) @child.parent)))
(abstract_class_declaration
  name: (type_identifier) @child.name
  (class_heritage (extends_clause value: (_) @child.parent)))
(abstract_class_declaration
  name: (type_identifier) @child.name
  (class_heritage (implements_clause (_) @child.parent)))
(interface_declaration
  name: (type_identifier) @child.name
  (extends_type_clause type: (_) @child.parent))

(type_alias_declaration name: (type_identifier) @type.name) @type
(enum_declaration name: (identifier) @type.name) @type
(export_statement
  (lexical_declaration (variable_declarator name: (identifier) @constant.name)))

(type_identifier) @mention
(class_heritage (extends_clause value: (identifier) @mention))
(member_expression object: (identifier) @mention)
(new_expression constructor: (identifier) @mention)
(binary_expression operator: "instanceof" right: (identifier) @mention)
