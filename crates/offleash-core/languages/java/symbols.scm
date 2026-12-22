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

(object_creation_expression type: (type_identifier) @call.name)
(object_creation_expression type: (generic_type (type_identifier) @call.name))
(object_creation_expression type: (scoped_type_identifier (type_identifier) @call.name .))
