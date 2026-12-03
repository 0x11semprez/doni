; Keywords
[
  "use"
  "constructor"
  "meta"
  "realtime"
  "return"
  "for"
  "const"
  "auto"
] @keyword

; Type keywords
[
  "sound"
  "skit"
] @type.builtin

; Built-in functions / IO
[
  "cout"
  "init"
  "music"
  "endl"
  "play"
  "load"
  "set"
  "mut"
  "actual"
  "static"
] @function.builtin

; Metadata
(metadata_line "->" @punctuation.special)
(metadata_text) @string.special

; Use declarations
(use_declaration "use" @keyword.import)
(use_path (identifier) @module)

; Blocks
(constructor_block "constructor" @keyword)
(meta_block "meta" @keyword)
(realtime_block "realtime" @keyword)

; Variable declarations
(variable_declaration
  (type_name) @type
  name: (identifier) @variable)

; Generic types
(generic_type
  name: (identifier) @type
  type_param: (identifier) @type)

; For loops
(for_loop "for" @keyword.repeat)
(for_binding
  name: (identifier) @variable)

; Function calls
(function_call
  function: (identifier) @function.call)

; Namespaced calls
(namespaced_call
  namespace: (identifier) @module
  function: (identifier) @function.call)

; Method calls
(method_call
  method: (identifier) @function.method.call)

; Member access
(member_access
  member: (identifier) @property)

; Error propagation
(error_propagation "??" @operator)

; Print statement
(print_statement "<<" @operator)
(print_statement "endl" @constant.builtin)

; Literals
(string_literal) @string
(integer_literal) @number
(float_literal) @number.float

; Operators and punctuation
"=" @operator
"::" @punctuation.delimiter
":" @punctuation.delimiter
"." @punctuation.delimiter
"," @punctuation.delimiter
";" @punctuation.delimiter
"&" @operator
"<" @punctuation.bracket
">" @punctuation.bracket
"(" @punctuation.bracket
")" @punctuation.bracket
"{" @punctuation.bracket
"}" @punctuation.bracket

; Comments
(comment) @comment
