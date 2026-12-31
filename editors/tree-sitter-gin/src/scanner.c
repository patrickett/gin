#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <tree_sitter/parser.h>

enum TokenType {
  NEWLINE, UNTERMINATED_STRING, ERROR_RECOVERY, INDENT, DEDENT,
  LINE_END, WHEN_ARM_END, EMPTY_HAS_END, CALL_OPEN, NEVER, SAME_LINE,
  DIRECTIVE_START, LINE_BEGIN, TAKEN_APART, OR_LINE, MEMBER_LINE,
};

enum { INDENT_DEPTH_MAX = 128 };

typedef struct {
  uint16_t indents[INDENT_DEPTH_MAX];
  uint16_t depth;
  /* The column the current line's first token starts at, after a NEWLINE or an INDENT. */
  uint32_t line_column;
  /* Its indentation, a tab counted as four spaces as the indents are. */
  uint32_t line_indent;
  /* The last layout token ended past a line break, where a line starting with '-' begins. */
  uint8_t line_start;
  /* A DEDENT closed a block before the line ahead, which belongs to the block it comes back
   * to even when it stops short of that block's indentation. */
  uint8_t dedented;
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
  unsigned size = 0;
  memcpy(buffer + size, &scanner->depth, sizeof(scanner->depth));
  size += sizeof(scanner->depth);
  memcpy(buffer + size, scanner->indents, indents);
  size += indents;
  memcpy(buffer + size, &scanner->line_column, sizeof(scanner->line_column));
  size += sizeof(scanner->line_column);
  memcpy(buffer + size, &scanner->line_indent, sizeof(scanner->line_indent));
  size += sizeof(scanner->line_indent);
  buffer[size++] = (char)scanner->line_start;
  buffer[size++] = (char)scanner->dedented;
  return size;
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
      length != sizeof(depth) + indents + sizeof(scanner->line_column) +
                    sizeof(scanner->line_indent) + 2)
    return;
  unsigned size = sizeof(depth);
  scanner->depth = depth;
  memcpy(scanner->indents, buffer + size, indents);
  size += indents;
  memcpy(&scanner->line_column, buffer + size, sizeof(scanner->line_column));
  size += sizeof(scanner->line_column);
  memcpy(&scanner->line_indent, buffer + size, sizeof(scanner->line_indent));
  size += sizeof(scanner->line_indent);
  scanner->line_start = (uint8_t)buffer[size++];
  scanner->dedented = (uint8_t)buffer[size];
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

static bool is_upper(int32_t c) { return c >= 'A' && c <= 'Z'; }

static bool is_lower(int32_t c) { return (c >= 'a' && c <= 'z') || c == '_'; }

enum { WORD_SIZE = 10 };

/* Reads the word at the lookahead, keeping what fits of it in `word`. */
static unsigned read_word(TSLexer *lexer, char word[WORD_SIZE]) {
  unsigned length = 0;
  while (is_word(lexer->lookahead)) {
    if (length < WORD_SIZE - 1)
      word[length] = (char)lexer->lookahead;
    length++;
    lexer->advance(lexer, false);
  }
  word[length < WORD_SIZE - 1 ? length : WORD_SIZE - 1] = '\0';
  return length;
}

static bool is_reserved(const char *word, unsigned length) {
  static const char *const reserved[] = {
      "continue", "return", "break", "ref",   "mut",
      "deref",   "domain", "then",  "do",    "to",
      "when",     "where",   "else",   "self",  "for",   "while",
      "use",      "has",     "and",    "as",    "in",    "is",
      "of",       "not",     "or",
  };
  if (length >= WORD_SIZE - 1)
    return false;
  for (unsigned i = 0; i < sizeof(reserved) / sizeof(reserved[0]); i++) {
    if (strcmp(word, reserved[i]) == 0)
      return true;
  }
  return false;
}

static void skip_line_space(TSLexer *lexer) {
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t')
    lexer->advance(lexer, false);
}

/* Steps over a group from its `(` to the parenthesis that closes it. */
static bool skip_group(TSLexer *lexer) {
  unsigned depth = 0;
  do {
    if (lexer->eof(lexer))
      return false;
    const int32_t c = lexer->lookahead;
    lexer->advance(lexer, false);
    if (c == '(' || c == '[') {
      depth++;
    } else if (c == ')' || c == ']') {
      if (depth == 0)
        return false;
      depth--;
    } else if (c == '\'') {
      while (lexer->lookahead != '\'' && lexer->lookahead != '\n' &&
             !lexer->eof(lexer))
        lexer->advance(lexer, false);
      if (lexer->lookahead == '\'')
        lexer->advance(lexer, false);
    } else if (c == '-' && lexer->lookahead == '-') {
      while (lexer->lookahead != '\n' && !lexer->eof(lexer))
        lexer->advance(lexer, false);
    }
  } while (depth > 0);
  return true;
}

/* Whether the line ends here and the next is not indented past `indent`, which would go on
 * with this one. Comment lines are blank. */
static bool line_ends(TSLexer *lexer, unsigned indent) {
  bool newline = false;
  unsigned column = 0;
  for (;;) {
    if (lexer->eof(lexer))
      return true;
    const int32_t c = lexer->lookahead;
    if (c == '-') {
      lexer->advance(lexer, false);
      if (lexer->lookahead != '-')
        return newline && column <= indent;
      while (lexer->lookahead != '\n' && !lexer->eof(lexer))
        lexer->advance(lexer, false);
      continue;
    }
    if (c == '\n') {
      newline = true;
      column = 0;
    } else if (c == ' ') {
      column++;
    } else if (c == '\t') {
      column += 4;
    } else if (c != '\r') {
      return newline && column <= indent;
    }
    lexer->advance(lexer, false);
  }
}

/* After `is`: whether the rest of the line takes a value apart and ends the line, as
 * `Pair(a, b)`, `.Full(v)`, `Empty`, `(a, b)` and `lower to upper` do. Any other `is` on a
 * statement's line is a claim on a binding. */
static bool takes_apart(TSLexer *lexer, unsigned indent) {
  char word[WORD_SIZE];
  skip_line_space(lexer);
  if (lexer->lookahead == '(') {
    if (!skip_group(lexer))
      return false;
  } else if (lexer->lookahead == '.' || is_upper(lexer->lookahead)) {
    if (lexer->lookahead == '.')
      lexer->advance(lexer, false);
    if (!is_upper(lexer->lookahead))
      return false;
    read_word(lexer, word);
    if (strcmp(word, "Self") == 0)
      return false;
    skip_line_space(lexer);
    if (lexer->lookahead == '(' && !skip_group(lexer))
      return false;
  } else if (is_lower(lexer->lookahead)) {
    unsigned length = read_word(lexer, word);
    if (is_reserved(word, length))
      return false;
    skip_line_space(lexer);
    read_word(lexer, word);
    if (strcmp(word, "to") != 0)
      return false;
    skip_line_space(lexer);
    if (!is_lower(lexer->lookahead))
      return false;
    length = read_word(lexer, word);
    if (is_reserved(word, length))
      return false;
  } else {
    return false;
  }
  return line_ends(lexer, indent);
}

/* Whether the lookahead is the first word of a line at the indentation of its block, where a
 * statement begins. Any other line goes on with the one above it. */
static bool begins_statement(const Scanner *scanner, TSLexer *lexer) {
  return lexer->get_column(lexer) == scanner->line_column &&
         scanner->line_indent == scanner->indents[scanner->depth - 1];
}

bool tree_sitter_gin_external_scanner_scan(void *payload, TSLexer *lexer,
                                         const bool *valid_symbols) {
  Scanner *scanner = payload;
  if (scanner == NULL || valid_symbols[ERROR_RECOVERY])
    return false;

  /* What may begin a binding's type after its name or parameters: `x Int`, `f(x) [Byte; 4]`,
   * `f(x) .Empty or .Full(Int)`. A reserved word begins none but `in`, `ref` and `mut`. An
   * `is` there takes the value apart when the scanner finds the shape of that on the line. */
  if ((valid_symbols[SAME_LINE] || valid_symbols[TAKEN_APART]) &&
      !scanner->line_start) {
    bool spaced = false;
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
      lexer->advance(lexer, true);
      spaced = true;
    }
    const int32_t c = lexer->lookahead;
    if ((c == '[' || c == '.' || is_lower(c) || is_upper(c)) &&
        !begins_statement(scanner, lexer)) {
      lexer->mark_end(lexer);
      lexer->result_symbol = SAME_LINE;
      if (c == '[')
        return valid_symbols[SAME_LINE];
      if (c == '.') {
        lexer->advance(lexer, false);
        return valid_symbols[SAME_LINE] && spaced && is_upper(lexer->lookahead);
      }
      char word[WORD_SIZE];
      const unsigned length = read_word(lexer, word);
      if (strcmp(word, "is") == 0) {
        lexer->result_symbol = TAKEN_APART;
        return valid_symbols[TAKEN_APART] &&
               takes_apart(lexer, scanner->indents[scanner->depth - 1]);
      }
      return valid_symbols[SAME_LINE] &&
             (!is_reserved(word, length) || strcmp(word, "in") == 0 ||
              strcmp(word, "ref") == 0 || strcmp(word, "mut") == 0);
    }
  }

  if (valid_symbols[DIRECTIVE_START]) {
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t')
      lexer->advance(lexer, true);
    if (lexer->lookahead == '#' &&
        lexer->get_column(lexer) == scanner->line_column) {
      lexer->mark_end(lexer);
      lexer->advance(lexer, false);
      lexer->result_symbol = DIRECTIVE_START;
      return true;
    }
  }

  if (valid_symbols[CALL_OPEN]) {
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t')
      lexer->advance(lexer, true);
    if (lexer->lookahead == '(' && !begins_statement(scanner, lexer)) {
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
  unsigned start_column = 0;
  unsigned start_indent = 0;
  while (newline && lexer->lookahead == '-') {
    if (!marked) {
      lexer->mark_end(lexer);
      marked = true;
      start_column = lexer->get_column(lexer);
      start_indent = column;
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
      scanner->dedented = true;
      lexer->result_symbol = DEDENT;
      return true;
    }
  }

  if (newline && !marked) {
    lexer->mark_end(lexer);
    start_column = lexer->get_column(lexer);
    start_indent = column;
  }

  /* `.field` goes on with the value above it; `.Name` may be a case of its own. */
  if (newline && valid_symbols[MEMBER_LINE] && lexer->lookahead == '.') {
    lexer->advance(lexer, false);
    if (!is_upper(lexer->lookahead)) {
      scanner->line_column = start_column;
      scanner->line_indent = start_indent;
      lexer->result_symbol = MEMBER_LINE;
      return true;
    }
  }

  if (newline && valid_symbols[INDENT] &&
      column > current &&
      scanner->depth < INDENT_DEPTH_MAX && column <= UINT16_MAX &&
      !lexer->eof(lexer)) {
    scanner->indents[scanner->depth++] = column;
    scanner->line_column = start_column;
    scanner->line_indent = start_indent;
    if (!marked)
      scanner->dedented = false;
    lexer->result_symbol = INDENT;
    return true;
  }

  /* A statement begins a line, at the indentation of its block: the first word of a line
   * indented deeper goes on with the line above, as do `then`, `else` and `and`, and `or` where a
   * union goes on. */
  if (!newline) {
    if (!(valid_symbols[LINE_BEGIN] || valid_symbols[OR_LINE]) ||
        lexer->eof(lexer) || !begins_statement(scanner, lexer))
      return false;
    lexer->mark_end(lexer);
    if (lexer->lookahead == '-') {
      lexer->advance(lexer, false);
      if (lexer->lookahead == '-')
        return false;
    } else {
      char word[WORD_SIZE];
      read_word(lexer, word);
      if (strcmp(word, "or") == 0 && valid_symbols[OR_LINE]) {
        lexer->result_symbol = OR_LINE;
        return true;
      }
      if (strcmp(word, "then") == 0 || strcmp(word, "else") == 0 ||
          strcmp(word, "and") == 0)
        return false;
    }
    lexer->result_symbol = LINE_BEGIN;
    return valid_symbols[LINE_BEGIN];
  }
  if (valid_symbols[NEWLINE]) {
    scanner->line_column = start_column;
    scanner->line_indent = start_indent;
    if (!marked) {
      if (scanner->dedented && column > current)
        scanner->line_indent = current;
      scanner->dedented = false;
    }
    lexer->result_symbol = NEWLINE;
    return true;
  }
  return false;
}
