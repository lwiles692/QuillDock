#ifndef QUILLDOCK_JSON_H
#define QUILLDOCK_JSON_H
#include <stddef.h>
#include <stdint.h>

enum { QD_PRETTY, QD_COMPACT, QD_VALIDATE };
typedef struct {
    uint16_t *text; // NUL-terminated on successful conversion. Release with qd_json_free.
    size_t length;
    const char *error;   // Static UTF-8 string on failure; NULL on success.
    size_t line, column; // One-based, relative to input, counting Unicode scalars.
} QDJSON;

QDJSON qd_json(const uint16_t *input, size_t length, int operation, int crlf);
void qd_json_free(QDJSON result);
#endif
