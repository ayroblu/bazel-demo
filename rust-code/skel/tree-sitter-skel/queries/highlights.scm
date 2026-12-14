(identifier) @variable

(type_identifier) @constructor

(comment) @comment @spell

(string) @string

[
  (integer)
  (duration)
] @number

(boolean) @boolean

(wildcard) @character.special

(type_declaration
  name: (type_identifier) @type.definition)

(field_declaration
  type: (type_identifier) @type)

(record_body
  (type_identifier) @type)

(variant_fields
  (type_identifier) @type)

(parameter
  type: (type_identifier) @type)

(function_declaration
  result: (type_identifier) @type)

(let_statement
  type: (type_identifier) @type)

(record_expression
  type: (type_identifier) @type)

(optional_type
  (type_identifier) @type)

(list_type
  (type_identifier) @type)

(map_type
  (type_identifier) @type)

(tuple_type
  (type_identifier) @type)

((type_identifier) @type.builtin
  (#any-of? @type.builtin "Bool" "Int" "Str" "Time" "Duration"))

((type_identifier) @constant.builtin
  (#eq? @constant.builtin "None"))

(error_declaration
  (type_identifier) @constant)

(error_list
  (type_identifier) @constant)

(fail_statement
  error: (type_identifier) @constant)

(catch_arm
  error: (type_identifier) @constant)

(component_declaration
  name: (type_identifier) @module)

(atomic_statement
  store: (type_identifier) @module)

(call_expression
  component: (type_identifier) @module)

(function_declaration
  name: [
    (identifier)
    (type_identifier)
  ] @function)

(call_expression
  function: (identifier) @function.call)

(call_expression
  component: (type_identifier)
  function: (identifier) @function.method.call)

(parameter
  name: (identifier) @variable.parameter)

(component_declaration
  key: (identifier) @variable.parameter)

(component_declaration
  key_type: (type_identifier) @type)

(state_declaration
  name: (identifier) @variable.member)

(state_declaration
  type: (type_identifier) @type)

(field_declaration
  name: (identifier) @variable.member)

(field_initializer
  name: (identifier) @variable.member)

(field_expression
  field: (identifier) @variable.member)

(const_declaration
  name: (identifier) @constant)

(import_declaration
  path: (string) @string.special.path)

(reference
  "@" @attribute
  target: (string) @string.special.path)

[
  "type"
  "actor"
  "store"
  "client"
  "service"
] @keyword.type

[
  "error"
  "const"
  "transitions"
  "let"
  "where"
  "in"
  "atomic"
  "note"
  "per"
  "every"
  "wait"
  "guard"
] @keyword

(component_declaration
  guard: (identifier) @function.call)

"spawn" @keyword.coroutine

"loop" @keyword.repeat

"import" @keyword.import

"fn" @keyword.function

[
  "entry"
  "mut"
  "var"
  "saved"
  "open"
] @keyword.modifier

[
  "if"
  "else"
  "match"
] @keyword.conditional

"for" @keyword.repeat

"return" @keyword.return

[
  "fail"
  "catch"
] @keyword.exception

[
  "->"
  "=>"
  "="
  "=="
  "!="
  "<="
  ">="
  "<"
  ">"
  "+"
  "-"
  "&&"
  "||"
  "!"
  "|"
  "?"
] @operator

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ":"
  "."
  ";"
] @punctuation.delimiter
