; Identifiers (fallback, overridden by more specific captures below)
(identifier) @variable

; Keywords
[
  "constructor"
  "meta"
  "realtime"
] @keyword

"use" @keyword.import
"return" @keyword.return
"for" @keyword.repeat

[
  "const"
  "auto"
] @keyword.modifier

; Built-in types
[
  "sound"
  "skit"
] @type.builtin

(type_name (identifier) @type)

(generic_type
  name: (identifier) @type
  type_param: (identifier) @type)

(block_signature
  return_type: _ @type)

; Metadata
(metadata_line "->" @punctuation.special)
(metadata_text) @string.special

; Modules
(use_path (identifier) @module)

; Declarations
(variable_declaration
  name: (identifier) @variable)

(for_binding
  name: (identifier) @variable)

; Print statements
(print_statement
  keyword: _ @function.builtin)

(endl) @constant.builtin

; Calls
(function_call
  function: (identifier) @function.call)

((function_call
  function: (identifier) @function.builtin)
  (#any-of? @function.builtin "load" "play"))

(namespaced_call
  namespace: (identifier) @module)

((namespaced_call
  namespace: (identifier) @function.builtin)
  (#eq? @function.builtin "load"))

(namespaced_call
  function: (identifier) @function.call)

(method_call
  method: (identifier) @function.method.call)

(member_access
  member: (identifier) @property)

; Literals
(string_literal) @string
(integer_literal) @number
(float_literal) @number.float

; Operators
[
  "="
  "<<"
  "??"
  "&"
] @operator

(block_signature "->" @operator)

; Punctuation
[
  "::"
  ":"
  "."
  ","
  ";"
] @punctuation.delimiter

(generic_type
  [
    "<"
    ">"
  ] @punctuation.bracket)

[
  "("
  ")"
  "{"
  "}"
] @punctuation.bracket

; Comments
(comment) @comment @spell
