#ifndef QUILLDOCK_FFI_H
#define QUILLDOCK_FFI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct QdEditor QdEditor;

/* Dirty bitflags returned by mutating editor calls. */
#define QD_DIRTY_NONE      0u
#define QD_DIRTY_TEXT      (1u << 0)
#define QD_DIRTY_STYLE     (1u << 1)
#define QD_DIRTY_SELECTION (1u << 2)
#define QD_DIRTY_SEARCH    (1u << 3)
#define QD_DIRTY_FONT      (1u << 4)
#define QD_DIRTY_STATUS    (1u << 5)

/* Style run flags. */
#define QD_RUN_BOLD           (1u << 0)
#define QD_RUN_INLINE_CODE_BG (1u << 1)
#define QD_RUN_ERROR_SQUIGGLE (1u << 2)

/* Hotkey modifier bits. */
#define QD_MOD_CTRL  (1u << 0)
#define QD_MOD_SHIFT (1u << 1)
#define QD_MOD_ALT   (1u << 2)
#define QD_MOD_META  (1u << 3)

/* Search option bits. */
#define QD_SEARCH_CASE_SENSITIVE (1u << 0)
#define QD_SEARCH_REGEX          (1u << 1)
#define QD_SEARCH_WHOLE_WORD     (1u << 2)

enum {
    QD_STYLE_TEXT = 0,
    QD_STYLE_KEYWORD = 1,
    QD_STYLE_STRING = 2,
    QD_STYLE_COMMENT = 3,
    QD_STYLE_NUMBER = 4,
    QD_STYLE_CALL = 5,
    QD_STYLE_TYPE = 6,
    QD_STYLE_KEY = 7,
    QD_STYLE_MARK = 8,
    QD_STYLE_HEADING = 9,
    QD_STYLE_INLINE_CODE = 10,
    QD_STYLE_ERROR = 11,
    QD_STYLE_COUNT = 12
};

enum {
    QD_FONT_PROSE = 0,
    QD_FONT_MONO = 1
};

enum {
    QD_MODE_AUTO = 0,
    QD_MODE_PLAIN = 1,
    QD_MODE_WEB = 2,
    QD_MODE_PYTHON = 3,
    QD_MODE_GO = 4,
    QD_MODE_RUST = 5,
    QD_MODE_SWIFT = 6,
    QD_MODE_CPP = 7,
    QD_MODE_JAVA = 8,
    QD_MODE_SHELL = 9,
    QD_MODE_SQL = 10,
    QD_MODE_JSON = 11,
    QD_MODE_YAML = 12,
    QD_MODE_HTML = 13,
    QD_MODE_CSS = 14,
    QD_MODE_COUNT = 15
};

enum {
    QD_CMD_NEWLINE = 1,
    QD_CMD_BACKSPACE = 2,
    QD_CMD_DELETE_FORWARD = 3,
    QD_CMD_DELETE_WORD_BACKWARD = 4,
    QD_CMD_DELETE_WORD_FORWARD = 5,
    QD_CMD_DELETE_TO_LINE_END = 6,
    QD_CMD_INDENT = 7,
    QD_CMD_OUTDENT = 8,

    QD_CMD_MOVE_LEFT = 20,
    QD_CMD_MOVE_RIGHT = 21,
    QD_CMD_MOVE_LEFT_EXTEND = 22,
    QD_CMD_MOVE_RIGHT_EXTEND = 23,
    QD_CMD_MOVE_WORD_LEFT = 24,
    QD_CMD_MOVE_WORD_RIGHT = 25,
    QD_CMD_MOVE_WORD_LEFT_EXTEND = 26,
    QD_CMD_MOVE_WORD_RIGHT_EXTEND = 27,
    QD_CMD_MOVE_LINE_HOME = 28,
    QD_CMD_MOVE_LINE_END = 29,
    QD_CMD_MOVE_LINE_HOME_EXTEND = 30,
    QD_CMD_MOVE_LINE_END_EXTEND = 31,
    QD_CMD_MOVE_DOC_START = 32,
    QD_CMD_MOVE_DOC_END = 33,
    QD_CMD_MOVE_DOC_START_EXTEND = 34,
    QD_CMD_MOVE_DOC_END_EXTEND = 35,

    QD_CMD_SELECT_ALL = 40,
    QD_CMD_COLLAPSE_CURSORS = 41,
    QD_CMD_ADD_LINE_CURSORS = 42,
    QD_CMD_ADD_NEXT_OCCURRENCE = 43,

    QD_CMD_UNDO = 50,
    QD_CMD_REDO = 51,

    QD_CMD_ZOOM_IN = 60,
    QD_CMD_ZOOM_OUT = 61,
    QD_CMD_ZOOM_RESET = 62
};

enum {
    QD_JSON_PRETTY = 0,
    QD_JSON_COMPACT = 1,
    QD_JSON_VALIDATE = 2
};

enum {
    QD_JSON_STATUS_APPLIED = 0,
    QD_JSON_STATUS_ALREADY = 1,
    QD_JSON_STATUS_VALID = 2,
    QD_JSON_STATUS_ERROR = 3
};

enum {
    QD_SQL_PRETTY = 0,
    QD_SQL_COMPACT = 1
};

enum {
    QD_SQL_STATUS_APPLIED = 0,
    QD_SQL_STATUS_ALREADY = 1,
    QD_SQL_STATUS_EMPTY = 2,
    QD_SQL_STATUS_TOO_LARGE = 3
};

typedef struct {
    uint32_t background;
    uint32_t foreground;
    uint32_t secondary;
    uint32_t border;
    uint32_t accent;
    uint32_t selection_bg;
    uint32_t search_match_bg;
    uint32_t search_active_bg;
    uint32_t inline_code_bg;
    uint32_t error_underline;
    uint32_t placeholder;
    uint32_t styles[QD_STYLE_COUNT];
} QdThemePalette;

typedef struct {
    uint32_t start;
    uint32_t len;
} QdUtf16Range;

typedef struct {
    uint32_t start_utf16;
    uint32_t len_utf16;
    uint8_t style_id;
    uint8_t font_class;
    uint8_t flags;
    uint8_t _pad;
} QdStyleRun;

typedef struct {
    QdUtf16Range range;
    bool is_active;
} QdSearchMatch;

typedef struct {
    uint32_t utf16_col;
    bool is_primary;
    uint8_t _pad[3];
    const char *composition_utf8; /* NULL when not composing */
    uint32_t composition_len;
    uint32_t comp_sel_start_u16;
    uint32_t comp_sel_len_u16;
} QdCaretView;

typedef struct {
    size_t line_index;
    const char *text_utf8;
    size_t text_len;
    uint32_t utf16_len;
    bool is_mono_line;
    uint8_t _pad[3];
    const QdStyleRun *runs;
    size_t runs_len;
    const QdUtf16Range *selections;
    size_t selections_len;
    const QdSearchMatch *search_matches;
    size_t search_matches_len;
    const QdCaretView *carets;
    size_t carets_len;
    void *_opaque;
} QdLineView;

typedef struct {
    const QdUtf16Range *selections;
    size_t selections_len;
    const QdSearchMatch *search_matches;
    size_t search_matches_len;
    const QdCaretView *carets;
    size_t carets_len;
} QdLineOverlays;

typedef struct {
    size_t line;
    uint32_t utf16_col;
    uint32_t _pad;
    double sticky_x;
    bool has_sticky_x;
    bool is_primary;
    uint8_t _pad2[6];
} QdCaretPos;

typedef struct {
    bool is_composing;
    bool has_marked;
    uint8_t _pad[6];
    size_t virtual_utf16_len;
    size_t sel_start_u16;
    size_t sel_len_u16;
    size_t marked_start_u16;
    size_t marked_len_u16;
} QdImeState;

typedef struct {
    size_t count;
    int32_t active_index;
    bool invalid_regex;
    uint8_t _pad[3];
} QdSearchStats;

typedef struct {
    uint8_t status;
    uint8_t error_kind;
    bool is_selection;
    bool pretty;
    uint32_t _pad;
    size_t line;
    size_t column;
    size_t byte_offset;
    uint32_t dirty;
    uint32_t _pad2;
} QdJsonResult;

typedef struct {
    uint8_t status;
    bool is_selection;
    bool pretty;
    uint8_t _pad;
    uint32_t dirty;
} QdSqlResult;

typedef struct {
    uint32_t modifiers;
    uint32_t key_code;
} QdHotkeySpec;

typedef void (*QdAsyncCallback)(void *ctx);

/* Lifecycle */
QdEditor *qd_editor_new(const char *draft_path_utf8, QdAsyncCallback on_async_ready, void *ctx);
void qd_editor_free(QdEditor *ed, bool clean_exit);
uint32_t qd_editor_poll_async(QdEditor *ed);
bool qd_editor_restored_from_crash(const QdEditor *ed);
bool qd_editor_is_draft_dirty(const QdEditor *ed);
bool qd_editor_tick_draft(QdEditor *ed, uint64_t debounce_ms);

/* Basic metadata */
size_t qd_editor_line_count(const QdEditor *ed);
bool qd_editor_is_empty(const QdEditor *ed);
float qd_editor_font_size(const QdEditor *ed);
size_t qd_editor_caret_count(const QdEditor *ed);
bool qd_editor_has_selection(const QdEditor *ed);
bool qd_editor_primary_pos(const QdEditor *ed, size_t *out_line, uint32_t *out_utf16_col);
bool qd_editor_line_utf16_range(const QdEditor *ed, size_t line, size_t *out_start_u16, size_t *out_len_u16);
size_t qd_editor_utf16_to_line(const QdEditor *ed, size_t utf16_offset);
size_t qd_editor_carets_get(const QdEditor *ed, QdCaretPos *out, size_t capacity);
uint32_t qd_editor_apply_vertical_targets(QdEditor *ed, const size_t *lines, const uint32_t *utf16_cols,
                                          const double *sticky_xs, size_t count, bool extend);

/* Language mode */
uint8_t qd_editor_get_mode(const QdEditor *ed);
uint32_t qd_editor_set_mode(QdEditor *ed, uint8_t mode);
size_t qd_mode_count(void);
const char *qd_mode_name(uint8_t mode);

/* Editing & commands */
uint32_t qd_editor_insert_utf16(QdEditor *ed, const uint16_t *utf16, size_t len);
uint32_t qd_editor_insert_utf8(QdEditor *ed, const char *utf8, size_t len);
uint32_t qd_editor_paste_utf8(QdEditor *ed, const char *utf8, size_t len);
uint32_t qd_editor_set_text_utf8(QdEditor *ed, const char *utf8, size_t len);
uint32_t qd_editor_set_selection_utf16(QdEditor *ed, size_t start_u16, size_t len_u16);
uint32_t qd_editor_command(QdEditor *ed, uint32_t cmd);
uint32_t qd_editor_set_cursor(QdEditor *ed, size_t line, uint32_t utf16_col, bool extend, bool add);
uint32_t qd_editor_select_word_at(QdEditor *ed, size_t line, uint32_t utf16_col);
uint32_t qd_editor_select_line_at(QdEditor *ed, size_t line);

/* Multi-cursor IME */
uint32_t qd_editor_ime_set_marked_utf16(QdEditor *ed, const uint16_t *utf16, size_t len,
                                        size_t sel_start, size_t sel_len);
uint32_t qd_editor_ime_commit_utf16(QdEditor *ed, const uint16_t *utf16, size_t len);
uint32_t qd_editor_ime_cancel(QdEditor *ed);
void qd_editor_ime_state(const QdEditor *ed, QdImeState *out);
char *qd_editor_virtual_utf16_slice_utf8(const QdEditor *ed, size_t start_u16, size_t end_u16,
                                         size_t *out_len);

/* Viewport line snapshot (pull only visible lines) */
uint64_t qd_editor_line_version(const QdEditor *ed, size_t line_index);
bool qd_editor_line_overlays(QdEditor *ed, size_t line_index, QdLineOverlays *out);
bool qd_editor_line_snapshot(const QdEditor *ed, size_t line_index, QdLineView *out);
void qd_line_view_free(QdLineView *view);

/* Clipboard export */
char *qd_editor_copy_selection_utf8(const QdEditor *ed, size_t *out_len);
char *qd_editor_cut_utf8(QdEditor *ed, uint32_t *out_dirty, size_t *out_len);
char *qd_editor_export_utf8(const QdEditor *ed, bool crlf, size_t *out_len);
void qd_string_free(char *ptr, size_t len);

/* Search & replace */
uint32_t qd_editor_find(QdEditor *ed, const char *query_utf8, uint32_t flags, QdSearchStats *out);
uint32_t qd_editor_find_step(QdEditor *ed, bool forward, QdSearchStats *out);
uint32_t qd_editor_replace_current(QdEditor *ed, const char *replacement_utf8, QdSearchStats *out);
uint32_t qd_editor_replace_all(QdEditor *ed, const char *replacement_utf8, QdSearchStats *out);
uint32_t qd_editor_clear_search(QdEditor *ed);

/* JSON tools */
QdJsonResult qd_editor_run_json(QdEditor *ed, uint8_t op);
uint32_t qd_editor_jump_to_json_error(QdEditor *ed);

/* SQL tools */
QdSqlResult qd_editor_run_sql(QdEditor *ed, uint8_t op);
bool qd_editor_should_format_as_sql(const QdEditor *ed);

/* Theme */
QdThemePalette qd_theme_palette(bool dark);

/* Hotkeys */
bool qd_hotkey_validate(QdHotkeySpec spec);
char *qd_hotkey_format(QdHotkeySpec spec, bool mac_symbols, size_t *out_len);

/* Updates */
enum {
    QD_UPDATE_TARGET_MAC_ARM64 = 0,
    QD_UPDATE_TARGET_MAC_X64 = 1,
    QD_UPDATE_TARGET_WIN_X64 = 2,
    QD_UPDATE_TARGET_WIN_ARM64 = 3
};

enum {
    QD_UPDATE_STATUS_UP_TO_DATE = 0,
    QD_UPDATE_STATUS_AVAILABLE = 1,
    QD_UPDATE_STATUS_ERROR = 2
};

typedef struct {
    uint8_t status;
    bool is_installer;
    uint8_t _pad[6];
    uint64_t asset_size;
    const char *latest_version;
    const char *release_name;
    const char *notes;
    const char *html_url;
    const char *asset_name;
    const char *asset_url;
    const char *checksums_url;
    const char *error_message;
    void *_opaque;
} QdUpdateInfo;

bool qd_update_parse_release(const char *json_utf8, size_t json_len,
                             const char *current_version_utf8, uint8_t target,
                             QdUpdateInfo *out);
void qd_update_info_free(QdUpdateInfo *info);
bool qd_update_is_trusted_url(const char *url_utf8);
bool qd_update_should_auto_check(uint64_t last_check_epoch, uint64_t now_epoch);
char *qd_update_lookup_sha256(const char *sums_utf8, size_t sums_len,
                              const char *filename_utf8, size_t *out_len);
int32_t qd_update_verify_file_sha256(const char *file_path_utf8,
                                     const char *expected_hex_utf8);

#ifdef __cplusplus
}
#endif

#endif /* QUILLDOCK_FFI_H */
