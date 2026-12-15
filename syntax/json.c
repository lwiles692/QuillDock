#include "json.h"
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

// Keep the original tokens. A first pass validates and sizes the output before
// a second pass writes it. Never turn a number into a float or an object into a map.
enum { MAX_DEPTH = 512, MAX_OUTPUT = 16 * 1024 * 1024 };
typedef struct {
    const uint16_t *src;
    size_t size, pos;
    int action;
    bool crlf;
    QDJSON result;
} Parser;

static bool fail(Parser *p, const char *message) {
    p->result.error = message;
    size_t line = 1, col = 1;
    for (size_t i = 0; i < p->pos; i++) {
        uint16_t c = p->src[i];
        if (c == '\r' || c == '\n') {
            if (c == '\r' && i + 1 < p->pos && p->src[i + 1] == '\n')
                i++;
            line++;
            col = 1;
        } else {
            if (c >= 0xd800 && c <= 0xdbff && i + 1 < p->pos && p->src[i + 1] >= 0xdc00 &&
                p->src[i + 1] <= 0xdfff)
                i++;
            col++;
        }
    }
    p->result.line = line;
    p->result.column = col;
    return false;
}
static uint16_t peek(const Parser *p) { return p->pos < p->size ? p->src[p->pos] : 0; }
static bool take(Parser *p, uint16_t c) {
    if (peek(p) != c)
        return false;
    p->pos++;
    return true;
}
static void spaces(Parser *p) {
    while (take(p, ' ') || take(p, '\t') || take(p, '\r') || take(p, '\n')) {
    }
}

// With src == NULL the span is indentation.
static bool emit(Parser *p, const uint16_t *src, size_t n) {
    if (p->action == QD_VALIDATE)
        return true;
    QDJSON *r = &p->result;
    if (n > MAX_OUTPUT - r->length)
        return fail(p, "输出过大");
    if (r->text && n) {
        uint16_t *dest = r->text + r->length;
        if (src)
            memcpy(dest, src, n * sizeof(*dest));
        else
            for (size_t i = 0; i < n; i++)
                dest[i] = ' ';
    }
    r->length += n;
    return true;
}
static bool newline(Parser *p, size_t depth) {
    if (p->action != QD_PRETTY)
        return true;
    static const uint16_t br[] = {'\r', '\n'};
    return emit(p, br + (p->crlf ? 0 : 1), p->crlf ? 2 : 1) && emit(p, NULL, depth * 2);
}
static bool punct(Parser *p) { return emit(p, p->src + p->pos++, 1); }
static bool digit(uint16_t c) { return c >= '0' && c <= '9'; }
static bool digits(Parser *p) {
    if (!digit(peek(p)))
        return fail(p, "需要数字");
    while (digit(peek(p)))
        p->pos++;
    return true;
}
static bool number(Parser *p) {
    take(p, '-');
    if (take(p, '0')) {
        if (digit(peek(p)))
            return fail(p, "多余的前导零");
    } else if (!digits(p))
        return false;
    if (take(p, '.') && !digits(p))
        return false;
    if (take(p, 'e') || take(p, 'E')) {
        if (!take(p, '+'))
            take(p, '-');
        return digits(p);
    }
    return true;
}
static bool stringToken(Parser *p) {
    size_t first = p->pos;
    if (!take(p, '"'))
        return fail(p, "键名需要双引号");
    while (p->pos < p->size) {
        if (take(p, '"'))
            return emit(p, p->src + first, p->pos - first);
        if (peek(p) < 32)
            return fail(p, "字符串中有控制字符");
        if (!take(p, '\\')) {
            p->pos++;
            continue;
        }
        if (take(p, 'u')) {
            for (int i = 0; i < 4; i++) {
                uint16_t h = peek(p);
                if (!digit(h) && !(h >= 'A' && h <= 'F') && !(h >= 'a' && h <= 'f'))
                    return fail(p, "无效的 Unicode 转义");
                p->pos++;
            }
        } else {
            uint16_t c = peek(p);
            if (!c || c > 127 || !strchr("\"\\/bfnrt", (int)c))
                return fail(p, "无效的转义");
            p->pos++;
        }
    }
    return fail(p, "缺少结束引号");
}
static bool value(Parser *p, size_t depth);
static bool container(Parser *p, size_t depth) {
    if (depth >= MAX_DEPTH)
        return fail(p, "嵌套超出 512 层");
    bool object = peek(p) == '{';
    uint16_t close = object ? '}' : ']';
    if (!punct(p))
        return false;
    spaces(p);
    if (peek(p) == close)
        return punct(p);
    for (;;) {
        if (!newline(p, depth + 1))
            return false;
        if (object) {
            if (!stringToken(p))
                return false;
            spaces(p);
            if (peek(p) != ':')
                return fail(p, "缺少冒号");
            if (!punct(p) || (p->action == QD_PRETTY && !emit(p, NULL, 1)))
                return false;
            spaces(p);
        }
        if (!value(p, depth + 1))
            return false;
        spaces(p);
        if (peek(p) == close)
            return newline(p, depth) && punct(p);
        if (peek(p) != ',')
            return fail(p, object ? "需要逗号或 }" : "需要逗号或 ]");
        if (!punct(p))
            return false;
        spaces(p);
        if (peek(p) == close)
            return fail(p, "多余的尾逗号");
    }
}
static bool value(Parser *p, size_t depth) {
    size_t start = p->pos;
    uint16_t c = peek(p);
    if (c == '{' || c == '[')
        return container(p, depth);
    if (c == '"')
        return stringToken(p);
    if (c == '-' || digit(c)) {
        if (!number(p))
            return false;
    } else {
        const char *lit = c == 'n' ? "null" : c == 't' ? "true" : c == 'f' ? "false" : NULL;
        if (!lit)
            return fail(p, "需要 JSON 值");
        while (*lit)
            if (!take(p, (uint16_t)*lit++))
                return fail(p, "无效的 JSON 值");
    }
    return emit(p, p->src + start, p->pos - start);
}
static bool parse(Parser *p) {
    spaces(p);
    if (!value(p, 0))
        return false;
    spaces(p);
    return p->pos == p->size || fail(p, "值后有多余内容");
}
QDJSON qd_json(const uint16_t *input, size_t length, int operation, int crlf) {
    Parser p = {.src = input, .size = length, .action = operation, .crlf = crlf != 0};
    if (!parse(&p)) {
        p.result.length = 0;
        return p.result;
    }
    if (operation == QD_VALIDATE)
        return p.result;
    p.result.text = malloc((p.result.length + 1) * sizeof(uint16_t));
    p.pos = p.result.length = 0;
    if (!p.result.text)
        fail(&p, "内存不足");
    else if (parse(&p))
        p.result.text[p.result.length] = 0;
    else {
        free(p.result.text);
        p.result.text = NULL;
        p.result.length = 0;
    }
    return p.result;
}
void qd_json_free(QDJSON result) { free(result.text); }
