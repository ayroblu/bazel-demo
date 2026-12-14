/// <reference types="tree-sitter-cli/dsl" />

const PREC = {
  or: 1,
  and: 2,
  compare: 3,
  add: 4,
  unary: 5,
  postfix: 6,
  call: 7,
};

const sep1 = (rule, separator) => seq(rule, repeat(seq(separator, rule)));
const list = (rule) => optional(seq(sep1(rule, ","), optional(",")));
const loose = (rule) => repeat(seq(rule, optional(",")));
const touching = (text) => token.immediate(prec(1, text));

module.exports = grammar({
  name: "skel",

  extras: ($) => [/\s/, $.comment],

  externals: ($) => [$._same_line, $._error_sentinel],

  word: ($) => $.identifier,

  conflicts: ($) => [
    [$._expression, $.record_expression],
    [$._expression, $._binder],
  ],

  rules: {
    source_file: ($) => repeat(choice($._declaration, $.reference)),

    _declaration: ($) =>
      choice(
        $.import_declaration,
        $.type_declaration,
        $.error_declaration,
        $.component_declaration,
        $.const_declaration,
        $.function_declaration,
      ),

    reference: ($) => seq("@", field("target", $.string)),

    import_declaration: ($) => seq("import", field("path", $.string)),

    type_declaration: ($) =>
      seq(
        "type",
        field("name", $.type_identifier),
        optional(
          choice(
            field("body", $.record_body),
            seq("=", sep1($.variant, "|"), optional($.transitions)),
          ),
        ),
      ),

    record_body: ($) => seq("{", loose($._field), "}"),

    _field: ($) => choice($.field_declaration, $._type),

    field_declaration: ($) =>
      seq(field("name", $.identifier), ":", field("type", $._type)),

    variant: ($) =>
      seq(field("name", $.type_identifier), optional($.variant_fields)),

    variant_fields: ($) => seq("(", loose($._field), ")"),

    transitions: ($) => seq("transitions", "{", loose($.transition), "}"),

    transition: ($) =>
      seq(
        field("from", $.type_identifier),
        "->",
        sep1(field("to", $.type_identifier), "|"),
      ),

    error_declaration: ($) => seq("error", sep1($.type_identifier, ",")),

    component_declaration: ($) =>
      seq(
        field("kind", choice("actor", "store", "client", "service")),
        field("name", $.type_identifier),
        optional(seq("per", field("key", $.identifier), ":", field("key_type", $._type))),
        optional(seq("guard", field("guard", $.identifier))),
        repeat($.reference),
        "{",
        repeat(choice($.function_declaration, $.reference, $.state_declaration)),
        "}",
      ),

    state_declaration: ($) =>
      seq(
        choice("var", "saved"),
        field("name", $.identifier),
        ":",
        field("type", $._type),
      ),

    const_declaration: ($) =>
      seq("const", field("name", $.identifier), "=", field("value", $._expression)),

    function_declaration: ($) =>
      prec.right(seq(
        optional("open"),
        optional("entry"),
        "fn",
        field("name", choice($.identifier, $.type_identifier)),
        field("parameters", $.parameters),
        optional(seq("->", field("result", $._type))),
        optional($.error_list),
        optional($.where_clause),
        optional(seq("every", field("every", $._expression))),
        repeat($.reference),
        optional(choice(field("body", $.block), seq("=", field("body", $._expression)))),
      )),

    parameters: ($) => seq("(", list($.parameter), ")"),

    parameter: ($) =>
      seq(
        optional("mut"),
        field("name", $.identifier),
        ":",
        field("type", $._type),
      ),

    error_list: ($) => seq("!", sep1($.type_identifier, ",")),

    where_clause: ($) => seq("where", sep1($.requirement, ",")),

    requirement: ($) =>
      seq(
        field("path", sep1($.identifier, ".")),
        "in",
        sep1(field("variant", $.type_identifier), "|"),
      ),

    _type: ($) =>
      choice(
        $.type_identifier,
        $.optional_type,
        $.list_type,
        $.map_type,
        $.tuple_type,
      ),

    optional_type: ($) => seq($._type, token.immediate("?")),

    list_type: ($) => seq("[", $._type, "]"),

    map_type: ($) =>
      seq("{", field("key", $._type), ":", field("value", $._type), "}"),

    tuple_type: ($) => seq("(", list($._type), ")"),

    block: ($) => seq("{", repeat(seq($._statement, repeat(";"))), "}"),

    _statement: ($) =>
      choice(
        $.let_statement,
        $.if_statement,
        $.match_statement,
        $.for_statement,
        $.atomic_statement,
        $.return_statement,
        $.fail_statement,
        $.note_statement,
        $.loop_statement,
        $.wait_statement,
        $.spawn_statement,
        $.assignment,
        $.expression_statement,
      ),

    let_statement: ($) =>
      seq(
        "let",
        field("pattern", $._pattern),
        optional(seq(":", field("type", $._type))),
        "=",
        field("value", $._expression),
        optional(seq("else", field("alternative", $.block))),
      ),

    if_statement: ($) =>
      seq(
        "if",
        optional(seq("let", field("pattern", $._pattern), "=")),
        field("condition", $._expression),
        field("consequence", $.block),
        optional(seq("else", field("alternative", choice($.if_statement, $.block)))),
      ),

    match_statement: ($) =>
      seq("match", field("value", $._expression), "{", loose($.match_arm), "}"),

    match_arm: ($) =>
      seq(
        field("pattern", sep1($._pattern, "|")),
        "=>",
        field("body", choice($.block, $._statement)),
      ),

    for_statement: ($) =>
      seq(
        "for",
        field("pattern", $._pattern),
        "in",
        field("value", $._expression),
        field("body", $.block),
      ),

    atomic_statement: ($) =>
      seq("atomic", field("store", $.type_identifier), field("body", $.block)),

    return_statement: ($) =>
      seq("return", optional(seq($._same_line, field("value", $._expression)))),

    fail_statement: ($) =>
      prec.right(
        seq(
          "fail",
          field("error", $.type_identifier),
          optional(field("detail", $.string)),
        ),
      ),

    note_statement: ($) => seq("note", field("text", $.string)),

    loop_statement: ($) => seq("loop", field("body", $.block)),

    wait_statement: ($) => seq("wait", field("length", $._expression)),

    spawn_statement: ($) => seq("spawn", $._expression),

    assignment: ($) =>
      seq(field("left", $._expression), "=", field("right", $._expression)),

    expression_statement: ($) => $._expression,

    _pattern: ($) =>
      choice(
        $.wildcard,
        $.boolean,
        $.identifier,
        $.constructor_pattern,
        $.tuple_pattern,
      ),

    wildcard: (_) => "_",

    constructor_pattern: ($) =>
      seq(
        field("name", $.type_identifier),
        optional(seq(touching("("), list($._pattern), ")")),
      ),

    tuple_pattern: ($) => seq("(", list($._pattern), ")"),

    _expression: ($) =>
      choice(
        $.identifier,
        $.type_identifier,
        $.integer,
        $.duration,
        $.string,
        $.boolean,
        $.call_expression,
        $.record_expression,
        $.tuple_expression,
        $.list_expression,
        $.filter_expression,
        $.field_expression,
        $.index_expression,
        $.try_expression,
        $.catch_expression,
        $.unary_expression,
        $.binary_expression,
      ),

    call_expression: ($) =>
      prec(
        PREC.call,
        choice(
          seq(
            field("function", choice($.identifier, $.type_identifier)),
            field("arguments", alias($._touching_arguments, $.arguments)),
          ),
          seq(
            field("component", $.type_identifier),
            optional(seq(touching("["), field("key", $._expression), "]")),
            ".",
            field("function", $.identifier),
            field("arguments", $.arguments),
          ),
        ),
      ),

    arguments: ($) => seq("(", list($._expression), ")"),

    _touching_arguments: ($) => seq(touching("("), list($._expression), ")"),

    record_expression: ($) =>
      seq(field("type", $.type_identifier), "{", loose($.field_initializer), "}"),

    field_initializer: ($) =>
      seq(
        field("name", $.identifier),
        optional(seq(":", field("value", $._expression))),
      ),

    _binder: ($) => choice($.identifier, $.wildcard),

    binder_tuple: ($) => seq("(", list($._binder), ")"),

    tuple_expression: ($) => seq("(", list($._expression), ")"),

    list_expression: ($) => seq("[", list($._expression), "]"),

    filter_expression: ($) =>
      seq(
        "[",
        field("pattern", choice($._binder, $.binder_tuple)),
        "in",
        field("list", $._expression),
        "where",
        field("condition", $._expression),
        "]",
      ),

    field_expression: ($) =>
      prec(
        PREC.postfix,
        seq(field("value", $._expression), ".", field("field", $.identifier)),
      ),

    index_expression: ($) =>
      prec(
        PREC.postfix,
        seq(
          field("value", $._expression),
          touching("["),
          field("index", $._expression),
          "]",
        ),
      ),

    try_expression: ($) => prec(PREC.postfix, seq($._expression, "?")),

    catch_expression: ($) =>
      prec(
        PREC.postfix,
        seq(field("value", $._expression), "catch", "{", loose($.catch_arm), "}"),
      ),

    catch_arm: ($) =>
      seq(
        choice($.wildcard, sep1(field("error", $.type_identifier), "|")),
        "=>",
        field("body", choice($.block, $._statement)),
      ),

    unary_expression: ($) => prec(PREC.unary, seq("!", $._expression)),

    binary_expression: ($) =>
      choice(
        ...[
          ["||", PREC.or],
          ["&&", PREC.and],
          ["==", PREC.compare],
          ["!=", PREC.compare],
          ["<=", PREC.compare],
          [">=", PREC.compare],
          ["<", PREC.compare],
          [">", PREC.compare],
          ["+", PREC.add],
          ["-", PREC.add],
        ].map(([operator, level]) =>
          prec.left(
            level,
            seq(
              field("left", $._expression),
              field("operator", operator),
              field("right", $._expression),
            ),
          ),
        ),
      ),

    boolean: (_) => choice("true", "false"),

    identifier: (_) => /[a-z_][A-Za-z0-9_]*/,

    type_identifier: (_) => /[A-Z][A-Za-z0-9_]*/,

    integer: (_) => /[0-9][0-9_]*/,

    duration: (_) => /[0-9][0-9_]*(ms|s|m|h|d)/,

    string: (_) => token(seq('"', repeat(choice(/[^"\\]/, /\\(.|\n)/)), '"')),

    comment: (_) => token(seq("//", /.*/)),
  },
});
