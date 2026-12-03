/// <reference types="tree-sitter-cli/dsl" />
// Tree-sitter grammar for the Doni language.

module.exports = grammar({
  name: "doni",

  extras: ($) => [/\s/, $.comment],

  word: ($) => $.identifier,

  rules: {
    source_file: ($) =>
      seq(
        optional($.metadata_line),
        repeat(choice($.use_declaration, $.block)),
      ),

    // -> always be grateful.
    metadata_line: ($) => seq("->", $.metadata_text),

    metadata_text: (_$) => /[^\n]+/,

    // use std::audio
    use_declaration: ($) =>
      seq(
        "use",
        $.module_path,
        optional($.import_list),
        optional(";"),
      ),

    module_path: ($) =>
      seq($.identifier, repeat(seq("::", $.identifier))),

    import_list: ($) =>
      seq("{", commaSep1($.identifier), optional(","), "}"),

    // constructor { ... }, meta { ... }, realtime { ... }
    block: ($) =>
      seq(
        field("kind", $.block_keyword),
        "{",
        repeat($._statement),
        "}",
      ),

    block_keyword: (_$) =>
      choice("constructor", "meta", "realtime"),

    _statement: ($) =>
      choice(
        $.variable_declaration,
        $.for_loop,
        $.if_statement,
        $.print_statement,
        $.return_statement,
        $.expression_statement,
      ),

    variable_declaration: ($) =>
      seq(
        field("type", $.type_annotation),
        field("name", $.identifier),
        "=",
        field("value", $._expression),
        ";",
      ),

    type_annotation: ($) =>
      choice(
        "sound",
        "skit",
        $.generic_type,
      ),

    generic_type: ($) =>
      seq(
        field("name", $.type_identifier),
        "<",
        field("param", $.type_identifier),
        ">",
      ),

    type_identifier: (_$) => /[a-zA-Z_][a-zA-Z0-9_]*/,

    for_loop: ($) =>
      seq(
        "for",
        "(",
        $.for_binding,
        ":",
        field("iterable", $._expression),
        ")",
        "{",
        repeat($._statement),
        "}",
      ),

    for_binding: ($) =>
      seq(
        optional("const"),
        optional("auto"),
        optional("&"),
        field("name", $.identifier),
      ),

    if_statement: ($) =>
      seq(
        "if",
        "(",
        field("condition", $._expression),
        ")",
        "{",
        repeat($._statement),
        "}",
        optional(seq("else", "{", repeat($._statement), "}")),
      ),

    // cout << "text" << expr << endl;
    print_statement: ($) =>
      seq(
        choice("cout", "println"),
        repeat1(seq("<<", $._expression)),
        ";",
      ),

    return_statement: (_$) => seq("return", ";"),

    expression_statement: ($) => seq($._expression, ";"),

    // Expressions — ordered by precedence (lowest to highest)
    _expression: ($) =>
      choice(
        $.error_propagation,
        $.logical_or,
        $.logical_and,
        $.comparison,
        $.addition,
        $.multiplication,
        $.unary,
        $._primary,
      ),

    error_propagation: ($) =>
      seq($._expression, "??"),

    logical_or: ($) =>
      prec.left(1, seq($._expression, "||", $._expression)),

    logical_and: ($) =>
      prec.left(2, seq($._expression, "&&", $._expression)),

    comparison: ($) =>
      prec.left(3, seq(
        $._expression,
        field("operator", choice("==", "!=", "<", ">", "<=", ">=")),
        $._expression,
      )),

    addition: ($) =>
      prec.left(4, seq(
        $._expression,
        field("operator", choice("+", "-")),
        $._expression,
      )),

    multiplication: ($) =>
      prec.left(5, seq(
        $._expression,
        field("operator", choice("*", "/", "%")),
        $._expression,
      )),

    unary: ($) =>
      prec(6, seq(choice("-", "!"), $._expression)),

    _primary: ($) =>
      choice(
        $.member_expression,
        $.method_call,
        $.function_call,
        $.namespaced_call,
        $.parenthesized,
        $.string_literal,
        $.integer_literal,
        $.float_literal,
        $.identifier,
        "endl",
      ),

    member_expression: ($) =>
      prec.left(8, seq(
        field("object", $._primary),
        ".",
        field("property", $.identifier),
      )),

    method_call: ($) =>
      prec.left(8, seq(
        field("object", $._primary),
        ".",
        field("method", $.identifier),
        "(",
        optional($.argument_list),
        ")",
      )),

    function_call: ($) =>
      prec(7, seq(
        field("function", $.identifier),
        "(",
        optional($.argument_list),
        ")",
      )),

    // std::audio::load(...)
    namespaced_call: ($) =>
      prec(7, seq(
        field("namespace", $.module_path),
        "::",
        field("function", $.identifier),
        "(",
        optional($.argument_list),
        ")",
      )),

    argument_list: ($) => commaSep1($._expression),

    parenthesized: ($) => seq("(", $._expression, ")"),

    string_literal: (_$) =>
      seq('"', /[^"\\]*(?:\\.[^"\\]*)*/, '"'),

    integer_literal: (_$) => /[0-9]+/,

    float_literal: (_$) => /[0-9]+\.[0-9]+/,

    identifier: (_$) => /[a-zA-Z_][a-zA-Z0-9_]*/,

    comment: (_$) => token(seq("//", /[^\n]*/)),
  },
});

function commaSep1(rule) {
  return seq(rule, repeat(seq(",", rule)));
}
