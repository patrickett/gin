/**
 * @file Gin package manifest (`mod.flask`): sections, `key: value` entries and `--` comments.
 * The manifest parser in `crates/flask/src/manifest.rs` is the source of truth.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const NAME = /[A-Za-z_][A-Za-z0-9_-]*/;

module.exports = grammar({
  name: 'flask',

  extras: $ => [/\s/, $.comment],

  rules: {
    manifest: $ => repeat(choice($.section, $.entry)),

    section: $ => seq('#', field('name', alias(token.immediate(NAME), $.section_name))),

    entry: $ => seq(field('key', $.key), ':', field('value', $._value)),

    key: _ => NAME,

    _value: $ => choice($.string, $.list, $.requirement),

    list: $ => seq('[', optional(seq($.string, repeat(seq(',', $.string)), optional(','))), ']'),

    requirement: $ => seq(
      optional(seq(field('package', alias(NAME, $.package_name)), token.immediate('@'))),
      field('version', $.version),
    ),

    version: _ => /\d+(\.\d+)*/,

    string: _ => token(choice(
      seq('"', repeat(choice(/[^"\\\n]/, /\\./)), '"'),
      seq("'", repeat(choice(/[^'\\\n]/, /\\./)), "'"),
    )),

    comment: _ => token(seq('--', /[^\n]*/)),
  },
});
