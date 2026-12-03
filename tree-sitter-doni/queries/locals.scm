; Scopes
(constructor_block) @local.scope
(meta_block) @local.scope
(realtime_block) @local.scope
(for_loop) @local.scope

; Definitions
(variable_declaration
  name: (identifier) @local.definition)

(for_binding
  name: (identifier) @local.definition)

; References
(identifier) @local.reference
