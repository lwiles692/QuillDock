@echo off
setlocal
cd /d "%~dp0.."
if not exist dist mkdir dist
if not exist .build mkdir .build
set "ARCH=%VSCMD_ARG_TGT_ARCH%"
if not defined ARCH set ARCH=x64
pushd windows
rc /nologo /fo ..\.build\quill.res quill.rc
if errorlevel 1 exit /b 1
popd
cl /nologo /std:c17 /utf-8 /O2 /MT /W4 windows\main.c windows\highlight.c syntax\syntax.c syntax\json.c syntax\edit.c .build\quill.res /Fo.build\ /Fe:dist\QuillDock-%ARCH%.exe /link /SUBSYSTEM:WINDOWS /MANIFEST:NO user32.lib gdi32.lib shell32.lib advapi32.lib dwmapi.lib
exit /b %errorlevel%
