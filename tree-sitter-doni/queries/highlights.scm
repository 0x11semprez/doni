; Doni syntax highlighting queries for tree-sitter / nvim-treesitter.

; Keywords
(block_keyword) @keyword

"use" @keyword.import
"for" @keyword.repeat
"if" @keyword.conditional
"else" @keyword.conditional
"return" @keyword.return
"const" @keyword
"auto" @keyword
"mut" @keyword

; Block types as keywords
"constructor" @keyword
"meta" @keyword
"realtime" @keyword

; Type keywords in declarations
(type_annotation "sound" @type.builtin)
(type_annotation "skit" @type.builtin)

; Generic types
(generic_type
  name: (type_identifier) @type
  param: (type_identifier) @type)

; Metadata
"->" @punctuation.special
(metadata_text) @string.special

; Print keywords
"cout" @function.builtin
"println" @function.builtin
"endl" @constant.builtin

; Namespace path
(module_path (identifier) @module)

; Namespaced call
(namespaced_call
  function: (identifier) @function.call)

; Function calls
(function_call
  function: (identifier) @function.call)

; Method calls
(method_call
  method: (identifier) @function.method)

; Member access
(member_expression
  property: (identifier) @property)

; Variable declarations
(variable_declaration
  name: (identifier) @variable)

; For loop binding
(for_binding
  name: (identifier) @variable)

; Literals
(string_literal) @string
(integer_literal) @number
(float_literal) @number.float

; Operators
"=" @operator
"+" @operator
"-" @operator
"*" @operator
"/" @operator
"%" @operator
"==" @operator
"!=" @operator
"<" @operator
">" @operator
"<=" @operator
">=" @operator
"&&" @operator
"||" @operator
"!" @operator
"??" @operator
"<<" @operator
"::" @punctuation.delimiter

; Delimiters
"(" @punctuation.bracket
")" @punctuation.bracket
"{" @punctuation.bracket
"}" @punctuation.bracket

; Punctuation
";" @punctuation.delimiter
"," @punctuation.delimiter
"." @punctuation.delimiter
":" @punctuation.delimiter
"&" @operator

; Comments
(comment) @comment

; Fallback identifier
(identifier) @variable
