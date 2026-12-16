// QuillDock — a single in-memory plain text editor, Win32.
#define WIN32_LEAN_AND_MEAN
#undef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#ifndef UNICODE
#define UNICODE
#endif
#include <windows.h>
#include <shellapi.h>
#include <dwmapi.h>
#include <wchar.h>
#include "highlight.h"
#include "../syntax/json.h"
#include "../syntax/edit.h"
#include <stdlib.h>
#include <string.h>

static const WCHAR className[] = L"QuillDock.Editor.1";
static const WCHAR prefKey[] = L"Software\\QuillDock";
static HWND frame, edit, copyButton, shortcutButton, languageButton;
static HFONT fontUI, fontText;
static HBRUSH paper;
static WNDPROC oldEdit;
static UINT dpi = 96, trayCreated;
static BOOL dark, composing;
static int fontSize = 16, shortcut = -1;
static NOTIFYICONDATAW tray;
static COLORREF bg, fg, secondary, border;
enum {
    ID_EDIT = 10,
    ID_COPY,
    ID_SHORTCUT,
    ID_LANGUAGE,
    ID_TOGGLE,
    ID_QUIT,
    ID_PREF = 50,
    ID_JSON = 100,
    TRAY_EVENT = WM_APP + 5,
    REOPEN = WM_APP + 6
};
static const struct {
    UINT mods, key;
    LPCWSTR name;
} keys[] = {{MOD_CONTROL | MOD_SHIFT, VK_SPACE, L"Ctrl + Shift + Space"},
            {MOD_CONTROL | MOD_SHIFT, 'J', L"Ctrl + Shift + J"},
            {MOD_CONTROL | MOD_ALT, 'J', L"Ctrl + Alt + J"},
            {MOD_ALT | MOD_SHIFT, VK_SPACE, L"Alt + Shift + Space"}};
#define KEY_COUNT ((int)(sizeof(keys) / sizeof(keys[0])))
static int unit(int value) { return MulDiv(value, (int)dpi, 96); }
static BOOL down(int code) { return GetKeyState(code) < 0; }

static BOOL jsonStatus;
#define MAX_CURSORS 256
static size_t extraCursors[MAX_CURSORS];
static int extraCount;
static BOOL applyingEdit;

static void processJSON(int operation) {
    if (composing)
        return;
    DWORD start = 0, end = 0;
    SendMessageW(edit, EM_GETSEL, (WPARAM)&start, (LPARAM)&end);
    int count = GetWindowTextLengthW(edit);
    BOOL selected = start != end;
    if (!selected) {
        start = 0;
        end = (DWORD)count;
    }
    if (start > end || end > (DWORD)count)
        return;
    WCHAR *data = malloc(((size_t)count + 1) * sizeof(WCHAR));
    if (!data || GetWindowTextW(edit, data, count + 1) != count) {
        free(data);
        MessageBeep(MB_ICONWARNING);
        return;
    }
    QDJSON result = qd_json((const uint16_t *)data + start, end - start, operation, 1);
    WCHAR message[160] = {0};
    LPCWSTR scope = selected ? L"选区" : L"全文";
    if (result.error) {
        WCHAR detail[64] = {0};
        MultiByteToWideChar(CP_UTF8, 0, result.error, -1, detail, 64);
        swprintf(message, 160, L"%ls第 %u 行，第 %u 列 · %ls", scope, (unsigned)result.line,
                 (unsigned)result.column, detail);
    } else if (operation == QD_VALIDATE) {
        swprintf(message, 160, L"%ls JSON 校验通过", scope);
    } else if (result.length == end - start &&
               !memcmp(result.text, data + start, result.length * sizeof(WCHAR))) {
        swprintf(message, 160, L"%ls JSON 已%ls", scope, operation == QD_PRETTY ? L"格式化" : L"压缩");
    } else if ((size_t)count - (end - start) + result.length >
               (size_t)SendMessageW(edit, EM_GETLIMITTEXT, 0, 0)) {
        lstrcpyW(message, L"JSON 输出过大");
    } else {
        // One native replacement preserves undo. Never put a selection on the clipboard.
        SendMessageW(edit, EM_SETSEL, start, end);
        SendMessageW(edit, EM_REPLACESEL, TRUE, (LPARAM)result.text);
        SendMessageW(edit, EM_SETSEL, start, selected ? start + result.length : start);
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    }
    if (message[0]) {
        SetWindowTextW(frame, message);
        jsonStatus = TRUE;
    }
    qd_json_free(result);
    free(data);
}

static int mode = QD_AUTO;
static void modeName(int code, WCHAR *out) {
    if (code == QD_AUTO)
        lstrcpyW(out, L"自动");
    else if (code == QD_PLAIN)
        lstrcpyW(out, L"纯文本");
    else
        MultiByteToWideChar(CP_UTF8, 0, qd_name(code), -1, out, 32);
}

static WCHAR *readEditText(int *length) {
    int count = GetWindowTextLengthW(edit);
    if (count < 0)
        return NULL;
    WCHAR *buffer = malloc(((size_t)count + 1) * sizeof(WCHAR));
    if (!buffer)
        return NULL;
    if (GetWindowTextW(edit, buffer, count + 1) != count) {
        free(buffer);
        return NULL;
    }
    *length = count;
    return buffer;
}

static void clearCursors(void) {
    if (!extraCount)
        return;
    extraCount = 0;
    if (edit)
        InvalidateRect(edit, NULL, FALSE);
}

static void replaceEditRange(size_t start, size_t end, const WCHAR *text) {
    applyingEdit = TRUE;
    SendMessageW(edit, EM_SETSEL, (WPARAM)(LONG)start, (LPARAM)(LONG)end);
    SendMessageW(edit, EM_REPLACESEL, TRUE, (LPARAM)text);
    applyingEdit = FALSE;
}

static int collectCursors(size_t *out, int *primary) {
    DWORD start = 0, end = 0;
    SendMessageW(edit, EM_GETSEL, (WPARAM)&start, (LPARAM)&end);
    if (start != end)
        return 0;
    int count = 0;
    for (int i = 0; i < extraCount; i++)
        out[count++] = extraCursors[i];
    out[count++] = (size_t)start;
    for (int i = 1; i < count; i++) {
        size_t value = out[i];
        int j = i - 1;
        while (j >= 0 && out[j] > value) {
            out[j + 1] = out[j];
            j--;
        }
        out[j + 1] = value;
    }
    int unique = 0;
    *primary = 0;
    for (int i = 0; i < count; i++) {
        if (unique && out[i] == out[unique - 1])
            continue;
        out[unique] = out[i];
        if (out[i] == (size_t)start)
            *primary = unique;
        unique++;
    }
    return unique;
}

static void adoptCursors(const QDEdit *result, int primary) {
    int count = (int)result->count;
    if (count <= 0) {
        clearCursors();
        return;
    }
    if (primary < 0)
        primary = 0;
    if (primary >= count)
        primary = count - 1;
    int kept = 0;
    for (int i = 0; i < count && kept < MAX_CURSORS; i++)
        if (i != primary)
            extraCursors[kept++] = result->positions[i];
    extraCount = kept;
    size_t caret = result->positions[primary];
    SendMessageW(edit, EM_SETSEL, (WPARAM)(LONG)caret, (LPARAM)(LONG)caret);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    InvalidateRect(edit, NULL, FALSE);
}

static void addLineCursors(void) {
    if (composing)
        return;
    int length = 0;
    WCHAR *buffer = readEditText(&length);
    if (!buffer) {
        MessageBeep(MB_ICONWARNING);
        return;
    }
    DWORD start = 0, end = 0;
    SendMessageW(edit, EM_GETSEL, (WPARAM)&start, (LPARAM)&end);
    size_t *positions = NULL;
    size_t count = qd_line_ends((const uint16_t *)buffer, (size_t)length, (size_t)start, (size_t)end,
                                &positions);
    free(buffer);
    if (count < 2 || count > MAX_CURSORS) {
        free(positions);
        MessageBeep(MB_ICONWARNING);
        return;
    }
    int kept = 0;
    for (size_t i = 0; i + 1 < count; i++)
        extraCursors[kept++] = positions[i];
    size_t caret = positions[count - 1];
    extraCount = kept;
    free(positions);
    SendMessageW(edit, EM_SETSEL, (WPARAM)(LONG)caret, (LPARAM)(LONG)caret);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    InvalidateRect(edit, NULL, FALSE);
}

static void multiInsert(const WCHAR *text, size_t textLength) {
    if (extraCount <= 0 || composing)
        return;
    int length = 0;
    WCHAR *buffer = readEditText(&length);
    if (!buffer)
        return;
    size_t cursors[MAX_CURSORS];
    int primary = 0;
    int count = collectCursors(cursors, &primary);
    if (count < 2) {
        free(buffer);
        return;
    }
    QDEdit result;
    int ok = qd_multi_insert((const uint16_t *)buffer, (size_t)length, cursors, (size_t)count,
                             (const uint16_t *)text, textLength, &result);
    free(buffer);
    if (!ok) {
        qd_edit_free(&result);
        return;
    }
    replaceEditRange(result.start, result.end, result.text ? (const WCHAR *)result.text : L"");
    adoptCursors(&result, primary);
    qd_edit_free(&result);
}

static void multiDelete(int forward) {
    if (extraCount <= 0 || composing)
        return;
    int length = 0;
    WCHAR *buffer = readEditText(&length);
    if (!buffer)
        return;
    size_t cursors[MAX_CURSORS];
    int primary = 0;
    int count = collectCursors(cursors, &primary);
    if (count < 2) {
        free(buffer);
        return;
    }
    QDEdit result;
    int ok = qd_multi_delete((const uint16_t *)buffer, (size_t)length, cursors, (size_t)count,
                             forward ? 1 : 0, &result);
    free(buffer);
    if (!ok) {
        qd_edit_free(&result);
        return;
    }
    replaceEditRange(result.start, result.end, result.text ? (const WCHAR *)result.text : L"");
    adoptCursors(&result, primary);
    qd_edit_free(&result);
}

static void moveCursors(int key) {
    if (extraCount <= 0 || composing)
        return;
    int direction = QD_MOVE_END;
    if (key == VK_LEFT)
        direction = QD_MOVE_LEFT;
    else if (key == VK_RIGHT)
        direction = QD_MOVE_RIGHT;
    else if (key == VK_UP)
        direction = QD_MOVE_UP;
    else if (key == VK_DOWN)
        direction = QD_MOVE_DOWN;
    else if (key == VK_HOME)
        direction = QD_MOVE_HOME;
    int length = 0;
    WCHAR *buffer = readEditText(&length);
    if (!buffer)
        return;
    size_t cursors[MAX_CURSORS];
    int primary = 0;
    int count = collectCursors(cursors, &primary);
    size_t *positions = NULL;
    size_t moved = 0;
    if (count >= 2)
        moved = qd_move_cursors((const uint16_t *)buffer, (size_t)length, cursors, (size_t)count,
                                direction, &positions);
    free(buffer);
    if (!moved) {
        free(positions);
        return;
    }
    if (primary >= (int)moved)
        primary = (int)moved - 1;
    int kept = 0;
    for (size_t i = 0; i < moved; i++)
        if ((int)i != primary && kept < MAX_CURSORS)
            extraCursors[kept++] = positions[i];
    size_t caret = positions[primary];
    extraCount = kept;
    free(positions);
    SendMessageW(edit, EM_SETSEL, (WPARAM)(LONG)caret, (LPARAM)(LONG)caret);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    InvalidateRect(edit, NULL, FALSE);
}

static void indentText(int outdent) {
    if (composing)
        return;
    if (extraCount) {
        if (!outdent) {
            static const WCHAR unitText[] = L"  ";
            multiInsert(unitText, 2);
            return;
        }
        clearCursors();
    }
    DWORD start = 0, end = 0;
    SendMessageW(edit, EM_GETSEL, (WPARAM)&start, (LPARAM)&end);
    int length = 0;
    WCHAR *buffer = readEditText(&length);
    if (!buffer)
        return;
    QDEdit result;
    int ok = qd_indent((const uint16_t *)buffer, (size_t)length, (size_t)start, (size_t)end, outdent,
                       &result);
    free(buffer);
    if (!ok) {
        qd_edit_free(&result);
        return;
    }
    replaceEditRange(result.start, result.end, result.text ? (const WCHAR *)result.text : L"");
    SendMessageW(edit, EM_SETSEL, (WPARAM)(LONG)result.positions[0],
                 (LPARAM)(LONG)result.positions[1]);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    qd_edit_free(&result);
}

static void drawExtraCursors(HWND h) {
    if (!extraCount || GetFocus() != h)
        return;
    HDC dc = GetDC(h);
    if (!dc)
        return;
    HFONT oldFont = SelectObject(dc, fontText);
    TEXTMETRICW metrics;
    GetTextMetricsW(dc, &metrics);
    RECT client;
    GetClientRect(h, &client);
    HBRUSH marker = CreateSolidBrush(RGB(74, 84, 213));
    int width = unit(1);
    for (int i = 0; i < extraCount; i++) {
        size_t index = extraCursors[i];
        LRESULT packed = SendMessageW(h, EM_POSFROMCHAR, (WPARAM)index, 0);
        int x, y;
        if (packed == -1) {
            if (!index)
                continue;
            LRESULT last = SendMessageW(h, EM_POSFROMCHAR, (WPARAM)(index - 1), 0);
            if (last == -1)
                continue;
            x = (short)LOWORD(last) + metrics.tmAveCharWidth;
            y = (short)HIWORD(last);
        } else {
            x = (short)LOWORD(packed);
            y = (short)HIWORD(packed);
        }
        if (y + metrics.tmHeight <= client.top || y >= client.bottom)
            continue;
        RECT bar = {x, y, x + width, y + metrics.tmHeight};
        FillRect(dc, &bar, marker);
    }
    DeleteObject(marker);
    SelectObject(dc, oldFont);
    ReleaseDC(h, dc);
}

static void updateFonts(void);
static void chooseMode(void) {
    HMENU menu = CreatePopupMenu();
    WCHAR title[32];
    for (int i = 0; i < QD_MODES; i++) {
        if (i == QD_WEB)
            AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
        modeName(i, title);
        AppendMenuW(menu, MF_STRING | (i == mode ? MF_CHECKED : 0), i + 1, title);
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
    AppendMenuW(menu, MF_STRING, ID_JSON + QD_PRETTY, L"格式化 JSON\tCtrl+Shift+F");
    AppendMenuW(menu, MF_STRING, ID_JSON + QD_COMPACT, L"压缩 JSON\tCtrl+Shift+M");
    AppendMenuW(menu, MF_STRING, ID_JSON + QD_VALIDATE, L"校验 JSON\tCtrl+Shift+K");
    RECT bounds;
    GetWindowRect(languageButton, &bounds);
    UINT pick = (UINT)TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD, bounds.left,
                                     bounds.top, 0, frame, NULL);
    DestroyMenu(menu);
    if (pick >= ID_JSON && pick <= ID_JSON + QD_VALIDATE)
        processJSON((int)pick - ID_JSON);
    if (pick && pick <= QD_MODES) {
        mode = (int)pick - 1;
        modeName(mode, title);
        SetWindowTextW(languageButton, title);
        InvalidateRect(languageButton, NULL, TRUE);
        updateFonts();
        refreshSyntax(edit, mode);
    }
    SetFocus(edit);
}

static BOOL registerKey(int i) {
    if (i < 0 || i >= KEY_COUNT)
        return FALSE;
    if (i == shortcut)
        return TRUE;
    if (!RegisterHotKey(frame, ID_PREF + i, keys[i].mods | MOD_NOREPEAT, keys[i].key))
        return FALSE;
    if (shortcut >= 0)
        UnregisterHotKey(frame, ID_PREF + shortcut);
    shortcut = i;
    SetWindowTextW(shortcutButton, keys[i].name);
    InvalidateRect(shortcutButton, NULL, TRUE);
    return TRUE;
}
static void initKey(void) {
    DWORD value = 0, size = sizeof(value);
    if (RegGetValueW(HKEY_CURRENT_USER, prefKey, L"Shortcut", RRF_RT_REG_DWORD, NULL, &value, &size) ==
            ERROR_SUCCESS &&
        value < KEY_COUNT && registerKey((int)value))
        return;
    for (int i = 0; i < KEY_COUNT; i++)
        if (registerKey(i))
            break;
}
static void showEditor(void) {
    ShowWindow(frame, IsIconic(frame) ? SW_RESTORE : SW_SHOW);
    SetForegroundWindow(frame);
    SetFocus(edit);
}
static void hideEditor(void) { ShowWindow(frame, SW_HIDE); }
static void toggle(void) {
    if (IsWindowVisible(frame) && GetForegroundWindow() == frame)
        hideEditor();
    else
        showEditor();
}
static void initTray(void) {
    tray.cbSize = sizeof(tray);
    tray.hWnd = frame;
    tray.uID = 1;
    tray.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    tray.uCallbackMessage = TRAY_EVENT;
    tray.hIcon = LoadIconW(GetModuleHandleW(NULL), MAKEINTRESOURCEW(1));
    lstrcpyW(tray.szTip, L"轻写");
    Shell_NotifyIconW(NIM_ADD, &tray);
}
static void menu(BOOL fromTray) {
    HMENU list = CreatePopupMenu();
    if (fromTray) {
        AppendMenuW(list, MF_STRING, ID_TOGGLE, L"打开轻写");
        AppendMenuW(list, MF_SEPARATOR, 0, NULL);
    }
    AppendMenuW(list, MF_STRING | MF_GRAYED, 0, L"全局呼出快捷键");
    for (int i = 0; i < KEY_COUNT; i++)
        AppendMenuW(list, MF_STRING | (i == shortcut ? MF_CHECKED : 0), ID_PREF + i, keys[i].name);
    AppendMenuW(list, MF_SEPARATOR, 0, NULL);
    AppendMenuW(list, MF_STRING, ID_QUIT, L"退出轻写");
    POINT p;
    if (fromTray)
        GetCursorPos(&p);
    else {
        RECT r;
        GetWindowRect(shortcutButton, &r);
        p.x = r.left;
        p.y = r.top;
    }
    SetForegroundWindow(frame);
    UINT command = (UINT)TrackPopupMenu(
        list, TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD, p.x, p.y, 0, frame, NULL);
    DestroyMenu(list);
    PostMessageW(frame, WM_NULL, 0, 0);
    if (command == ID_QUIT) {
        DestroyWindow(frame);
        return;
    }
    if (command == ID_TOGGLE)
        showEditor();
    if (command >= ID_PREF && command < ID_PREF + KEY_COUNT) {
        DWORD i = command - ID_PREF;
        if (registerKey((int)i))
            RegSetKeyValueW(HKEY_CURRENT_USER, prefKey, L"Shortcut", REG_DWORD, &i, sizeof(i));
        else
            MessageBoxW(frame, L"该快捷键不可用，请换一个组合。", L"轻写", MB_OK | MB_ICONINFORMATION);
    }
    if (IsWindowVisible(frame))
        SetFocus(edit);
}

// Keep the selection, undo state and scroll position intact.
static BOOL copyText(void) {
    int chars = GetWindowTextLengthW(edit);
    if (chars <= 0 || chars > 0x3fffffff)
        return FALSE;
    HGLOBAL buffer = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, ((SIZE_T)chars + 1) * sizeof(WCHAR));
    if (!buffer)
        return FALSE;
    WCHAR *data = GlobalLock(buffer);
    if (!data) {
        GlobalFree(buffer);
        return FALSE;
    }
    int read = GetWindowTextW(edit, data, chars + 1);
    GlobalUnlock(buffer);
    BOOL ok = FALSE;
    if (read == chars && OpenClipboard(frame)) {
        if (EmptyClipboard())
            ok = SetClipboardData(CF_UNICODETEXT, buffer) != NULL;
        CloseClipboard();
    }
    if (!ok)
        GlobalFree(buffer);
    return ok;
}
static void copyAndHide(void) {
    if (composing || !GetWindowTextLengthW(edit))
        return;
    if (copyText())
        hideEditor();
    else
        MessageBoxW(frame, L"未能完整复制，请稍后重试。", L"轻写", MB_OK | MB_ICONWARNING);
}
static int CALLBACK matchFont(const LOGFONTW *lf, const TEXTMETRICW *metric, DWORD type, LPARAM data) {
    (void)lf;
    (void)metric;
    (void)type;
    *(BOOL *)data = TRUE;
    return 0;
}
static LPCWSTR availableFont(const LPCWSTR *candidates, size_t count, LPCWSTR fallback) {
    HDC dc = GetDC(frame);
    LPCWSTR face = fallback;
    for (size_t n = 0; n < count; n++) {
        LOGFONTW font = {0};
        font.lfCharSet = DEFAULT_CHARSET;
        lstrcpynW(font.lfFaceName, candidates[n], LF_FACESIZE);
        BOOL found = FALSE;
        EnumFontFamiliesExW(dc, &font, matchFont, (LPARAM)&found, 0);
        if (found) {
            face = candidates[n];
            break;
        }
    }
    ReleaseDC(frame, dc);
    return face;
}

static LPCWSTR editorFont(void) {
    static LPCWSTR selected;
    static const LPCWSTR candidates[] = {L"Microsoft YaHei UI", L"Microsoft YaHei", L"Microsoft JhengHei UI",
                                         L"Noto Sans CJK SC", L"WenQuanYi Zen Hei"};
    if (!selected)
        selected = availableFont(candidates, sizeof(candidates) / sizeof(*candidates), L"Segoe UI");
    return selected;
}

static LPCWSTR textFace(void) {
    if (mode == QD_PLAIN)
        return editorFont();
    static LPCWSTR mono;
    static const LPCWSTR candidates[] = {L"Consolas", L"WenQuanYi Zen Hei Mono"};
    if (!mono)
        mono = availableFont(candidates, sizeof(candidates) / sizeof(*candidates), editorFont());
    return mono;
}
static void updateFonts(void) {
    HFONT oldUI = fontUI, oldText = fontText;
    fontUI = CreateFontW(-unit(13), 0, 0, 0, FW_MEDIUM, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0,
                         editorFont());
    fontText = CreateFontW(-unit(fontSize), 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0,
                           CLEARTYPE_QUALITY, 0, textFace());
    SendMessageW(edit, WM_SETFONT, (WPARAM)fontText, TRUE);
    SendMessageW(copyButton, WM_SETFONT, (WPARAM)fontUI, TRUE);
    SendMessageW(shortcutButton, WM_SETFONT, (WPARAM)fontUI, TRUE);
    SendMessageW(languageButton, WM_SETFONT, (WPARAM)fontUI, TRUE);
    if (oldUI)
        DeleteObject(oldUI);
    if (oldText)
        DeleteObject(oldText);
}
static void appearance(void) {
    DWORD light = 1, size = sizeof(light);
    RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                 L"AppsUseLightTheme", RRF_RT_REG_DWORD, NULL, &light, &size);
    dark = !light;
    DwmSetWindowAttribute(frame, 20, &dark, sizeof(dark));
    bg = dark ? RGB(30, 30, 34) : RGB(255, 255, 255);
    fg = dark ? RGB(241, 241, 246) : RGB(34, 34, 38);
    secondary = dark ? RGB(186, 187, 201) : RGB(82, 84, 101);
    border = dark ? RGB(63, 63, 69) : RGB(225, 226, 233);
    if (paper)
        DeleteObject(paper);
    paper = CreateSolidBrush(bg);
    InvalidateRect(edit, NULL, TRUE);
    InvalidateRect(frame, NULL, TRUE);
}
static void layout(void) {
    RECT r;
    GetClientRect(frame, &r);
    if (!edit || r.right < 1 || r.bottom < 1)
        return;
    MoveWindow(edit, unit(19), unit(14), r.right - unit(30), r.bottom - unit(78), TRUE);
    BOOL compact = r.right < unit(520);
    int copyWidth = compact ? unit(108) : unit(188);
    MoveWindow(copyButton, r.right - unit(12) - copyWidth, r.bottom - unit(44), copyWidth, unit(32), TRUE);
    MoveWindow(shortcutButton, unit(12), r.bottom - unit(44), unit(168), unit(32), TRUE);
    MoveWindow(languageButton, unit(184), r.bottom - unit(44), compact ? unit(88) : unit(120), unit(32),
               TRUE);
    InvalidateRect(frame, NULL, TRUE);
}
static void paintButton(DRAWITEMSTRUCT *di) {
    HDC dc = di->hDC;
    RECT r = di->rcItem;
    BOOL primary = di->CtlID == ID_COPY, disabled = (di->itemState & ODS_DISABLED) != 0;
    FillRect(dc, &r, paper);
    int saved = SaveDC(dc);
    SelectObject(dc, fontUI);
    SetBkMode(dc, TRANSPARENT);
    if (primary) {
        COLORREF color = disabled ? (dark ? RGB(54, 54, 62) : RGB(238, 239, 245))
                                  : ((di->itemState & ODS_SELECTED) ? RGB(55, 61, 176) : RGB(74, 84, 213));
        HBRUSH brush = CreateSolidBrush(color);
        HBRUSH old = SelectObject(dc, brush);
        HPEN oldP = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(dc, 0, 0, r.right, r.bottom, unit(14), unit(14));
        SelectObject(dc, oldP);
        SelectObject(dc, old);
        DeleteObject(brush);
    } else {
        SetDCPenColor(dc, secondary);
        HPEN pen = SelectObject(dc, GetStockObject(DC_PEN));
        int x = r.right - unit(18), y = unit(15);
        MoveToEx(dc, x, y, NULL);
        LineTo(dc, x + unit(4), y + unit(4));
        LineTo(dc, x + unit(8), y);
        SelectObject(dc, pen);
        if (di->CtlID == ID_LANGUAGE && r.right >= unit(120)) {
            RECT icon = r;
            icon.right = unit(28);
            SetTextColor(dc, secondary);
            DrawTextW(dc, L"</>", -1, &icon, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            r.left = icon.right;
        }
        r.right -= unit(22);
    }
    SetTextColor(dc, primary && !disabled ? RGB(255, 255, 255) : secondary);
    WCHAR label[96];
    GetWindowTextW(di->hwndItem, label, 96);
    if (primary && r.right < unit(160))
        lstrcpyW(label, L"复制并收起");
    DrawTextW(dc, label, -1, &r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    if (saved)
        RestoreDC(dc, saved);
}
static LRESULT CALLBACK editProc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_TIMER && w == SYNTAX_TIMER) {
        KillTimer(h, SYNTAX_TIMER);
        if (!composing)
            refreshSyntax(h, mode);
        return 0;
    }
    if (m == WM_PAINT) {
        LRESULT result = CallWindowProcW(oldEdit, h, m, w, l);
        if (!composing && mode != QD_PLAIN)
            colorVisibleText(h, oldEdit, fontText, dark);
        if (!composing)
            drawExtraCursors(h);
        return result;
    }
    if (m == WM_IME_ENDCOMPOSITION || (m == WM_KILLFOCUS && composing))
        queueSyntax(h);
    if (m == WM_IME_STARTCOMPOSITION) {
        composing = TRUE;
        clearCursors();
    }
    if (m == WM_IME_ENDCOMPOSITION || m == WM_KILLFOCUS)
        composing = FALSE;
    if (m == WM_KEYDOWN && !composing && !down(VK_MENU)) {
        if (extraCount && w == VK_ESCAPE) {
            clearCursors();
            return 0;
        }
        if (extraCount && w == VK_DELETE) {
            multiDelete(1);
            return 0;
        }
        if (extraCount && (w == VK_LEFT || w == VK_RIGHT || w == VK_UP || w == VK_DOWN || w == VK_HOME ||
                           w == VK_END)) {
            if (down(VK_SHIFT) || down(VK_CONTROL)) {
                clearCursors();
            } else {
                moveCursors((int)w);
                return 0;
            }
        }
        if (extraCount && (w == VK_PRIOR || w == VK_NEXT))
            clearCursors();
        if (w == VK_ESCAPE || (down(VK_CONTROL) && w == 'W')) {
            hideEditor();
            return 0;
        }
        if (down(VK_CONTROL)) {
            if (w == 'L' && down(VK_SHIFT)) {
                clearCursors();
                PostMessageW(frame, WM_COMMAND, ID_LANGUAGE, 0);
                return 0;
            }
            if (w == VK_RETURN) {
                copyAndHide();
                return 0;
            }
            if (w == 'A') {
                clearCursors();
                SendMessageW(h, EM_SETSEL, 0, -1);
                return 0;
            }
            if (w == VK_OEM_PLUS || w == VK_ADD || w == VK_OEM_MINUS || w == VK_SUBTRACT || w == '0') {
                fontSize = w == '0' ? 16 : fontSize + ((w == VK_OEM_PLUS || w == VK_ADD) ? 1 : -1);
                if (fontSize < 11)
                    fontSize = 11;
                if (fontSize > 32)
                    fontSize = 32;
                updateFonts();
                appearance();
                return 0;
            }
        }
    }
    if (m == WM_CHAR && !composing) {
        if (extraCount) {
            if (w == '\b') {
                multiDelete(0);
                return 0;
            }
            if (w == 13 || w == 10) {
                multiInsert(L"\r\n", 2);
                return 0;
            }
            if (w == '\t') {
                multiInsert(L"  ", 2);
                return 0;
            }
            if (w >= 32 && w != 127) {
                WCHAR ch = (WCHAR)w;
                multiInsert(&ch, 1);
                return 0;
            }
        } else if (w == '\t') {
            indentText((GetKeyState(VK_SHIFT) & 0x8000) != 0);
            return 0;
        }
        if (w == 27 || w == 10 || w == 12 || w == 1 || w == 23 || (w == 13 && down(VK_CONTROL)))
            return 0;
    }
    if (m == WM_LBUTTONDOWN || m == WM_LBUTTONDBLCLK || m == WM_RBUTTONDOWN)
        clearCursors();
    LRESULT result = CallWindowProcW(oldEdit, h, m, w, l);
    if (!composing && (mode != QD_PLAIN || extraCount) &&
        (m == WM_KEYUP || m == WM_LBUTTONUP || m == WM_MOUSEWHEEL || m == WM_VSCROLL || m == WM_SETFOCUS ||
         m == WM_KILLFOCUS || m == EM_SETSEL))
        InvalidateRect(h, NULL, FALSE);
    return result;
}
static LRESULT CALLBACK windowProc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (trayCreated && m == trayCreated) {
        initTray();
        return 0;
    }
    switch (m) {
    case WM_CREATE: {
        frame = h;
        dpi = GetDpiForWindow(h);
        HINSTANCE instance = GetModuleHandleW(NULL);
        edit = CreateWindowExW(0, L"EDIT", L"",
                               WS_CHILD | WS_VISIBLE | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL |
                                   ES_NOHIDESEL | WS_VSCROLL,
                               0, 0, 1, 1, h, (HMENU)ID_EDIT, instance, NULL);
        if (!edit)
            return -1;
        SendMessageW(edit, EM_SETLIMITTEXT, 0x3fffffff, 0);
        oldEdit = (WNDPROC)SetWindowLongPtrW(edit, GWLP_WNDPROC, (LONG_PTR)editProc);
        copyButton = CreateWindowW(L"BUTTON", L"复制并收起   Ctrl+Enter",
                                   WS_CHILD | WS_VISIBLE | WS_DISABLED | BS_OWNERDRAW, 0, 0, 1, 1, h,
                                   (HMENU)ID_COPY, instance, NULL);
        shortcutButton = CreateWindowW(L"BUTTON", L"设置快捷键", WS_CHILD | WS_VISIBLE | BS_OWNERDRAW, 0, 0,
                                       1, 1, h, (HMENU)ID_SHORTCUT, instance, NULL);
        languageButton = CreateWindowW(L"BUTTON", L"自动", WS_CHILD | WS_VISIBLE | BS_OWNERDRAW, 0, 0, 1, 1,
                                       h, (HMENU)ID_LANGUAGE, instance, NULL);
        updateFonts();
        appearance();
        initKey();
        initTray();
        layout();
        return 0;
    }
    case WM_COMMAND: {
        switch (LOWORD(w)) {
        case ID_COPY:
            copyAndHide();
            break;
        case ID_SHORTCUT:
            menu(FALSE);
            break;
        case ID_LANGUAGE:
            chooseMode();
            break;
        case ID_EDIT:
            if (HIWORD(w) == EN_CHANGE && copyButton) {
                if (!applyingEdit)
                    clearCursors();
                if (jsonStatus) {
                    SetWindowTextW(frame, L"轻写");
                    jsonStatus = FALSE;
                }
                int len = GetWindowTextLengthW(edit);
                EnableWindow(copyButton, len > 0);
                if (!composing && mode != QD_PLAIN) {
                    if (len < 32768)
                        refreshSyntax(edit, mode);
                    else
                        queueSyntax(edit);
                }
            }
            break;
        }
        return 0;
    }
    case TRAY_EVENT:
        if (l == WM_LBUTTONUP)
            toggle();
        if (l == WM_RBUTTONUP)
            menu(TRUE);
        return 0;
    case REOPEN:
        showEditor();
        return 0;
    case WM_HOTKEY:
        if ((int)w == ID_PREF + shortcut)
            toggle();
        return 0;
    case WM_SETFOCUS:
        if (edit)
            SetFocus(edit);
        return 0;
    case WM_CTLCOLOREDIT: {
        HDC dc = (HDC)w;
        SetTextColor(dc, syntaxInk(fg));
        SetBkColor(dc, bg);
        return (LRESULT)paper;
    }
    case WM_SETTINGCHANGE:
        if (edit)
            appearance();
        return 0;
    case WM_DRAWITEM:
        paintButton((DRAWITEMSTRUCT *)l);
        return TRUE;
    case WM_ERASEBKGND:
        return TRUE;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(h, &ps);
        RECT r;
        GetClientRect(h, &r);
        FillRect(dc, &r, paper);
        r.top = r.bottom - unit(56);
        r.bottom = r.top + 1;
        HBRUSH line = CreateSolidBrush(border);
        FillRect(dc, &r, line);
        DeleteObject(line);
        EndPaint(h, &ps);
        return 0;
    }
    case WM_SIZE:
        if (w == SIZE_MINIMIZED)
            hideEditor();
        else
            layout();
        return 0;
    case WM_GETMINMAXINFO: {
        MINMAXINFO *limits = (MINMAXINFO *)l;
        limits->ptMinTrackSize.x = unit(420);
        limits->ptMinTrackSize.y = unit(240);
        return 0;
    }
    case WM_DPICHANGED: {
        dpi = HIWORD(w);
        RECT *r = (RECT *)l;
        SetWindowPos(h, NULL, r->left, r->top, r->right - r->left, r->bottom - r->top,
                     SWP_NOACTIVATE | SWP_NOZORDER);
        updateFonts();
        appearance();
        layout();
        return 0;
    }
    case WM_CLOSE:
        hideEditor();
        return 0;
    case WM_DESTROY:
        if (shortcut >= 0)
            UnregisterHotKey(h, ID_PREF + shortcut);
        Shell_NotifyIconW(NIM_DELETE, &tray);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE previous, LPWSTR args, int show) {
    (void)previous;
    (void)args;
    (void)show;
    HANDLE single = CreateMutexW(NULL, FALSE, L"Local\\QuillDock.Editor.1");
    if (single && GetLastError() == ERROR_ALREADY_EXISTS) {
        HWND other = FindWindowW(className, NULL);
        if (other) {
            DWORD pid = 0;
            GetWindowThreadProcessId(other, &pid);
            AllowSetForegroundWindow(pid);
            PostMessageW(other, REOPEN, 0, 0);
        }
        CloseHandle(single);
        return 0;
    }
    trayCreated = RegisterWindowMessageW(L"TaskbarCreated");
    WNDCLASSW wc = {0};
    wc.hInstance = instance;
    wc.lpszClassName = className;
    wc.lpfnWndProc = windowProc;
    wc.hCursor = LoadCursorW(NULL, IDC_ARROW);
    wc.hIcon = LoadIconW(instance, MAKEINTRESOURCEW(1));
    if (!RegisterClassW(&wc))
        return 1;
    dpi = GetDpiForSystem();
    RECT area;
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &area, 0);
    int width = unit(684), height = unit(448);
    if (width > area.right - area.left)
        width = area.right - area.left;
    if (height > area.bottom - area.top)
        height = area.bottom - area.top;
    HWND h = CreateWindowExW(WS_EX_TOPMOST, className, L"轻写", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                             (area.left + area.right - width) / 2, (area.top + area.bottom - height) / 2,
                             width, height, NULL, NULL, instance, NULL);
    if (!h) {
        MessageBoxW(NULL, L"编辑器创建失败。", L"轻写", MB_ICONERROR);
        return 1;
    }
    showEditor();
    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        if (msg.hwnd == edit && msg.message == WM_SYSKEYDOWN && msg.wParam == 'I' && down(VK_SHIFT) &&
            down(VK_MENU) && !down(VK_CONTROL)) {
            if (!composing && !(msg.lParam & (1L << 30)))
                addLineCursors();
            continue;
        }
        // Ctrl+M would otherwise translate to a stray carriage return.
        if (msg.hwnd == edit && msg.message == WM_KEYDOWN && !composing && down(VK_CONTROL) &&
            down(VK_SHIFT) && !down(VK_MENU)) {
            int op = msg.wParam == 'F'   ? QD_PRETTY
                     : msg.wParam == 'M' ? QD_COMPACT
                     : msg.wParam == 'K' ? QD_VALIDATE
                                         : -1;
            if (op >= 0) {
                if (!(msg.lParam & (1L << 30)))
                    processJSON(op);
                continue;
            }
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    clearSyntax();
    DeleteObject(fontUI);
    DeleteObject(fontText);
    DeleteObject(paper);
    if (single)
        CloseHandle(single);
    return 0;
}
