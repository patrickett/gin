/**
 * @file Gin grammar for tree-sitter
 * @author Patrick Trickett <patrickett@protonmail.com>
 * @license MIT
 */

/// <reference types="tree-sitter-cli/dsl" />

// A claim or a domain ends at `and` or `or`, and takes in any other operator.
const PREC = {
  or: 1,
  and: 2,
  claim: 3,
  not: 3,
  range: 4,
  compare: 5,
  bit_or: 6,
  bit_xor: 7,
  bit_and: 8,
  shift: 9,
  add: 10,
  multiply: 11,
  cast: 12,
  prefix: 13,
  postfix: 14,
};

const BINARY = [
  [PREC.compare, "="],
  [PREC.compare, "<"],
  [PREC.compare, ">"],
  [PREC.compare, "<="],
  [PREC.compare, ">="],
  [PREC.or, "or"],
  [PREC.and, "and"],
  [PREC.bit_and, "&"],
  [PREC.bit_or, "|"],
  [PREC.bit_xor, "^"],
  [PREC.shift, "<<"],
  [PREC.shift, ">>"],
  [PREC.add, "+"],
  [PREC.add, "-"],
  [PREC.multiply, "*"],
  [PREC.multiply, "/"],
  [PREC.multiply, "%"],
];

module.exports = grammar({
  name: "gin",

  extras: ($) => [
    /[ \t\r]/,
    $.line_comment,
    $.doc_comment,
    $.module_doc_comment,
    $._newline,
  ],

  externals: ($) => [$._newline, $.unterminated_string, $._error_recovery, $._indent, $._dedent, $._line_end, $._when_arm_end, $._empty_has_end, $._call_open, $._never, $._same_line, $._directive_start, $._line_begin, $._taken_apart, $._or_line],

  word: ($) => $.identifier,

  reserved: {
    global: ($) => [
      "extern", "continue", "private", "return", "break", "loop", "ref", "mut",
      "own", "deref", "domain", "then", "do", "to", "thus", "when", "where", "else",
      "self", "for", "while", "use", "has", "and", "as", "if", "in", "is", "of", "not", "or",
    ],
  },

  conflicts: ($) => [
    [$.proposition_condition, $._expression],
    [$.declaration_parameters, $._expression],
    [$.named_result, $.type_union],
    [$._expression, $.record_set],
    [$.trait_composition],
    [$.type_application, $.argument_list],
    [$.type_application, $._expression],
    [$.type_union, $._expression],
    [$.sequence_literal, $.sequence_type],
    [$.numeric_condition, $.binary_expression],
    [$.named_result, $._type_hint],
    [$.compile_time_query],
    [$._type_hint, $.parameter],
    [$._type_hint, $._expression],
    [$._sequence_element, $._expression],
    [$._type_hint, $.type_union],
    [$.unit_type, $.argument_list],
    [$.parameter, $._expression],
    [$.named_argument, $.parameter],
    [$.declaration_parameter, $.named_argument],
    [$.tag, $._expression],
    [$.aggregate_set, $.record_set, $._expression],
    [$.qualified_tag, $._expression],
    [$.tag, $.qualified_tag],
    [$.where_clause, $._expression],
    [$._type_hint, $.parameter, $._expression],
    [$.binary_expression, $._tight_binary],
    [$._case_subject, $._expression],
    [$.type_application, $._unnamed_field],
    [$.type_application, $.parameter],

  ],

  rules: {
    source_file: ($) =>
      seq(
        optional(lines($, $._top_level_item)),
        optional($.private_section),
      ),

    doc_comment: ($) => token(prec(1, seq("---", /[^\n]*/))),
    module_doc_comment: ($) => token(prec(1, seq("--|", /[^\n]*/))),
    line_comment: ($) => token(prec(-1, seq("--", /[^\n]*/))),

    private_section: ($) => seq($._line_begin, "private", optional(lines($, $._top_level_item))),

    // Keywords of the lexer that begin or join nothing. The scanner never gives `_never`, so
    // they are reserved and never read as names, and no form takes them.
    _retired_keyword: ($) => seq($._never, choice("extern", "continue", "break", "loop", "if", "thus")),

    _top_level_item: ($) =>
      choice(
        $.directives,
        $.declare_statement,
        alias($._top_level_binding, $.bind_statement),
        $.use_statement,
        $.unassigned_binding,
        $._expression,
        $._retired_keyword,
      ),

    declare_statement: ($) =>
      prec(
        10,
        seq(
          field("name", $.type_identifier),
          optional($.declaration_parameters),
          choice(
            seq(
              "has",
              choice(
                $.decl_member_list,
                $.empty_member_list,
                $._empty_has_end,
                seq(
                  $.trait_composition,
                  optional(alias($._indented_decl_member_list, $.decl_member_list)),
                ),
              ),
            ),
            seq("is", $._declare_type_value),
          ),
        ),
      ),

    empty_member_list: ($) => seq(open($), ")"),

    declaration_parameters: ($) => seq(
      call_open($), optional(nlist($, choice(alias($.identifier, $.type_variable), $.declaration_parameter))), ")",
    ),

    declaration_parameter: ($) => seq(
      field("name", $.identifier),
      choice(
        seq("has", alias($._one_trait, $.trait_composition)),
        field("type", $._type_hint),
        seq(":", field("default", $._expression)),
      ),
    ),

    // A parameter names one trait it has; a type may list more.
    _one_trait: ($) => field("trait", $.tag),

    trait_composition: ($) =>
      seq(field("trait", $.tag), repeat(seq("and", field("trait", $.tag))),
        optional(seq($._indent,
          repeat1(seq("and", field("trait", $.tag))), $._dedent))),

    decl_member_list: ($) => choice(
      seq($._decl_member, repeat(seq(",", $._decl_member)), optional(",")),
      $._indented_decl_member_list,
    ),

    _indented_decl_member_list: ($) => seq(
      $._indent,
      nlist($, $._decl_member),
      $._dedent,
    ),

    _decl_member: ($) =>
      choice($.record_signature, $.record_field, $.record_property),

    record_signature: ($) =>
      prec.right(
        3,
        seq(
          optional($.attributes),
          field("name", $.identifier),
          $.parameters,
          optional(field("return_type", choice($._type_hint, $.named_results))),
          optional($.where_clause),
          optional($.refinement),
          optional($.member_default),
        ),
      ),

    record_field: ($) =>
      prec.right(
        2,
        seq(
          optional($.attributes),
          field("name", $.identifier),
          optional(field("modifier", "own")),
          field("type", $._type_hint),
          optional(alias($.claim, $.refinement)),
          optional($.field_default),
        ),
      ),

    record_property: ($) =>
      prec.right(
        seq(
          optional($.attributes),
          field("name", $.identifier),
          optional($.field_default),
        ),
      ),

    field_default: ($) =>
      seq(field("operator", choice(":=", ":")), field("value", $._expression)),

    member_default: ($) =>
      prec.right(choice(
        seq(field("operator", ":="), field("value", choice($._expression, $.return_statement))),
        seq(field("operator", ":"), field("body", choice($.block_body, $.return_statement, $._expression))),
      )),

    block_body: ($) => seq($._indent, lines($, $._statement), $._dedent),

    _declare_type_value: ($) =>
      choice(
        $.unit_type,
        $.range_type,
        $.in_range_type,
        $.intersection_type,
        $.union_type,
        $.sequence_type,
        $.literal,
        $.self_expression,
      ),

    range_type: ($) =>
      seq(optional("-"), choice($.number, $.identifier), "to", optional("-"), choice($.number, $.identifier)),

    in_range_type: ($) => prec(PREC.claim, seq("in", field("domain", $._expression))),

    // A line that begins with `or` goes on with the union above it: the scanner gives `_or_line`
    // there.
    union_type: ($) => seq($.variant, repeat1(seq(optional($._or_line), "or", $.variant))),

    intersection_type: ($) => seq($.tag, repeat(seq("and", $.tag))),

    variant: ($) =>
      choice(prec(3, seq($.type_identifier, alias($._payload, $.parameters))), prec(3, seq($.case_name, alias($._payload, $.parameters))), $.case_name, $.tag, $.literal),

    // `.Name`: a case named against its context, declared by the `or` list it is written in.
    case_name: ($) => token(seq(".", /[A-Z][A-Za-z0-9_]*/)),

    tag: ($) =>
      choice(
        $.type_application,
        $.qualified_tag,
        $.reference_type,
        $.type_identifier,
        $.self_type,
      ),

    type_application: ($) =>
      prec.dynamic(1, seq(
        choice($.type_identifier, $.self_type),
        call_open($),
        optional(nlist($, choice($.tag, alias($.identifier, $.type_variable), $.literal, $.binary_expression, $.compile_time_query, $.call_expression, $.unary_expression, $.domain_expression, $.range_expression, $.named_argument, $.unit_type, $.sequence_type, $.type_union, $.member_expression))),
        ")",
      )),

    qualified_tag: ($) =>
      prec.left(seq($.type_identifier, repeat1(seq(".", $.type_identifier)))),

    reference_type: ($) =>
      prec.right(
        seq(
          field("modifier", choice("ref", "mut")),
          optional($.reference_group),
          field("type", $._type_hint),
        ),
      ),

    reference_group: ($) =>
      seq(
        "{",
        field("root", $.identifier),
        repeat(
          seq(".", field("segment", choice($.identifier, $.type_identifier))),
        ),
        "}",
      ),

    bind_statement: ($) => binding($, choice(":=", ":", $._rebind_operator)),

    // Only a statement changes a binding with `::`.
    _top_level_binding: ($) => binding($, choice(":=", ":")),

    // TODO(header-layout): mirror continued function headers with declaration-aligned `where`
    // and `:` lines and indented complete clauses. Keep strict-parser conformance tests in sync.
    where_clause: ($) => prec.right(seq(
      "where",
      sep1(",", choice(
        seq(field("place", choice($.identifier, $.self_expression, $.member_expression)), "::", field("value", $._expression)),
        $.predicate,
        $._expression,
      )),
    )),

    // `acquire(bytes in 1 to 64) Extent`, `x y`, `v [first: 1, second: 2]`, `x is > 0`: a header
    // with no value.
    unassigned_binding: ($) => choice(
      seq(field("name", $.identifier), choice(
        seq($._same_line, field("type", choice($._type_hint, prec.dynamic(-1, $.sequence_literal)))),
        field("type", $.proposition_type),
      )),
      prec.right(seq(field("name", $.identifier), $.parameters, result($), optional($.where_clause))),
    ),

    // A result after the first is named: `pair() left Int, right Int`.
    named_results: ($) => prec.right(choice($.named_result, seq(choice($.named_result, $._type_hint), repeat1(seq(",", $.named_result))))),
    named_result: ($) => seq(field("name", $.identifier), field("type", $._type_hint)),

    // `n is > 0 and < 10`: claims on the value. Its domain is written with `in`, never `is in`.
    proposition_type: ($) => prec.right(seq(
      "is", choice($.predicate, prec(PREC.claim, $._expression)), repeat(seq("and", $._claim)),
    )),

    refinement: ($) => prec.right(seq("and", $._claims)),
    claim: ($) => prec.right(seq("where", $._claims)),
    _claims: ($) => prec.right(seq($._claim, repeat(seq("and", $._claim)))),
    _claim: ($) => choice($.predicate, $.in_range_type, prec(PREC.claim, $._expression)),

    // A comparison whose subject is left out: `where <= capacity`.
    predicate: ($) => prec(PREC.claim, seq(
      field("operator", choice("=", "<", "<=", ">", ">=")),
      field("right", $._expression),
    )),

    _type_hint: ($) => choice($.proposition_type, $.in_range_type, $.type_union, $.unit_type, $.tag, $.sequence_type, alias($._sequence_of_types, $.parenthesized_sequence), alias($.identifier, $.type_variable)),

    unit_type: ($) => seq(open($), ")"),

    type_union: ($) => prec.left(seq(
      choice($.tag, $._case_member, alias($.identifier, $.type_variable), $.named_result),
      repeat1(seq("or", choice($.tag, $._case_member, alias($.identifier, $.type_variable), $.named_result))),
    )),

    _case_member: ($) => choice(prec(3, seq($.case_name, alias($._payload, $.parameters))), prec(2, $.case_name)),

    _bind_value: ($) => choice($._expression, $.return_statement, $.block_body),

    // `return a, b`: the one place a sequence goes without its parentheses. A line indented under
    // a bare `return` is its value.
    return_statement: ($) => prec.right(seq("return", optional(sep1(",", $._expression)))),

    named_argument: ($) => seq(field("name", $.identifier), ":", field("value", $._expression)),

    parameters: ($) => prec(3, prec.dynamic(1, seq(call_open($), optional(nlist($, $.parameter)), ")"))),

    parameter: ($) =>
      choice(
        seq(
          field("name", choice($.identifier, $.self_parameter)),
          optional(
            seq(
              field("modifier", choice("own", "ref", "mut", "end")),
              optional($.reference_group),
            ),
          ),
          optional(
            choice(
              field("type", choice($.proposition_type, $.in_range_type, $.tag, $.sequence_type, $.unit_type, alias($._sequence_of_types, $.parenthesized_sequence))),
              field("type", alias($.identifier, $.type_variable)),
              seq("has", alias($._one_trait, $.trait_composition)),
              seq(":", field("default", $._expression)),
            ),
          ),
          optional(alias($.claim, $.refinement)),
        ),
      ),

    // `.ByteKey(Byte)`: a case's payload may leave its fields unnamed, a parameter may not.
    _payload: ($) => prec(3, prec.dynamic(1, seq(call_open($), optional(nlist($, choice($.parameter, alias($._unnamed_field, $.parameter)))), ")"))),
    _unnamed_field: ($) => field("type", choice($.proposition_type, $.tag, $.sequence_type)),

    self_parameter: ($) => prec(1, "self"),

    // `#entry`, `#unchecked`, `#wrap` and `#unrestricted` are lines of their own, joined by commas.
    // A `#` that begins a file's line begins these, save `#todo`: the scanner gives
    // `_directive_start` before it.
    directives: ($) => seq(
      $._directive_start,
      sep1(",", seq("#", alias(choice("entry", "unchecked", "wrap", "unrestricted"), $.identifier))),
      $._line_end, optional($._no_body),
    ),

    // The lines before a member: `#private`, `#inline`, `#unchecked` and `#infix('+')`.
    attributes: ($) => repeat1(seq(
      sep1(",", seq("#", choice(alias(choice("private", "inline", "unchecked"), $.identifier), $.attribute_call))),
      $._line_end, optional($._no_body),
    )),

    attribute_call: ($) => seq(field("name", alias("infix", $.identifier)), call_open($), field("operator", $.string), ")"),

    _statement: ($) =>
      choice($.bind_statement, $.destructure_statement, $.unassigned_binding, $.aggregate_set, $.buf_set, $.record_set, $.return_statement, $.when_statement, $._expression),

    // `core.memory use Address, Pointer`: names taken from a module.
    use_statement: ($) => seq(
      field("module", $._expression),
      "use",
      choice(field("fields", $.field_binders), field("fields", $.bare_binders)),
    ),

    // `region is Region(address, length)`, `slot is .Full(address)`, `pair is (left, right)`,
    // `domain of Byte is lower to upper`: a value taken apart. The scanner gives `_taken_apart`
    // before an `is` whose line has that shape and ends there; any other `is` is a claim. Where
    // `f(a)` could still be a header, the line is this.
    destructure_statement: ($) => prec.dynamic(2, seq(
      field("value", $._expression),
      $._taken_apart,
      "is",
      choice(
        prec.right(seq(
          field("type", choice($.type_identifier, $.case_name)),
          optional(field("fields", $.argument_list)),
        )),
        field("fields", $.field_binders),
        seq(field("lower", $.identifier), "to", field("upper", $.identifier)),
      ),
    )),

    field_binders: ($) => seq(open($), optional(nlist($, $.field_binder)), ")"),

    bare_binders: ($) => seq($.field_binder, repeat(seq(",", $.field_binder))),

    // `name`, or `binder: field` to bind the field `field` as `binder`.
    field_binder: ($) => seq(
      field("name", choice($.identifier, $.type_identifier)),
      optional(seq(":", field("field", choice($.identifier, $.type_identifier)))),
    ),

    _condition: ($) => choice(
      $.proposition_condition, $.numeric_condition, $.is_condition, $.logical_condition, $.negated_condition, $.parenthesized_condition,
    ),

    proposition_condition: ($) => prec.dynamic(1, choice($.identifier, $.call_expression, $.member_expression)),

    numeric_condition: ($) => prec.left(PREC.compare, seq(
      field("left", $._expression),
      field("operator", choice("=", "<", "<=", ">", ">=")),
      field("right", $._expression),
    )),
    // `is` binds tighter than `and` and `or`: `ready and input is .Full(v)` tests `input`. Its
    // pattern is on its line: the lines indented under an `is` are the arms of a case.
    is_condition: ($) => prec(PREC.compare, seq(
      field("subject", $._expression), "is", choice(field("pattern", $.is_pattern), $._no_body),
    )),

    // Lines indented under a line are its body. Where nothing takes one, they are refused rather
    // than read as the next line.
    _no_body: ($) => seq($._indent, $._never),
    logical_condition: ($) => choice(
      prec.left(PREC.and, seq($._condition, "and", $._condition)),
      prec.left(PREC.or, seq($._condition, "or", $._condition)),
    ),
    negated_condition: ($) => prec.right(PREC.not, seq("not", $._condition)),
    parenthesized_condition: ($) => seq(open($), $._condition, ")"),

    // A value: `when ready then x else y` with `then` on its line, a case over the patterns of a
    // value, or a chain of conditions that ends in `else`.
    when_expression: ($) => prec.right(choice(
      seq("when", $._condition, "then", $._expression, alias($._branch_else, $.when_else_arm)),
      seq("when", $._condition, $._indent,
        "then", $._expression, alias($._branch_else, $.when_else_arm), $._dedent),
      seq("when", $._indent, repeat1($.when_cond_arm), alias($._branch_else, $.when_else_arm), $._dedent),
      seq("when", field("subject", $._case_subject), "is", $._indent,
        repeat1($.when_pattern_arm), optional($.when_else_arm), $._dedent),
    )),

    // What a case is over: `is` binds tighter than `and` and `or`, so `when ready and input is`
    // tests `input` and needs its pattern on the line.
    _case_subject: ($) => choice(
      $.range_expression, $.domain_expression, $.cast_expression, $.member_expression,
      $.index_expression, $.unary_expression, $.call_expression, $.self_expression,
      $.sequence_literal, $.compile_time_query, $.parenthesized_expression,
      $.parenthesized_sequence, $.repeat_expression, $.unit_type, $.format_string, $.literal,
      $.self_type, $.case_name, $.type_identifier, $.identifier,
      alias($._tight_binary, $.binary_expression),
    ),

    // A statement: `when ready then` and a block, or one statement that ends its line, then
    // perhaps `else` at the start of a line.
    when_statement: ($) => prec.right(seq(
      "when", $._condition, "then",
      choice($.block_body, seq($._when_line, $._line_end)),
      optional(seq("else", choice($.block_body, $._when_line))),
    )),
    _when_line: ($) => choice(
      $.return_statement, $.destructure_statement, $.aggregate_set, $.buf_set, $.record_set,
      alias($._rebind, $.bind_statement), $._expression,
    ),
    _rebind: ($) => seq(field("name", $.identifier), field("operator", $._rebind_operator), field("value", $._expression)),

    // An arm of a case may return; a branch of a condition is a value.
    _arm_value: ($) => choice($._expression, $.return_statement, $.block_body),
    _branch_value: ($) => choice($._expression, $.block_body),
    when_guard: ($) => seq($._indent, $._guards, $._dedent),
    _guards: ($) => repeat1(seq("and", $._condition)),
    // The guard lines under an arm may end in its `then`: `.Full(v)`, then `and v > 0 then v`.
    _guards_then: ($) => seq($._indent, $._guards),
    // Only a case has binders to guard on: `.Full(v) and v > 0 then v`.
    when_pattern_arm: ($) => choice(
      seq(
        choice(
          seq(field("pattern", alias($._case_pattern, $.is_pattern)), optional(seq("and", $._condition)), optional($.when_guard)),
          field("pattern", alias($._value_pattern, $.is_pattern)),
        ),
        "then", field("body", $._arm_value), $._when_arm_end),
      seq(
        field("pattern", alias($._case_pattern, $.is_pattern)), optional(seq("and", $._condition)),
        alias($._guards_then, $.when_guard), "then", field("body", $._arm_value), $._when_arm_end, $._dedent),
    ),
    when_cond_arm: ($) => choice(
      seq($._condition, optional($.when_guard), "then", $._branch_value, $._when_arm_end),
      seq($._condition, alias($._guards_then, $.when_guard), "then", $._branch_value, $._when_arm_end, $._dedent),
    ),
    when_else_arm: ($) => seq("else", $._arm_value),
    _branch_else: ($) => seq("else", $._branch_value),

    for_expression: ($) =>
      seq(
        "for",
        field("binder", $.identifier),
        "in",
        field("iterator", $._expression),
        optional(seq("where", field("invariant", $._condition))),
        "do",
        $._indent,
        lines($, $._statement),
        $._dedent,
      ),

    while_expression: ($) =>
      seq(
        "while",
        field("condition", $._condition),
        optional(seq("where", field("invariant", $._condition))),
        "do",
        $._indent,
        lines($, $._statement),
        $._dedent,
      ),

    is_pattern: ($) => choice($._case_pattern, $._value_pattern),
    _case_pattern: ($) => choice($.tag, $.case_pattern),
    // A number, a text, or the members of a domain: `-1`, `'a'`, `n in 0 to 9`.
    _value_pattern: ($) => choice(
      seq(optional("-"), $.number), $.string, $.in_range_type, seq(field("binder", $.identifier), $.in_range_type),
    ),

    // `Maybe(Point).None`: the case of one instance of a union.
    case_pattern: ($) =>
      prec(3, seq(optional(field("union", choice($.type_application, $.type_identifier))), $.case_name, optional($.argument_list))),

    _expression: ($) =>
      choice(
        $.when_expression,
        $.for_expression,
        $.while_expression,
        $.binary_expression,
        $.range_expression,
        $.domain_expression,
        $.cast_expression,
        $.member_expression,
        $.index_expression,
        $.unary_expression,
        $.call_expression,
        $.self_expression,
        $.sequence_literal,
        $.compile_time_query,
        $.parenthesized_expression,
        $.parenthesized_sequence,
        $.repeat_expression,
        $.unit_type,
        $.format_string,
        $.literal,
        $.self_type,
        $.case_name,
        $.type_identifier,
        $.identifier,
      ),

    binary_expression: ($) => binary($, BINARY),
    _tight_binary: ($) => binary($, BINARY.filter(([, op]) => op !== "and" && op !== "or")),

    domain_expression: ($) => prec.right(PREC.prefix, seq("domain", "of", field("operand", $._expression))),

    range_expression: ($) =>
      prec.left(
        PREC.range,
        seq(field("start", $._expression), "to", field("end", $._expression)),
      ),

    cast_expression: ($) =>
      prec.left(
        PREC.cast,
        seq(
          field("value", $._expression),
          "as",
          field("type", choice($._type_hint, $.function_type)),
        ),
      ),

    // `(file Word, length Word) Word`: parameters as a function declares them, then its result.
    function_type: ($) => prec.right(seq($.parameters, optional(choice($._line_end, field("result", $._type_hint))))),

    member_expression: ($) =>
      prec.left(
        PREC.postfix,
        seq(
          field("base", $._expression),
          ".",
          field(
            "field",
            choice($.number, $.identifier, $.type_identifier),
          ),
        ),
      ),

    aggregate_set: ($) =>
      seq(
        field("base", $.identifier),
        ".",
        field("index", $.number),
        $._rebind_operator,
        field("value", $._expression),
      ),

    index_expression: ($) => prec.left(PREC.postfix, seq(
      field("base", $._expression),
      ".", "[",
      field("index", $._expression),
      optional(seq(";", field("count", $._expression))),
      "]",
    )),

    buf_set: ($) => seq(
        $.index_expression,
        $._rebind_operator,
        field("value", $._expression),
    ),

    record_set: ($) => seq(
      field("base", choice($.identifier, $.self_expression, $.member_expression, $.index_expression, $.call_expression)), ".", field("field", $.identifier),
      $._rebind_operator, field("value", $._expression),
    ),

    // `total +: k` is written together, so `a + b` alone on a line stays a sum.
    _rebind_operator: ($) => choice(
      "::", "+:", "-:", "*:", "/:", "%:", "&:", "|:", "^:", "<<:", ">>:",
    ),

    unary_expression: ($) => prec.right(PREC.prefix, seq(
      field("operator", choice("-", "deref")),
      field("operand", $._expression),
    )),

    call_expression: ($) =>
      prec(
        PREC.postfix,
        seq(
          field(
            "function",
            choice(
              $.member_expression,
              $.case_name,
              $.type_identifier,
              $.self_type,
              $.identifier,
              $.parenthesized_expression,
            ),
          ),
          field("arguments", $.argument_list),
        ),
      ),

    // Its parenthesis is on the line of what it follows or a line indented under it: a line that
    // begins with `(` at the indentation of its block begins a statement,
    // `(Empty) := core.memory.slot`, and continues no call.
    argument_list: ($) => seq(
      call_open($),
      optional(nlist($, choice($.named_argument, $._expression))),
      ")",
    ),

    self_type: ($) => "Self",

    self_expression: ($) => "self",

    sequence_literal: ($) => seq(
      "[",
      optional(choice(
        seq(field("init", $._expression), ";", field("size", $._expression)),
        nlist($, choice($.named_argument, $._expression)),
      )),
      "]",
    ),

    sequence_type: ($) => seq("[", optional(choice(
      seq($._sequence_element, ";", $._expression),
      nlist($, $._type_hint),
    )), "]"),

    // `[Byte; count]`: what a sequence holds is a type, never a domain or a claim.
    _sequence_element: ($) => choice($.type_union, $.unit_type, $.tag, $.sequence_type, alias($.identifier, $.type_variable)),

    compile_time_query: ($) => seq("#", choice(
      "todo",
      seq("target", optional(seq(".", field("field", $.identifier)))),
      seq(choice("size", "alignment", "index_bits"), call_open($), $._type_hint, ")"),
      seq("emit", call_open($), field("code", $._expression), ",", field("arguments", $._expression), ")"),
    )),

    // A group holds one value: a line break in it ends the value, so only `)` follows.
    parenthesized_expression: ($) => seq(open($), choice(
      $._expression,
      alias($._expression_binding, $.bind_statement),
    ), optional($._newline), ")"),

    // `(a, b)` or `(a,)`: a comma makes a sequence of what a group would hold.
    parenthesized_sequence: ($) => seq(open($), sequence_items($, $._expression), ")"),
    _sequence_of_types: ($) => seq(open($), sequence_items($, $._type_hint), ")"),

    repeat_expression: ($) => seq(open($), field("value", $._expression), ";", field("count", $._expression), ")"),

    // `(bits in Self: value)`: a value bound in a domain, inside the group that uses it.
    _expression_binding: ($) => seq(
      field("name", $.identifier),
      field("return_type", $.in_range_type),
      field("operator", ":"),
      field("value", $._expression),
    ),

    format_string: ($) =>
      seq(
        '"',
        repeat(choice($.escape_sequence, $._string_content)),
        choice('"', $.unterminated_string),
      ),

    _string_content: ($) => token.immediate(prec(1, /[^"\\\n]+/)),
    // `\(` would open a hole in the text, which the language does not have yet.
    escape_sequence: ($) => token.immediate(seq("\\", /[^(\n]/)),

    path: ($) => prec.right(sep1(".", $.identifier)),

    literal: ($) => choice($.float, $.number, $.string),

    float: ($) => /[0-9](_?[0-9])*\.[0-9](_?[0-9])*/,
    number: ($) => choice(/[0-9](_?[0-9])*/, /0[xX][0-9a-fA-F](_?[0-9a-fA-F])*/),
    string: ($) => token(seq("'", /[^'\n]*/, "'")),

    identifier: ($) =>
      /[a-z_][a-zA-Z0-9_]*/,
    type_identifier: ($) => /[A-Z][a-zA-Z0-9]*/,
  },
});

// Each statement begins a line: the scanner gives `_line_begin` before the first word of a line
// at the indentation of its block, so `values[0]` is never `values` and then `[0]`.
function lines($, rule) {
  return repeat1(seq($._line_begin, rule));
}

function binding($, operator) {
  return prec.right(
    1,
    seq(
      field("name", $.identifier),
      optional($.parameters),
      optional(result($)),
      optional($.where_clause),
      optional($.refinement),
      field("operator", operator),
      field("value", $._bind_value),
    ),
  );
}

function nlist($, rule) {
  return seq(
    rule,
    repeat(seq(choice(",", $._newline), rule)),
    optional(choice(",", $._newline)),
  );
}

// The parenthesis after a name, `f(x)` or `Pair(Int)`: the scanner gives it on the line of the
// name or a line indented under it, so a line that begins with `(` begins something new.
function call_open($) {
  return alias($._call_open, "(");
}

// A parenthesis that opens something of its own, `(a + b)` or `(Empty) := core.memory.slot`:
// the scanner gives `_call_open` wherever a call could also go on.
function open($) {
  return choice("(", call_open($));
}

function binary($, table) {
  return choice(...table.map(([p, op]) => prec.left(p, seq(
    field("left", $._expression),
    field("operator", op),
    field("right", $._expression),
  ))));
}

// A binding's type or result goes on the line of its name, or a line indented under it, so
// `flush()` and `close()` on lines of their own are two calls. The scanner gives `_same_line`
// where one then begins.
function result($) {
  return choice(
    seq($._same_line, field("return_type", choice($._type_hint, $.named_results))),
    field("return_type", choice($.proposition_type, alias($._sequence_of_types, $.parenthesized_sequence))),
  );
}

function sequence_items($, rule) {
  return seq(rule, ",", optional(seq(rule, repeat(seq(",", rule)), optional(","))));
}

function sep1(sep, rule) {
  return seq(rule, repeat(seq(sep, rule)));
}
