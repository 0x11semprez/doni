/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

module.exports = grammar({
  name: "doni",

  extras: ($) => [/\s/, $.comment],

  word: ($) => $.identifier,

  rules: {
    source_file: ($) =>
      seq(
        optional($.metadata_line),
        repeat($.use_declaration),
        repeat(
          choice(
            $.constructor_block,
            $.meta_block,
            $.realtime_block,
          ),
        ),
      ),

    // -> always be grateful.
    metadata_line: ($) =>
      seq("->", $.metadata_text),

    metadata_text: (_$) => /[^\n]+/,

    // use std::math;
    use_declaration: ($) =>
      seq(
        "use",
        $.use_path,
        ";",
      ),

    use_path: ($) =>
      seq(
        $.identifier,
        repeat(seq("::", $.identifier)),
      ),

    // constructor { ... }
    constructor_block: ($) =>
      seq("constructor", $.block_body),

    // meta { ... }
    meta_block: ($) =>
      seq("meta", $.block_body),

    // realtime { ... }
    realtime_block: ($) =>
      seq("realtime", $.block_body),

    block_body: ($) =>
      seq("{", repeat($._statement), "}"),

    _statement: ($) =>
      choice(
        $.variable_declaration,
        $.for_loop,
        $.print_statement,
        $.return_statement,
        $.expression_statement,
      ),

    // sound kick = load("kick.wav");
    variable_declaration: ($) =>
      seq(
        $.type_name,
        field("name", $.identifier),
        "=",
        $._expression,
        ";",
      ),

    type_name: ($) =>
      choice(
        "sound",
        "skit",
        $.generic_type,
      ),

    generic_type: ($) =>
      seq(
        field("name", $.identifier),
        "<",
        field("type_param", $.identifier),
        ">",
      ),

    // for (const auto& sample : samples) { ... }
    for_loop: ($) =>
      seq(
        "for",
        "(",
        $.for_binding,
        ":",
        $._expression,
        ")",
        $.block_body,
      ),

    for_binding: ($) =>
      seq(
        optional("const"),
        optional("auto"),
        optional("&"),
        field("name", $.identifier),
      ),

    // cout << "BPM: " << bpm << endl;
    print_statement: ($) =>
      seq(
        choice("cout", "init", "music"),
        repeat1(seq("<<", $._expression)),
        optional(seq("<<", "endl")),
        ";",
      ),

    return_statement: (_$) =>
      seq("return", ";"),

    expression_statement: ($) =>
      seq($._expression, ";"),

    _expression: ($) =>
      choice(
        $.error_propagation,
        $.method_call,
        $.member_access,
        $.function_call,
        $.namespaced_call,
        $.string_literal,
        $.integer_literal,
        $.float_literal,
        $.identifier,
      ),

    // expr??
    error_propagation: ($) =>
      prec.left(1, seq($._expression, "??")),

    // obj.method(args)
    method_call: ($) =>
      prec.left(2, seq(
        field("object", $._expression),
        ".",
        field("method", $.identifier),
        $.argument_list,
      )),

    // obj.member
    member_access: ($) =>
      prec.left(2, seq(
        field("object", $._expression),
        ".",
        field("member", $.identifier),
      )),

    // func(args)
    function_call: ($) =>
      prec(3, seq(
        field("function", $.identifier),
        $.argument_list,
      )),

    // std::func(args)
    namespaced_call: ($) =>
      prec(3, seq(
        field("namespace", $.identifier),
        "::",
        field("function", $.identifier),
        $.argument_list,
      )),

    argument_list: ($) =>
      seq("(", optional(seq($._expression, repeat(seq(",", $._expression)))), ")"),

    // Literals
    string_literal: (_$) => /"[^"]*"/,
    integer_literal: (_$) => /\d+/,
    float_literal: (_$) => /\d+\.\d+/,

    // Identifier
    identifier: (_$) => /[a-zA-Z_]\w*/,

    // Comments
    comment: (_$) => token(seq("//", /.*/)),
  },
});
