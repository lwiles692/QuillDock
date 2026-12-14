#include "highlight.h"
#include <stdlib.h>

static uint8_t *styles;
static int length;
static int ink;
static BOOL night;

void clearSyntax(void) {
    free(styles);
    styles = NULL;
    length = 0;
}

void queueSyntax(HWND edit) {
    length = 0;
    SetTimer(edit, SYNTAX_TIMER, 45, NULL);
}

void refreshSyntax(HWND edit, int mode) {
    KillTimer(edit, SYNTAX_TIMER);
    clearSyntax();
    InvalidateRect(edit, NULL, FALSE);
    int size = GetWindowTextLengthW(edit);
    if (size <= 0 || size > 0x3fffffff || mode == QD_PLAIN)
        return;
    WCHAR *data = malloc(((size_t)size + 1) * sizeof(WCHAR));
    if (!data)
        return;
    if (GetWindowTextW(edit, data, size + 1) == size) {
        styles = malloc((size_t)size);
        if (styles) {
            length = size;
            qd_highlight((const uint16_t *)data, (size_t)size, styles, mode);
        }
    }
    free(data);
}

COLORREF syntaxInk(COLORREF normal) {
    if (!ink)
        return normal;
    uint32_t c = qd_rgb(ink, night);
    return RGB(c >> 16, c >> 8, c);
}

// Use EDIT's own character positions and its own painting code. Native line wrap,
// font fallback, tabs, selection and cursor continue to use one layout.
static BOOL visibleRegions(HWND edit, int height, RECT box, HRGN regions[]) {
    int first = (int)SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
    int rows = box.bottom / height + 3;
    BOOL any = FALSE;
    int start = (int)SendMessageW(edit, EM_LINEINDEX, first, 0);
    DWORD selStart = 0, selEnd = 0;
    SendMessageW(edit, EM_GETSEL, (WPARAM)&selStart, (LPARAM)&selEnd);
    for (int line = first; line < first + rows && start >= 0 && start < length; line++) {
        int next = (int)SendMessageW(edit, EM_LINEINDEX, line + 1, 0);
        int end = next < 0 || next > length ? length : next;
        for (int i = start; i < end;) {
            int a = i, kind = styles[i++];
            while (i < end && styles[i] == kind)
                i++;
            if (!kind)
                continue;
            int left = a;
            while (left < i) {
                int right = i;
                if (selStart < selEnd && (DWORD)left < selEnd && (DWORD)right > selStart) {
                    if ((DWORD)left >= selStart) {
                        left = (int)selEnd;
                        continue;
                    }
                    right = (int)selStart;
                }
                LRESULT from = SendMessageW(edit, EM_POSFROMCHAR, (WPARAM)left, 0);
                LRESULT to = right < end ? SendMessageW(edit, EM_POSFROMCHAR, (WPARAM)right, 0) : -1;
                left = right;
                if (from == -1)
                    continue;
                int x = (short)LOWORD(from), y = (short)HIWORD(from);
                int finish = to == -1 ? box.right : (short)LOWORD(to);
                if (y >= box.bottom || y + height <= 0 || finish <= x)
                    continue;
                HRGN piece = CreateRectRgn(x, y, finish, y + height);
                if (!piece)
                    continue;
                if (!regions[kind])
                    regions[kind] = piece;
                else {
                    CombineRgn(regions[kind], regions[kind], piece, RGN_OR);
                    DeleteObject(piece);
                }
                any = TRUE;
            }
        }
        start = next;
    }
    return any;
}

void colorVisibleText(HWND edit, WNDPROC baseProc, HFONT font, BOOL dark) {
    if (!length || !styles || ink)
        return;
    RECT rect;
    GetClientRect(edit, &rect);
    if (rect.right < 1 || rect.bottom < 1)
        return;
    HDC target = GetDC(edit);
    if (!target)
        return;
    int saved = SaveDC(target);
    SelectObject(target, font);
    TEXTMETRICW tm;
    HRGN regions[QD_STYLES] = {0};
    if (saved && GetTextMetricsW(target, &tm) && tm.tmHeight > 0 &&
        visibleRegions(edit, tm.tmHeight, rect, regions)) {
        HDC buffer = CreateCompatibleDC(target);
        HBITMAP layer = CreateCompatibleBitmap(target, rect.right, rect.bottom);
        if (buffer && layer) {
            HBITMAP old = SelectObject(buffer, layer);
            HideCaret(edit);
            BitBlt(buffer, 0, 0, rect.right, rect.bottom, target, 0, 0, SRCCOPY);
            night = dark;
            for (int kind = 1; kind < QD_STYLES; kind++) {
                if (!regions[kind])
                    continue;
                ink = kind;
                int state = SaveDC(buffer);
                CallWindowProcW(baseProc, edit, WM_PRINTCLIENT, (WPARAM)buffer, PRF_CLIENT | PRF_ERASEBKGND);
                if (state)
                    RestoreDC(buffer, state);
                ink = 0;
                if (SelectClipRgn(target, regions[kind]) != ERROR)
                    BitBlt(target, 0, 0, rect.right, rect.bottom, buffer, 0, 0, SRCCOPY);
            }
            ShowCaret(edit);
            SelectObject(buffer, old);
        }
        if (layer)
            DeleteObject(layer);
        if (buffer)
            DeleteDC(buffer);
    }
    for (int kind = 1; kind < QD_STYLES; kind++)
        if (regions[kind])
            DeleteObject(regions[kind]);
    if (saved)
        RestoreDC(target, saved);
    ReleaseDC(edit, target);
}
