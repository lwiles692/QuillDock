#include "syntax.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int errors, tests;
static void verify(const uint16_t *s, size_t size, int mode, const uint16_t *needle, size_t n, int style,
                   int line) {
    size_t at = 0;
    while (at + n <= size && memcmp(s + at, needle, 2 * n))
        at++;
    uint8_t *result = malloc(size + 1);
    memset(result, 0xFF, size + 1);
    qd_highlight(s, size, result, mode);
    int pass = at + n <= size && result[size] == 0xFF;
    for (size_t i = 0; i < size; i++)
        if (result[i] >= QD_STYLES)
            pass = 0;
    for (size_t i = at; pass && i < at + n; i++)
        if (result[i] != style)
            pass = 0;
    if (!pass) {
        fprintf(stderr, "Mismatch line %d at unit %zu, expected %d, got %d\n", line, at, style,
                at < size ? result[at] : -1);
        errors++;
    }
    free(result);
    tests++;
}
#define TEST(text, mode, token, style)                                                                       \
    verify(u##text, sizeof(u##text) / 2 - 1, mode, u##token, sizeof(u##token) / 2 - 1, style, __LINE__)

int main(void) {
    TEST("const greeting = 'hello';", QD_AUTO, "const", QD_KEYWORD);
    TEST("请检查这里 🐱：\r\n```ts\r\nasync function load(id: number) {\r\n}\r\n```\r\n", QD_AUTO, "load",
         QD_CALL);
    TEST("```python\ndef f(x):\n    # 注释\n    return x + 2\n```\n", QD_AUTO, "# 注释", QD_COMMENT);
    TEST("```python\r\nreturn 1\r\n```\r\nreturn 2", QD_AUTO, "return 2", QD_TEXT);
    TEST("~~~sql\nselect id from log -- explain\n~~~", QD_AUTO, "select", QD_KEYWORD);
    TEST("```json\n{\"name\": \"中文\"}\n```\n```go\nfunc main() {}\n```", QD_AUTO, "func", QD_KEYWORD);
    TEST("请验证 `parse(x)` 再修改。", QD_AUTO, "parse(x)", QD_MARK);
    TEST("Review this text and return a short note.", QD_AUTO, "return", QD_TEXT);
    TEST("请先改下面的代码，再跑测试。\nconst count = 42", QD_AUTO, "42", QD_NUMBER);
    TEST("1. 打开设置，测试 123 次。", QD_AUTO, "123", QD_TEXT);
    TEST("请查看 https://example.com/test", QD_AUTO, "//example", QD_TEXT);
    TEST("const x = 0x1f; // note", QD_AUTO, "// note", QD_COMMENT);
    TEST("const x = 0x1f; // note", QD_AUTO, "0x1f", QD_NUMBER);
    TEST("fn read() -> bool { true }", QD_AUTO, "fn", QD_KEYWORD);
    TEST("x = \"https://例子.com\" # text", QD_PYTHON, "//例子", QD_STRING);
    TEST("def run(x):\n    return x // 2 # note", QD_AUTO, "2", QD_NUMBER);
    TEST("def f():\n    ```", QD_PYTHON, "def", QD_KEYWORD);
    TEST("func run() async throws -> String", QD_SWIFT, "String", QD_TYPE);
    TEST("package main\nfunc main() { fmt.Println(1) }", QD_GO, "Println", QD_CALL);
    TEST("struct Foo { int n; };", QD_C, "int", QD_TYPE);
    TEST("public static void main(String[] args)", QD_JAVA, "public", QD_KEYWORD);
    TEST("SELECT * FROM users WHERE id = 2;", QD_AUTO, "WHERE", QD_KEYWORD);
    TEST("{\"key\": false, \"n\":1.5e-3}", QD_AUTO, "\"key\"", QD_KEY);
    TEST("{\"key\": false, \"n\":1.5e-3}", QD_JSON, "false", QD_NUMBER);
    TEST("{\"key\": false, \"n\":1.5e-3}", QD_JSON, "1.5e-3", QD_NUMBER);
    TEST("echo \"$HOME\" # note", QD_SHELL, "echo", QD_CALL);
    TEST("path-name: value # comment", QD_YAML, "path-name", QD_KEY);
    TEST("<div class=\"a\">Hello</div>", QD_AUTO, "div", QD_KEYWORD);
    TEST(".box { color: #eeddcc; }", QD_CSS, "#eeddcc", QD_NUMBER);
    TEST("let n = 'a\\'b'; /* open\n // other */ let x", QD_WEB, "// other", QD_COMMENT);
    TEST("let n = 'a\\'b';", QD_WEB, "'a\\'b'", QD_STRING);
    TEST("let value = `text\nsecond line`;", QD_WEB, "second line", QD_STRING);
    TEST("x = \"\"\"test\n# this is a string\"\"\"", QD_PYTHON, "# this", QD_STRING);
    TEST("const config = true;", QD_PLAIN, "const config = true;", QD_TEXT);
    TEST("```text\nconst x = true\n```", QD_AUTO, "const x", QD_TEXT);
    TEST("```js\n/* comment\n```\n```py\ndef run():", QD_AUTO, "def", QD_KEYWORD);
    TEST("```js\nlet a = 1", QD_AUTO, "let", QD_KEYWORD);
    TEST("```\nprint('中文')\n```", QD_AUTO, "print", QD_CALL);
    TEST("#root { color: #ff0000; }", QD_AUTO, "#ff0000", QD_NUMBER);
    TEST("font-size: 14px;", QD_CSS, "font-size", QD_KEY);
    TEST("host-name: localhost", QD_AUTO, "host-name", QD_KEY);
    TEST("type Profile = { name: string }", QD_WEB, "type", QD_KEYWORD);
    TEST("async def run():\n    return x // 2", QD_AUTO, "def", QD_KEYWORD);
    TEST("#!/usr/bin/env python3\n# note\nprint('ok')", QD_AUTO, "# note", QD_COMMENT);
    TEST("Hello: see https://example.com", QD_AUTO, "//example", QD_TEXT);
    TEST("const url = 'http://localhost:8000' // after", QD_WEB, "// after", QD_COMMENT);
    TEST("const a = true\n\n请只输出 JSON。", QD_AUTO, "JSON", QD_TEXT);
    printf("%d syntax checks, %d failures\n", tests, errors);
    return errors ? 1 : 0;
}
