/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

// Mirrors the hand-written parser in src/parser/parse.rs.
// Semicolons are optional, like in the real parser.

module.exports = grammar({
  name: "doni",

  extras: ($) => [/\s/, $.comment],

  word: ($) => $.identifier,

  conflicts: ($) => [[$.type_name, $._expression]],

  rules: {
    source_file: ($) =>
      seq(
        optional($.metadata_line),
        repeat(
          choice(
            $.use_declaration,
            $.constructor_block,
            $.meta_block,
            $.realtime_block,
          ),
        ),
      ),

    // -> always be grateful.
    metadata_line: ($) => seq("->", $.metadata_text),

    metadata_text: (_$) => /[^\n]+/,

    // use std::audio
    use_declaration: ($) => seq("use", $.use_path, optional(";")),

    use_path: ($) => seq($.identifier, repeat(seq("::", $.identifier))),

    // constructor { ... }   constructor() -> init { ... }
    constructor_block: ($) =>
      seq("constructor", optional($.block_signature), $.block_body),

    meta_block: ($) => seq("meta", optional($.block_signature), $.block_body),

    realtime_block: ($) =>
      seq("realtime", optional($.block_signature), $.block_body),

    block_signature: ($) =>
      seq(
        "(",
        ")",
        optional(
          seq(
            "->",
            field("return_type", choice("init", "music", "meta", $.identifier)),
          ),
        ),
      ),

    block_body: ($) => seq("{", repeat($._statement), "}"),

    _statement: ($) =>
      choice(
        $.variable_declaration,
        $.for_loop,
        $.print_statement,
        $.return_statement,
        $.expression_statement,
      ),

    // sound kick = load("kick.wav")
    // vector<double> samples = kick.arraySamples()
    variable_declaration: ($) =>
      seq(
        $.type_name,
        field("name", $.identifier),
        "=",
        field("value", $._expression),
        optional(";"),
      ),

    type_name: ($) => choice("sound", "skit", $.generic_type, $.identifier),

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
        field("iterable", $._expression),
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

    // println << "BPM: " << bpm << endl
    print_statement: ($) =>
      seq(
        field("keyword", choice("println", "print", "cout", "init", "music")),
        repeat1(seq("<<", choice($._expression, $.endl))),
        optional(";"),
      ),

    endl: (_$) => "endl",

    return_statement: (_$) => seq("return", optional(";")),

    expression_statement: ($) => seq($._expression, optional(";")),

    _expression: ($) =>
      choice(
        $.error_propagation,
        $.method_call,
        $.member_access,
        $.function_call,
        $.namespaced_call,
        $.string_literal,
        $.float_literal,
        $.integer_literal,
        $.identifier,
      ),

    // expr??
    error_propagation: ($) => prec.left(4, seq($._expression, "??")),

    // obj.method(args)
    method_call: ($) =>
      prec.left(
        4,
        seq(
          field("object", $._expression),
          ".",
          field("method", $.identifier),
          $.argument_list,
        ),
      ),

    // obj.member   tuple.0
    member_access: ($) =>
      prec.left(
        3,
        seq(
          field("object", $._expression),
          ".",
          field("member", choice($.identifier, $.integer_literal)),
        ),
      ),

    // load("kick.wav")
    function_call: ($) =>
      prec(5, seq(field("function", $.identifier), $.argument_list)),

    // load::("kick.wav")   load::"kick.wav"   std::sin(x)
    namespaced_call: ($) =>
      prec(
        5,
        seq(
          field("namespace", $.identifier),
          "::",
          choice(
            seq(field("function", $.identifier), $.argument_list),
            $.argument_list,
            $.string_literal,
          ),
        ),
      ),

    argument_list: ($) =>
      seq("(", optional(seq($._expression, repeat(seq(",", $._expression)), optional(","))), ")"),

    string_literal: (_$) => /"[^"]*"/,
    integer_literal: (_$) => /\d+/,
    float_literal: (_$) => /\d+\.\d+/,

    identifier: (_$) => /[a-zA-Z_]\w*/,

    comment: (_$) => token(seq("//", /.*/)),
  },
});
