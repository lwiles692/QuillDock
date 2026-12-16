#ifndef QD_EDIT_H
#define QD_EDIT_H

#include <stddef.h>
#include <stdint.h>

// Two-space soft indentation, matching the JSON formatter.
#define QD_INDENT_WIDTH 2

enum { QD_MOVE_LEFT, QD_MOVE_RIGHT, QD_MOVE_UP, QD_MOVE_DOWN, QD_MOVE_HOME, QD_MOVE_END };

// A single replacement in a UTF-16 buffer, plus where the carets end up.
typedef struct {
    size_t start, end;   // replaced range in the source text
    uint16_t *text;      // malloc'd replacement, NUL-terminated, NULL when empty
    size_t length;
    size_t *positions;   // malloc'd caret/selection positions in the new text
    size_t count;
} QDEdit;

void qd_edit_free(QDEdit *edit);

// Replacement for Tab (outdent == 0) or Shift+Tab (outdent != 0). A selection inside one
// line inserts or removes at the caret; a selection across lines indents every touched
// line. positions holds the adjusted selection {start, end}. Returns 1 when text changes.
int qd_indent(const uint16_t *src, size_t len, size_t start, size_t end, int outdent, QDEdit *out);

// Caret at the content end of every line touched by a multi-line selection, in order.
// Returns the caret count (0 when the selection stays on one line).
size_t qd_line_ends(const uint16_t *src, size_t len, size_t start, size_t end,
                    size_t **positions);

// Inserts insert at every caret. positions holds the carets after the edit.
int qd_multi_insert(const uint16_t *src, size_t len, const size_t *cursors, size_t count,
                    const uint16_t *insert, size_t insert_len, QDEdit *out);

// Deletes one character before (forward == 0) or after (forward != 0) every caret, keeping
// surrogate pairs and CRLF together. positions holds the surviving carets.
int qd_multi_delete(const uint16_t *src, size_t len, const size_t *cursors, size_t count,
                    int forward, QDEdit *out);

// Moves every caret one step in direction; up/down keep the column, clamped to the line.
// Returns the new caret count and stores a malloc'd sorted list in positions.
size_t qd_move_cursors(const uint16_t *src, size_t len, const size_t *cursors, size_t count,
                       int direction, size_t **positions);

#endif
