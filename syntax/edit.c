#include "edit.h"

#include <stdlib.h>
#include <string.h>

static size_t line_start(const uint16_t *s, size_t p) {
    while (p > 0 && s[p - 1] != '\n')
        p--;
    return p;
}

static size_t content_end(const uint16_t *s, size_t len, size_t p) {
    size_t q = p;
    while (q < len && s[q] != '\n')
        q++;
    if (q > p && q < len && s[q - 1] == '\r')
        q--;
    return q;
}

static size_t next_line(const uint16_t *s, size_t len, size_t content) {
    size_t q = content;
    if (q < len && s[q] == '\r')
        q++;
    if (q < len && s[q] == '\n')
        q++;
    return q;
}

static size_t leading_removal(const uint16_t *s, size_t p, size_t content) {
    if (p >= content)
        return 0;
    if (s[p] == '\t')
        return 1;
    size_t n = 0;
    while (n < QD_INDENT_WIDTH && p + n < content && s[p + n] == ' ')
        n++;
    return n;
}

static size_t sort_unique(size_t *items, size_t count, size_t limit) {
    for (size_t i = 0; i < count; i++)
        if (items[i] > limit)
            items[i] = limit;
    for (size_t i = 1; i < count; i++) {
        size_t value = items[i], j = i;
        while (j > 0 && items[j - 1] > value) {
            items[j] = items[j - 1];
            j--;
        }
        items[j] = value;
    }
    size_t unique = 0;
    for (size_t i = 0; i < count; i++)
        if (!unique || items[i] != items[unique - 1])
            items[unique++] = items[i];
    return unique;
}

static int block_delta(const uint16_t *s, size_t len, size_t p, int outdent, size_t *content) {
    size_t ce = content_end(s, len, p);
    *content = ce;
    if (outdent)
        return -(int)leading_removal(s, p, ce);
    return ce > p ? QD_INDENT_WIDTH : 0;
}

void qd_edit_free(QDEdit *edit) {
    if (!edit)
        return;
    free(edit->text);
    free(edit->positions);
    memset(edit, 0, sizeof(*edit));
}

int qd_indent(const uint16_t *src, size_t len, size_t start, size_t end, int outdent,
              QDEdit *out) {
    memset(out, 0, sizeof(*out));
    if (start > end) {
        size_t swap = start;
        start = end;
        end = swap;
    }
    if (start > len)
        start = len;
    if (end > len)
        end = len;

    int multiline = 0;
    for (size_t i = start; i < end; i++)
        if (src[i] == '\n') {
            multiline = 1;
            break;
        }

    if (!multiline) {
        if (!outdent) {
            size_t insert = QD_INDENT_WIDTH;
            out->text = malloc((insert + 1) * sizeof(uint16_t));
            out->positions = malloc(2 * sizeof(size_t));
            if (!out->text || !out->positions) {
                qd_edit_free(out);
                return 0;
            }
            for (size_t i = 0; i < insert; i++)
                out->text[i] = ' ';
            out->text[insert] = 0;
            out->start = start;
            out->end = end;
            out->length = insert;
            out->positions[0] = out->positions[1] = start + insert;
            out->count = 2;
            return 1;
        }
        size_t ls = line_start(src, start);
        size_t ce = content_end(src, len, ls);
        size_t remove = leading_removal(src, ls, ce);
        if (!remove)
            return 0;
        out->positions = malloc(2 * sizeof(size_t));
        if (!out->positions) {
            qd_edit_free(out);
            return 0;
        }
        out->start = ls;
        out->end = ls + remove;
        size_t picks[2] = {start, end};
        for (int i = 0; i < 2; i++) {
            size_t p = picks[i];
            out->positions[i] = p <= ls ? p : p < ls + remove ? ls : p - remove;
        }
        out->count = 2;
        return 1;
    }

    size_t block_start = line_start(src, start);
    size_t block_end = content_end(src, len, line_start(src, end - 1));

    long total = 0;
    size_t consumed = block_end;
    for (size_t p = block_start;;) {
        size_t ce = 0;
        total += block_delta(src, len, p, outdent, &ce);
        size_t q = next_line(src, len, ce);
        consumed = q;
        if (q <= ce || ce >= len || q > block_end)
            break;
        p = q;
    }
    if (total == 0)
        return 0;

    size_t frag = consumed - block_start + (size_t)total;
    out->text = malloc((frag + 1) * sizeof(uint16_t));
    out->positions = malloc(2 * sizeof(size_t));
    if (!out->text || !out->positions) {
        qd_edit_free(out);
        return 0;
    }

    size_t w = 0;
    for (size_t p = block_start;;) {
        size_t ce = 0;
        int delta = block_delta(src, len, p, outdent, &ce);
        const uint16_t *from = src + p;
        size_t n = ce - p;
        if (delta > 0) {
            for (int i = 0; i < delta; i++)
                out->text[w++] = ' ';
        } else if (delta < 0) {
            from += -delta;
            n -= (size_t)(-delta);
        }
        if (n) {
            memcpy(out->text + w, from, n * sizeof(uint16_t));
            w += n;
        }
        size_t q = next_line(src, len, ce);
        if (q > ce) {
            memcpy(out->text + w, src + ce, (q - ce) * sizeof(uint16_t));
            w += q - ce;
        }
        if (q <= ce || ce >= len || q > block_end)
            break;
        p = q;
    }
    out->text[w] = 0;
    out->start = block_start;
    out->end = consumed;
    out->length = frag;

    size_t picks[2] = {start, end};
    for (int k = 0; k < 2; k++) {
        size_t pos = picks[k];
        long shift = 0;
        for (size_t ls = block_start;;) {
            size_t ce = 0;
            int delta = block_delta(src, len, ls, outdent, &ce);
            long at = (long)ls + shift;
            if (delta > 0) {
                if (pos > (size_t)at)
                    pos += (size_t)delta;
            } else if (delta < 0) {
                size_t remove = (size_t)(-delta);
                if (pos >= (size_t)at + remove)
                    pos -= remove;
                else if (pos > (size_t)at)
                    pos = (size_t)at;
            }
            shift += delta;
            size_t q = next_line(src, len, ce);
            if (q <= ce || ce >= len || q > block_end)
                break;
            ls = q;
        }
        out->positions[k] = pos;
    }
    out->count = 2;
    return 1;
}

size_t qd_line_ends(const uint16_t *src, size_t len, size_t start, size_t end,
                    size_t **positions) {
    *positions = NULL;
    if (start > end) {
        size_t swap = start;
        start = end;
        end = swap;
    }
    if (start > len)
        start = len;
    if (end > len)
        end = len;
    if (end <= start)
        return 0;

    int multiline = 0;
    for (size_t i = start; i < end; i++)
        if (src[i] == '\n') {
            multiline = 1;
            break;
        }
    if (!multiline)
        return 0;

    size_t last = end - 1, count = 0;
    for (size_t ls = line_start(src, start); ls <= last;) {
        count++;
        size_t ce = content_end(src, len, ls);
        size_t q = next_line(src, len, ce);
        if (q <= ce || ce >= len || q > last)
            break;
        ls = q;
    }
    if (count < 2)
        return 0;

    size_t *out = malloc(count * sizeof(size_t));
    if (!out)
        return 0;
    size_t filled = 0;
    for (size_t ls = line_start(src, start); filled < count;) {
        size_t ce = content_end(src, len, ls);
        out[filled++] = ce;
        size_t q = next_line(src, len, ce);
        if (filled >= count || q <= ce || ce >= len || q > last)
            break;
        ls = q;
    }
    *positions = out;
    return filled;
}

int qd_multi_insert(const uint16_t *src, size_t len, const size_t *cursors, size_t count,
                    const uint16_t *insert, size_t insert_len, QDEdit *out) {
    memset(out, 0, sizeof(*out));
    if (!count || !insert_len)
        return 0;
    size_t *cs = malloc(count * sizeof(size_t));
    if (!cs)
        return 0;
    memcpy(cs, cursors, count * sizeof(size_t));
    count = sort_unique(cs, count, len);
    size_t span_start = cs[0], span_end = cs[count - 1];
    size_t frag = span_end - span_start + count * insert_len;
    out->text = malloc((frag + 1) * sizeof(uint16_t));
    out->positions = malloc(count * sizeof(size_t));
    if (!out->text || !out->positions) {
        free(cs);
        qd_edit_free(out);
        return 0;
    }
    size_t w = 0, prev = span_start;
    for (size_t i = 0; i < count; i++) {
        size_t n = cs[i] - prev;
        if (n) {
            memcpy(out->text + w, src + prev, n * sizeof(uint16_t));
            w += n;
        }
        memcpy(out->text + w, insert, insert_len * sizeof(uint16_t));
        w += insert_len;
        out->positions[i] = cs[i] + (i + 1) * insert_len;
        prev = cs[i];
    }
    out->text[w] = 0;
    out->start = span_start;
    out->end = span_end;
    out->length = frag;
    out->count = count;
    free(cs);
    return 1;
}

int qd_multi_delete(const uint16_t *src, size_t len, const size_t *cursors, size_t count,
                    int forward, QDEdit *out) {
    memset(out, 0, sizeof(*out));
    if (!count)
        return 0;
    size_t *cs = malloc(count * sizeof(size_t));
    size_t *anchors = malloc(count * sizeof(size_t));
    size_t *starts = malloc(count * sizeof(size_t));
    size_t *ends = malloc(count * sizeof(size_t));
    if (!cs || !anchors || !starts || !ends) {
        free(cs);
        free(anchors);
        free(starts);
        free(ends);
        return 0;
    }
    memcpy(cs, cursors, count * sizeof(size_t));
    count = sort_unique(cs, count, len);

    size_t intervals = 0;
    for (size_t i = 0; i < count; i++) {
        size_t c = cs[i], a = c, b = c;
        if (forward) {
            if (c < len) {
                b = c + 1;
                if (c + 1 < len && src[c] == '\r' && src[c + 1] == '\n')
                    b = c + 2;
                else if (c + 1 < len && src[c] >= 0xD800 && src[c] <= 0xDBFF &&
                         src[c + 1] >= 0xDC00 && src[c + 1] <= 0xDFFF)
                    b = c + 2;
            }
        } else if (c > 0) {
            a = c - 1;
            if (c >= 2 && src[c - 1] == '\n' && src[c - 2] == '\r')
                a = c - 2;
            else if (c >= 2 && src[c - 1] >= 0xDC00 && src[c - 1] <= 0xDFFF &&
                     src[c - 2] >= 0xD800 && src[c - 2] <= 0xDBFF)
                a = c - 2;
        }
        anchors[i] = a;
        if (a >= b)
            continue;
        if (intervals && a < ends[intervals - 1])
            a = ends[intervals - 1];
        if (a < b) {
            starts[intervals] = a;
            ends[intervals] = b;
            intervals++;
        }
    }
    if (!intervals) {
        free(cs);
        free(anchors);
        free(starts);
        free(ends);
        return 0;
    }

    size_t span_start = starts[0], span_end = ends[intervals - 1], removed = 0;
    for (size_t j = 0; j < intervals; j++)
        removed += ends[j] - starts[j];
    size_t frag = span_end - span_start - removed;
    out->text = malloc((frag + 1) * sizeof(uint16_t));
    out->positions = malloc(count * sizeof(size_t));
    if (!out->text || !out->positions) {
        free(cs);
        free(anchors);
        free(starts);
        free(ends);
        qd_edit_free(out);
        return 0;
    }
    size_t w = 0, pos = span_start;
    for (size_t j = 0; j < intervals; j++) {
        size_t n = starts[j] - pos;
        if (n) {
            memcpy(out->text + w, src + pos, n * sizeof(uint16_t));
            w += n;
        }
        pos = ends[j];
    }
    if (pos < span_end) {
        memcpy(out->text + w, src + pos, (span_end - pos) * sizeof(uint16_t));
        w += span_end - pos;
    }
    out->text[w] = 0;

    size_t kept = 0;
    for (size_t i = 0; i < count; i++) {
        size_t anchor = anchors[i], before = 0;
        for (size_t j = 0; j < intervals && ends[j] <= anchor; j++)
            before += ends[j] - starts[j];
        size_t mapped = anchor - before;
        if (!kept || out->positions[kept - 1] != mapped)
            out->positions[kept++] = mapped;
    }
    out->start = span_start;
    out->end = span_end;
    out->length = frag;
    out->count = kept;
    free(cs);
    free(anchors);
    free(starts);
    free(ends);
    return 1;
}

static size_t column_target(const uint16_t *s, size_t start, size_t content, size_t column) {
    size_t width = content > start ? content - start : 0;
    if (column > width)
        column = width;
    size_t pos = start + column;
    if (pos > start && pos < content && s[pos] >= 0xDC00 && s[pos] <= 0xDFFF &&
        s[pos - 1] >= 0xD800 && s[pos - 1] <= 0xDBFF)
        pos = pos + 1 <= content ? pos + 1 : pos - 1;
    return pos;
}

static size_t move_one(const uint16_t *s, size_t len, size_t p, int direction) {
    if (!len)
        return 0;
    if (p > len)
        p = len;
    switch (direction) {
    case QD_MOVE_LEFT:
        if (p == 0)
            return 0;
        if (p >= 2 && s[p - 1] == '\n' && s[p - 2] == '\r')
            return p - 2;
        if (p >= 2 && s[p - 1] >= 0xDC00 && s[p - 1] <= 0xDFFF && s[p - 2] >= 0xD800 &&
            s[p - 2] <= 0xDBFF)
            return p - 2;
        return p - 1;
    case QD_MOVE_RIGHT:
        if (p >= len)
            return len;
        if (p + 1 < len && s[p] == '\r' && s[p + 1] == '\n')
            return p + 2;
        if (p + 1 < len && s[p] >= 0xD800 && s[p] <= 0xDBFF && s[p + 1] >= 0xDC00 &&
            s[p + 1] <= 0xDFFF)
            return p + 2;
        return p + 1;
    case QD_MOVE_HOME:
        return line_start(s, p);
    case QD_MOVE_END:
        return content_end(s, len, line_start(s, p));
    case QD_MOVE_UP: {
        size_t current = line_start(s, p);
        if (current == 0)
            return p;
        size_t column = p - current;
        size_t start = line_start(s, current - 1);
        size_t content = content_end(s, len, start);
        return column_target(s, start, content, column);
    }
    default: {
        size_t current = line_start(s, p);
        size_t content = content_end(s, len, current);
        size_t next = next_line(s, len, content);
        if (next <= content)
            return p;
        size_t column = p - current;
        size_t end = content_end(s, len, next);
        return column_target(s, next, end, column);
    }
    }
}

size_t qd_move_cursors(const uint16_t *src, size_t len, const size_t *cursors, size_t count,
                       int direction, size_t **positions) {
    *positions = NULL;
    if (!count)
        return 0;
    size_t *out = malloc(count * sizeof(size_t));
    if (!out)
        return 0;
    memcpy(out, cursors, count * sizeof(size_t));
    count = sort_unique(out, count, len);
    for (size_t i = 0; i < count; i++)
        out[i] = move_one(src, len, out[i], direction);
    count = sort_unique(out, count, len);
    *positions = out;
    return count;
}
