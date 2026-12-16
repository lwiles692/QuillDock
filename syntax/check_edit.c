#include "edit.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failed, passed;

static void check(int ok, const char *name) {
    if (ok) {
        passed++;
    } else {
        failed++;
        printf("FAIL %s\n", name);
    }
}

// ASCII helper: copies a C string into UTF-16 units.
static uint16_t *units(const char *s, size_t *len) {
    size_t n = strlen(s);
    uint16_t *u = malloc((n + 1) * sizeof(uint16_t));
    for (size_t i = 0; i < n; i++)
        u[i] = (unsigned char)s[i];
    u[n] = 0;
    *len = n;
    return u;
}

static int same_slice(const uint16_t *text, size_t len, const char *want) {
    size_t n = strlen(want);
    if (n != len)
        return 0;
    for (size_t i = 0; i < n; i++)
        if (text[i] != (unsigned char)want[i])
            return 0;
    return 1;
}

static void indent_case(const char *name, const char *src, size_t start, size_t end, int outdent,
                        const char *want, size_t want_s0, size_t want_s1) {
    size_t len = 0;
    uint16_t *in = units(src, &len);
    QDEdit e;
    int ok = qd_indent(in, len, start, end, outdent, &e);
    if (!ok) {
        qd_edit_free(&e);
        free(in);
        check(want == NULL, name);
        return;
    }
    size_t out_len = len - (e.end - e.start) + e.length;
    uint16_t *out = malloc((out_len + 1) * sizeof(uint16_t));
    memcpy(out, in, e.start * sizeof(uint16_t));
    memcpy(out + e.start, e.text, e.length * sizeof(uint16_t));
    memcpy(out + e.start + e.length, in + e.end, (len - e.end) * sizeof(uint16_t));
    check(want && same_slice(out, out_len, want) && e.count == 2 && e.positions[0] == want_s0 &&
              e.positions[1] == want_s1,
          name);
    free(out);
    free(in);
    qd_edit_free(&e);
}

int main(void) {
    indent_case("tab inserts at caret", "abc", 1, 1, 0, "a  bc", 3, 3);
    indent_case("tab replaces single-line selection", "abc", 0, 2, 0, "  c", 2, 2);
    indent_case("tab indents selected lines", "a\nb\nc", 0, 3, 0, "  a\n  b\nc", 0, 7);
    indent_case("tab stops before the line after a trailing newline", "a\nb\nc", 0, 4, 0,
                "  a\n  b\nc", 0, 8);
    indent_case("empty line stays empty", "a\n\nb", 0, 4, 0, "  a\n\n  b", 0, 8);
    indent_case("tab indents CRLF lines", "a\r\nb\r\nc", 0, 4, 0, "  a\r\n  b\r\nc", 0, 8);
    indent_case("shift-tab outdents selected lines", "    a\n    b", 0, 11, 1, "  a\n  b", 0, 7);
    indent_case("shift-tab removes a leading tab", "\ta", 1, 1, 1, "a", 0, 0);
    indent_case("shift-tab keeps the caret inside the line", "    x", 5, 5, 1, "  x", 3, 3);
    indent_case("shift-tab ignores unindented lines", "abc", 1, 1, 1, NULL, 0, 0);
    indent_case("shift-tab removes at most one unit", "  a", 1, 1, 1, "a", 0, 0);

    // Multi-line cursor placement at line ends.
    {
        size_t len = 0;
        uint16_t *in = units("a\nb\nc", &len);
        size_t *pos = NULL;
        size_t n = qd_line_ends(in, len, 0, 5, &pos);
        check(n == 3 && pos[0] == 1 && pos[1] == 3 && pos[2] == 5, "line ends across three lines");
        free(pos);
        n = qd_line_ends(in, len, 0, 2, &pos);
        check(n == 0 && pos == NULL, "line ends needs more than one line");
        n = qd_line_ends(in, len, 2, 5, &pos);
        check(n == 2 && pos[0] == 3 && pos[1] == 5, "line ends from middle line");
        free(pos);
        free(in);

        uint16_t *crlf = units("a\r\nb\r\nc", &len);
        n = qd_line_ends(crlf, len, 0, len, &pos);
        check(n == 3 && pos[0] == 1 && pos[1] == 4 && pos[2] == 7, "line ends on CRLF text");
        free(pos);
        free(crlf);

        uint16_t *one = units("abc", &len);
        n = qd_line_ends(one, len, 0, 3, &pos);
        check(n == 0, "line ends on single line");
        free(one);
    }

    // Multi-cursor insertion.
    {
        size_t len = 0;
        uint16_t *in = units("abc", &len);
        size_t cursors[2] = {0, 3};
        uint16_t insert[1] = {'x'};
        QDEdit e;
        int ok = qd_multi_insert(in, len, cursors, 2, insert, 1, &e);
        check(ok && e.count == 2 && e.positions[0] == 1 && e.positions[1] == 5 &&
                  same_slice(e.text, e.length, "xabcx"),
              "multi insert wraps lines");
        qd_edit_free(&e);
        free(in);

        uint16_t *crlf = units("a\r\nb", &len);
        cursors[0] = 1;
        cursors[1] = 4;
        uint16_t nl[2] = {'\r', '\n'};
        ok = qd_multi_insert(crlf, len, cursors, 2, nl, 2, &e);
        check(ok && e.count == 2 && e.positions[0] == 3 && e.positions[1] == 8 &&
                  same_slice(e.text, e.length, "\r\n\r\nb\r\n"),
              "multi insert CRLF newline");
        qd_edit_free(&e);
        free(crlf);
    }

    // Multi-cursor deletion.
    {
        size_t len = 0;
        uint16_t *in = units("abc", &len);
        size_t cursors[2] = {1, 3};
        QDEdit e;
        int ok = qd_multi_delete(in, len, cursors, 2, 0, &e);
        check(ok && e.count == 2 && e.positions[0] == 0 && e.positions[1] == 1 &&
                  same_slice(e.text, e.length, "b"),
              "multi backspace removes a character per line");
        qd_edit_free(&e);
        free(in);

        uint16_t *emoji = malloc(4 * sizeof(uint16_t));
        emoji[0] = 0xD83D;
        emoji[1] = 0xDE00;
        emoji[2] = 'x';
        emoji[3] = 0;
        cursors[0] = 2;
        ok = qd_multi_delete(emoji, 3, cursors, 1, 0, &e);
        check(ok && e.count == 1 && e.positions[0] == 0 && e.length == 0 && e.start == 0 &&
                  e.end == 2,
              "multi backspace keeps surrogate pairs together");
        qd_edit_free(&e);
        free(emoji);

        uint16_t *crlf = units("a\r\nb", &len);
        cursors[0] = 3;
        ok = qd_multi_delete(crlf, len, cursors, 1, 0, &e);
        check(ok && e.count == 1 && e.positions[0] == 1 && e.start == 1 && e.end == 3 &&
                  same_slice(e.text, e.length, ""),
              "multi backspace removes a CRLF pair");
        qd_edit_free(&e);
        cursors[0] = 0;
        ok = qd_multi_delete(crlf, len, cursors, 1, 1, &e);
        check(ok && e.count == 1 && e.positions[0] == 0 && e.length == 0 && e.end == 1,
              "multi forward delete removes one character");
        qd_edit_free(&e);
        free(crlf);

        uint16_t *word = units("abcd", &len);
        cursors[0] = 2;
        cursors[1] = 3;
        ok = qd_multi_delete(word, len, cursors, 2, 0, &e);
        check(ok && e.count == 1 && e.positions[0] == 1 && same_slice(e.text, e.length, "") &&
                  e.start == 1 && e.end == 3,
              "adjacent backspace cursors collapse");
        qd_edit_free(&e);
        cursors[0] = 0;
        ok = qd_multi_delete(word, len, cursors, 1, 0, &e);
        check(!ok, "backspace at start is a no-op");
        qd_edit_free(&e);
        free(word);
    }

    // Cursor movement with several carets.
    {
        size_t len = 0;
        uint16_t *in = units("one\ntwo\nthree", &len);
        size_t cursors[3] = {3, 7, 13};
        size_t *pos = NULL;
        size_t n = qd_move_cursors(in, len, cursors, 3, QD_MOVE_LEFT, &pos);
        check(n == 3 && pos[0] == 2 && pos[1] == 6 && pos[2] == 12,
              "left moves every cursor one character");
        free(pos);
        n = qd_move_cursors(in, len, cursors, 3, QD_MOVE_UP, &pos);
        check(n == 2 && pos[0] == 3 && pos[1] == 7, "up moves cursors to the line above");
        free(pos);
        n = qd_move_cursors(in, len, cursors, 3, QD_MOVE_DOWN, &pos);
        check(n == 3 && pos[0] == 7 && pos[1] == 11 && pos[2] == 13,
              "down keeps the column and clamps at line end");
        free(pos);
        n = qd_move_cursors(in, len, cursors, 1, QD_MOVE_HOME, &pos);
        check(n == 1 && pos[0] == 0, "home moves to line start");
        free(pos);
        n = qd_move_cursors(in, len, cursors, 3, QD_MOVE_END, &pos);
        check(n == 3 && pos[0] == 3 && pos[1] == 7 && pos[2] == 13, "end stays at line ends");
        free(pos);
        cursors[0] = 1;
        n = qd_move_cursors(in, len, cursors, 1, QD_MOVE_RIGHT, &pos);
        check(n == 1 && pos[0] == 2, "right crosses the newline");
        free(pos);
        cursors[0] = 3;
        n = qd_move_cursors(in, len, cursors, 1, QD_MOVE_RIGHT, &pos);
        check(n == 1 && pos[0] == 4, "right reaches the next line");
        free(pos);
        free(in);

        uint16_t *crlf = units("a\r\nb", &len);
        size_t one[1] = {3};
        n = qd_move_cursors(crlf, len, one, 1, QD_MOVE_LEFT, &pos);
        check(n == 1 && pos[0] == 1, "left keeps a CRLF pair together");
        free(pos);
        one[0] = 1;
        n = qd_move_cursors(crlf, len, one, 1, QD_MOVE_RIGHT, &pos);
        check(n == 1 && pos[0] == 3, "right skips a CRLF pair");
        free(pos);
        free(crlf);

        uint16_t *emoji = malloc(4 * sizeof(uint16_t));
        emoji[0] = 0xD83D;
        emoji[1] = 0xDE00;
        emoji[2] = 'x';
        emoji[3] = 0;
        one[0] = 2;
        n = qd_move_cursors(emoji, 3, one, 1, QD_MOVE_LEFT, &pos);
        check(n == 1 && pos[0] == 0, "left keeps a surrogate pair together");
        free(pos);
        one[0] = 0;
        n = qd_move_cursors(emoji, 3, one, 1, QD_MOVE_RIGHT, &pos);
        check(n == 1 && pos[0] == 2, "right keeps a surrogate pair together");
        free(pos);
        free(emoji);
    }

    printf("%d edit checks, %d failures\n", passed, failed);
    return failed ? 1 : 0;
}
