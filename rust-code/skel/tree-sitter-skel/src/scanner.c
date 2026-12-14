#include "tree_sitter/parser.h"

enum TokenType { SAME_LINE, ERROR_SENTINEL };

static bool is_word(int32_t c) {
  return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
         (c >= '0' && c <= '9') || c == '_';
}

void *tree_sitter_skel_external_scanner_create(void) { return NULL; }

void tree_sitter_skel_external_scanner_destroy(void *payload) {}

unsigned tree_sitter_skel_external_scanner_serialize(void *payload,
                                                     char *buffer) {
  return 0;
}

void tree_sitter_skel_external_scanner_deserialize(void *payload,
                                                   const char *buffer,
                                                   unsigned length) {}

bool tree_sitter_skel_external_scanner_scan(void *payload, TSLexer *lexer,
                                            const bool *valid_symbols) {
  if (valid_symbols[ERROR_SENTINEL] || !valid_symbols[SAME_LINE]) {
    return false;
  }
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
    lexer->advance(lexer, true);
  }
  lexer->mark_end(lexer);
  lexer->result_symbol = SAME_LINE;
  int32_t first = lexer->lookahead;
  if (first == '_') {
    lexer->advance(lexer, false);
    return is_word(lexer->lookahead);
  }
  return is_word(first) || first == '"' || first == '(' || first == '[' ||
         first == '!';
}
