#ifndef QUILLDOCK_SYNTAX_H
#define QUILLDOCK_SYNTAX_H
#include <stdint.h>
#include <stddef.h>

// One style byte per UTF-16 code unit, so offsets work directly in AppKit and Win32.
enum {
    QD_AUTO,
    QD_PLAIN,
    QD_WEB,
    QD_PYTHON,
    QD_GO,
    QD_RUST,
    QD_SWIFT,
    QD_C,
    QD_JAVA,
    QD_SHELL,
    QD_SQL,
    QD_JSON,
    QD_YAML,
    QD_HTML,
    QD_CSS,
    QD_MODES
};
enum { QD_TEXT, QD_KEYWORD, QD_STRING, QD_COMMENT, QD_NUMBER, QD_CALL, QD_TYPE, QD_KEY, QD_MARK, QD_STYLES };
const char *qd_name(int mode);
uint32_t qd_rgb(int style, int dark);
void qd_highlight(const uint16_t *src, size_t length, uint8_t *styles, int mode);
#endif
