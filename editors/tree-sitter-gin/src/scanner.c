#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <tree_sitter/parser.h>

enum TokenType {
  NEWLINE, UNTERMINATED_STRING, ERROR_RECOVERY, INDENT, DEDENT,
  LINE_END, WHEN_ARM_END, EMPTY_HAS_END, CALL_OPEN, NEVER, SAME_LINE,
  DIRECTIVE_START,
};

enum { INDENT_DEPTH_MAX = 128 };

typedef struct {
  uint16_t indents[INDENT_DEPTH_MAX];
  uint16_t depth;
  /* The column the current line's first token starts at, after a NEWLINE or an INDENT. */
  uint32_t line_column;
  /* The last layout token ended past a line break, where a line starting with '-' begins. */
  uint8_t line_start;
} Scanner;

void *tree_sitter_gin_external_scanner_create() {
  Scanner *scanner = calloc(1, sizeof(Scanner));
  if (scanner != NULL)
    scanner->depth = 1;
  return scanner;
}

void tree_sitter_gin_external_scanner_destroy(void *payload) {
  free(payload);
}

unsigned tree_sitter_gin_external_scanner_serialize(void *payload,
                                                  char *buffer) {
  const Scanner *scanner = payload;
  const unsigned indents = scanner->depth * sizeof(scanner->indents[0]);
  memcpy(buffer, &scanner->depth, sizeof(scanner->depth));
  memcpy(buffer + sizeof(scanner->depth), scanner->indents, indents);
  memcpy(buffer + sizeof(scanner->depth) + indents, &scanner->line_column,
         sizeof(scanner->line_column));
  buffer[sizeof(scanner->depth) + indents + sizeof(scanner->line_column)] =
      (char)scanner->line_start;
  return sizeof(scanner->depth) + indents + sizeof(scanner->line_column) + 1;
}

void tree_sitter_gin_external_scanner_deserialize(void *payload,
                                                const char *buffer,
                                                unsigned length) {
  Scanner *scanner = payload;
  memset(scanner, 0, sizeof(*scanner));
  scanner->depth = 1;
  if (length < sizeof(scanner->depth))
    return;
  uint16_t depth;
  memcpy(&depth, buffer, sizeof(depth));
  const unsigned indents = depth * sizeof(scanner->indents[0]);
  if (depth == 0 || depth > INDENT_DEPTH_MAX ||
      length != sizeof(depth) + indents + sizeof(scanner->line_column) + 1)
    return;
  scanner->depth = depth;
  memcpy(scanner->indents, buffer + sizeof(depth), indents);
  memcpy(&scanner->line_column, buffer + sizeof(depth) + indents,
         sizeof(scanner->line_column));
  scanner->line_start =
      (uint8_t)buffer[sizeof(depth) + indents + sizeof(scanner->line_column)];
}

static void skip_space(TSLexer *lexer, unsigned *column, bool *newline) {
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t' ||
         lexer->lookahead == '\r' || lexer->lookahead == '\n') {
    if (lexer->lookahead == '\n') {
      *newline = true;
      *column = 0;
    } else if (lexer->lookahead == '\t') {
      *column += 4;
    } else if (lexer->lookahead == ' ') {
      (*column)++;
    }
    lexer->advance(lexer, true);
  }
}

static bool is_word(int32_t c) {
  return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
         (c >= '0' && c <= '9') || c == '_';
}

/* What may begin a binding's type after its name or parameters: `x Int`, `f(x) [Byte; 4]`,
 * `f(x) .Empty or .Full(Int)`. A reserved word begins none but `in`, `ref` and `mut`. */
static bool type_follows(TSLexer *lexer, bool spaced) {
  static const char *const reserved[] = {
      "extern", "continue", "private", "return", "break", "loop", "own",
      "deref",  "domain",   "then",    "do",     "to",    "thus", "when",
      "where",  "else",     "self",    "for",    "while", "use",  "has",
      "and",    "as",       "if",      "is",     "of",    "not",  "or",
  };
  if (lexer->lookahead == '[')
    return true;
  if (lexer->lookahead == '.') {
    lexer->advance(lexer, false);
    return spaced && lexer->lookahead >= 'A' && lexer->lookahead <= 'Z';
  }
  char word[10];
  unsigned length = 0;
  while (is_word(lexer->lookahead)) {
    if (length < sizeof(word) - 1)
      word[length] = (char)lexer->lookahead;
    length++;
    lexer->advance(lexer, false);
  }
  if (length >= sizeof(word) - 1)
    return true;
  word[length] = '\0';
  for (unsigned i = 0; i < sizeof(reserved) / sizeof(reserved[0]); i++) {
    if (strcmp(word, reserved[i]) == 0)
      return false;
  }
  return true;
}

bool tree_sitter_gin_external_scanner_scan(void *payload, TSLexer *lexer,
                                         const bool *valid_symbols) {
  Scanner *scanner = payload;
  if (scanner == NULL || valid_symbols[ERROR_RECOVERY])
    return false;

  if (valid_symbols[SAME_LINE] && !scanner->line_start) {
    bool spaced = false;
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
      lexer->advance(lexer, true);
      spaced = true;
    }
    const int32_t c = lexer->lookahead;
    if ((c == '[' || c == '.' || c == '_' || (c >= 'a' && c <= 'z') ||
         (c >= 'A' && c <= 'Z')) &&
        lexer->get_column(lexer) != scanner->line_column) {
      lexer->mark_end(lexer);
      if (!type_follows(lexer, spaced))
        return false;
      lexer->result_symbol = SAME_LINE;
      return true;
    }
  }

  if (valid_symbols[DIRECTIVE_START]) {
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t')
      lexer->advance(lexer, true);
    if (lexer->lookahead == '#' &&
        lexer->get_column(lexer) == scanner->line_column) {
      lexer->mark_end(lexer);
      lexer->advance(lexer, false);
      static const char todo[] = "todo";
      unsigned length = 0;
      while (length < sizeof(todo) - 1 && lexer->lookahead == todo[length]) {
        lexer->advance(lexer, false);
        length++;
      }
      if (length == sizeof(todo) - 1 && !is_word(lexer->lookahead))
        return false;
      lexer->result_symbol = DIRECTIVE_START;
      return true;
    }
  }

  if (valid_symbols[CALL_OPEN]) {
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t')
      lexer->advance(lexer, true);
    if (lexer->lookahead == '(' &&
        lexer->get_column(lexer) != scanner->line_column) {
      lexer->advance(lexer, false);
      lexer->mark_end(lexer);
      lexer->result_symbol = CALL_OPEN;
      return true;
    }
  }

  if (valid_symbols[UNTERMINATED_STRING] &&
      (lexer->lookahead == '\n' || lexer->eof(lexer))) {
    lexer->result_symbol = UNTERMINATED_STRING;
    return true;
  }

  const bool line_start = scanner->line_start;
  scanner->line_start = false;
  unsigned column = lexer->get_column(lexer);
  bool newline = line_start;
  lexer->mark_end(lexer);
  skip_space(lexer, &column, &newline);

  const unsigned current = scanner->indents[scanner->depth - 1];
  if (valid_symbols[LINE_END] && (newline || lexer->eof(lexer))) {
    scanner->line_start = line_start;
    lexer->result_symbol = LINE_END;
    return true;
  }

  /* Comment lines are blank to the layout: the lexer drops comments before laying out lines. */
  bool marked = false;
  unsigned marked_column = 0;
  while (newline && lexer->lookahead == '-') {
    if (!marked) {
      lexer->mark_end(lexer);
      marked = true;
      marked_column = column;
    }
    lexer->advance(lexer, true);
    if (lexer->lookahead != '-')
      break;
    while (lexer->lookahead != '\n' && !lexer->eof(lexer))
      lexer->advance(lexer, true);
    skip_space(lexer, &column, &newline);
  }

  if (valid_symbols[EMPTY_HAS_END] && (newline || lexer->eof(lexer)) &&
      column <= current) {
    scanner->line_start = marked;
    lexer->result_symbol = EMPTY_HAS_END;
    return true;
  }
  if (valid_symbols[WHEN_ARM_END] && (newline || lexer->eof(lexer)) &&
      column <= current) {
    scanner->line_start = marked;
    lexer->result_symbol = WHEN_ARM_END;
    return true;
  }
  if (lexer->eof(lexer) || (newline && column < current)) {
    if (scanner->depth > 1) {
      if (!valid_symbols[DEDENT])
        return false;
      scanner->depth--;
      scanner->line_start = marked;
      lexer->result_symbol = DEDENT;
      return true;
    }
  }

  if (newline && valid_symbols[INDENT] &&
      column > current &&
      scanner->depth < INDENT_DEPTH_MAX && column <= UINT16_MAX &&
      !lexer->eof(lexer)) {
    scanner->indents[scanner->depth++] = column;
    if (!marked)
      lexer->mark_end(lexer);
    scanner->line_column = marked ? marked_column : lexer->get_column(lexer);
    lexer->result_symbol = INDENT;
    return true;
  }

  if (!newline)
    return false;
  if (!marked)
    lexer->mark_end(lexer);
  if (valid_symbols[NEWLINE]) {
    scanner->line_column = marked ? marked_column : lexer->get_column(lexer);
    lexer->result_symbol = NEWLINE;
    return true;
  }
  return false;
}
