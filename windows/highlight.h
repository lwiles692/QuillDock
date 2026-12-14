#ifndef QUILLDOCK_HIGHLIGHT_H
#define QUILLDOCK_HIGHLIGHT_H
#include <windows.h>
#include "../syntax/syntax.h"

void queueSyntax(HWND edit);
void refreshSyntax(HWND edit, int mode);
void clearSyntax(void);
void colorVisibleText(HWND edit, WNDPROC baseProc, HFONT font, BOOL dark);
COLORREF syntaxInk(COLORREF normal);
#define SYNTAX_TIMER 17
#endif
