#include "json.h"
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

static int checks;
#define REQUIRE(x)                                                                                           \
    do {                                                                                                     \
        if (!(x)) {                                                                                          \
            fprintf(stderr, "JSON check failed on line %d: %s\n", __LINE__, #x);                             \
            exit(1);                                                                                         \
        }                                                                                                    \
    } while (0)
#define SIZE(s) (sizeof(u##s) / sizeof(uint16_t) - 1)
#define FORMAT(s, op, windows, want)                                                                         \
    do {                                                                                                     \
        QDJSON r = qd_json(u##s, SIZE(s), op, windows);                                                      \
        REQUIRE(!r.error && r.text && r.length == SIZE(want) && !memcmp(r.text, u##want, sizeof(u##want)));  \
        qd_json_free(r);                                                                                     \
        checks++;                                                                                            \
    } while (0)
#define BAD(s, l, c)                                                                                         \
    do {                                                                                                     \
        for (int op = 0; op <= QD_VALIDATE; op++) {                                                          \
            QDJSON r = qd_json(u##s, SIZE(s), op, 0);                                                        \
            REQUIRE(r.error && !r.text && r.line == l && r.column == c);                                     \
            qd_json_free(r);                                                                                 \
            checks++;                                                                                        \
        }                                                                                                    \
    } while (0)
int main(void) {
    FORMAT("{\"a\":[1, true,null,{}],\"b\":[]}", QD_PRETTY, 0,
           "{\n  \"a\": [\n    1,\n    true,\n    null,\n    {}\n  ],\n  \"b\": []\n}");
    FORMAT(" [ 1,2 ] ", QD_PRETTY, 1, "[\r\n  1,\r\n  2\r\n]");
    FORMAT(" { \"z\": 98765432109876543210, \"a\": -0.0200E+99, \"z\": -0 }", QD_COMPACT, 0,
           "{\"z\":98765432109876543210,\"a\":-0.0200E+99,\"z\":-0}");
    FORMAT("[ \" \\\" \\\\ \\/ \\n \\f \\b \\r \\t \\u4e00 ,: []{}  中文😀\" ]", QD_COMPACT, 0,
           "[\" \\\" \\\\ \\/ \\n \\f \\b \\r \\t \\u4e00 ,: []{}  中文😀\"]");
    FORMAT(" \t false \n", QD_PRETTY, 0, "false");
    FORMAT("{  }", QD_PRETTY, 0, "{}");
    FORMAT("\"\\uD83D\\uDE00\"", QD_COMPACT, 0, "\"\\uD83D\\uDE00\"");
    BAD("", 1, 1);
    BAD("{\n  \"a\": 1,\n}", 3, 1);
    BAD("[true,]", 1, 7);
    BAD("{\"😀\": x}", 1, 7);
    BAD("[1,\r\n \t-", 2, 4);
    BAD("01", 1, 2);
    BAD("1.", 1, 3);
    BAD("3e+", 1, 4);
    BAD("+1", 1, 1);
    BAD("false true", 1, 7);
    BAD("{a:1}", 1, 2);
    BAD("{\"a\" 2}", 1, 6);
    BAD("[1 2]", 1, 4);
    BAD("nul", 1, 4);
    BAD("/* */{}", 1, 1);
    BAD("\"\n\"", 1, 2);
    BAD("\"\\q\"", 1, 3);
    BAD("\"\\u123z\"", 1, 7);
    BAD("\"abc", 1, 5);
    BAD("[}", 1, 2);
    BAD("true\0abc", 1, 5);
    BAD("{\"a\":1", 1, 7);
    BAD("[NaN]", 1, 2);
    QDJSON valid = qd_json(u"[1,2]", 5, QD_VALIDATE, 0);
    REQUIRE(!valid.text && !valid.error);
    checks++;
    uint16_t deep[1200];
    for (int i = 0; i < 1200; i++)
        deep[i] = i < 600 ? '[' : ']';
    QDJSON limited = qd_json(deep, 1200, QD_PRETTY, 0);
    REQUIRE(limited.error && !limited.text);
    checks++;
    printf("%d JSON checks passed\n", checks);
}
