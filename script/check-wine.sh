#!/bin/bash
set -euo pipefail
# Only run on a disposable Xvfb desktop with a fresh app and clipboard.
: "${QUILLDOCK_TEST_DISPLAY:?Set this to a disposable test display, e.g. :99}"
export DISPLAY="$QUILLDOCK_TEST_DISPLAY"
output=$(mktemp -d)
cd "$output"
python3 - <<'DATA'
from pathlib import Path
Path('sample').write_text('测试中文 & English\n\n1. CLI --check\n2. 输入文本\n\n最后一行。')
Path('large').write_text("中文 🧑‍💻  -- File A\n\tx = 5\n"*6500)
Path('longline').write_text("Long-line/数字/9876/ "*4000)
DATA
export LANG=C.UTF-8
key(){ xdotool key --delay 85 "$1"; sleep .26; }
visible(){ xdotool search --onlyvisible --name . getwindowname %@ | grep -q '^轻写$'; }
focused(){ test "$(xdotool getwindowfocus getwindowname)" = 轻写; }
expect_show(){ visible && focused || { echo 'expected focus'; exit 1; }; echo "PASS visible and focused"; }
expect_hidden(){
  for i in {1..80}; do
    if ! visible; then echo "PASS hidden"; return; fi
    sleep .15
  done
  echo "expected hidden"; exit 1
}
readclip(){ timeout 6 xclip -out -selection clipboard > actual; }
expect_show
key ctrl+a
xdotool type --delay 45 'test-one'
key Return
xdotool type --delay 45 'test-two'
key ctrl+Home
key shift+Right
key ctrl+Return
expect_hidden
readclip
printf 'test-one\ntest-two' > expected
cmp expected actual
echo "PASS Ctrl + Enter returns the entire text regardless of selection"
key ctrl+shift+space
expect_show
key ctrl+End
xdotool type --delay 45 ' extra'
key Escape
expect_hidden
readclip
cmp expected actual
echo "PASS Escape leaves clipboard intact"
key ctrl+shift+space
expect_show
key ctrl+Return
expect_hidden
readclip
printf ' extra' >> expected
cmp expected actual
echo "PASS memory retained"
key ctrl+shift+space
expect_show
key ctrl+a
xclip -in -selection clipboard < large
sleep .45
key ctrl+v
sleep 1.2
key ctrl+End
xdotool type --delay 70 ' END.'
key ctrl+Return
expect_hidden
readclip
cat large > expected
printf ' END.' >> expected
wc -c actual expected
cmp expected actual
echo "PASS large Unicode round trip"
key ctrl+shift+space
expect_show
key ctrl+a
xclip -in -selection clipboard < sample
sleep .35
key ctrl+v
key ctrl+Home
key ctrl+shift+space
expect_hidden
key ctrl+shift+space
expect_show
echo "PASS global shortcut toggles in both directions"
capture(){ timeout 5 xclip -out -selection clipboard > readback; }
key ctrl+a
xdotool type --delay 35 "replaced"
key ctrl+z
key ctrl+a
key ctrl+c
sleep .25
capture
cmp readback sample
echo "PASS undo over selected text"
key ctrl+a
xclip -in -selection clipboard < longline
sleep .4
key ctrl+v
sleep .55
key ctrl+End
xdotool type " ok"
key ctrl+Return
expect_hidden
capture
cat longline > expected2; printf ' ok' >> expected2
wc -c readback expected2
cmp readback expected2
echo 'PASS single long line'
key ctrl+shift+space
key ctrl+a
xclip -in -selection clipboard < sample
sleep .45
key ctrl+v
key ctrl+Home

# Verify both visible color pixels and what actually reaches the clipboard.
cat > mixed <<'CODE'
请检查以下两段代码。

```ts
const total = sum(1, 2); // comment
```

```python
print("总计", 42)
```
CODE
expect_show
key ctrl+a
xclip -in -selection clipboard < mixed
sleep .4
key ctrl+v
key ctrl+Home
colors(){
  import -window "$(xdotool getactivewindow)" "$1.png"
  convert "$1.png" -format %c histogram:info:- > "$1.colors"
}
colors auto
for rgb in 9232A7 087047 1D55B2 647285 AF4A0D 674BB9; do
  grep -qi "#$rgb" auto.colors || { echo "Missing syntax color $rgb"; exit 1; }
done
key ctrl+shift+l
key Home
key Down
key Return
colors plain
if grep -qiE '#(9232A7|087047|1D55B2|647285|AF4A0D|674BB9)' plain.colors; then
  echo "Plain text mode kept syntax colors"
  exit 1
fi
key ctrl+shift+l
key Home
key Return
colors restored
grep -qi '#9232A7' restored.colors
key ctrl+Return
expect_hidden
readclip
cmp mixed actual
echo "PASS automatic colors, plain mode, re-enable and unchanged clipboard text"

# The previous test left the editor hidden.
key ctrl+shift+space
expect_show
printf '%s' '{"id":9007199254740993,"id":"😀\u0041"}' > compact
printf '{\n  "id": 9007199254740993,\n  "id": "😀\\u0041"\n}' > pretty
replace(){
  key ctrl+a
  xclip -in -selection clipboard < "$1"
  sleep .35
  key ctrl+v
}
compare(){
  key ctrl+a
  key ctrl+c
  readclip
  cmp "$1" actual
}
replace compact
key ctrl+shift+f
compare pretty
key ctrl+z
compare compact
echo "PASS two-space formatting and undo"
printf '%s' '前言[1, 2]后' > body
replace body
key ctrl+Home
key Right
key Right
for i in {1..6}; do key shift+Right; done
key ctrl+shift+m
key ctrl+c
readclip
printf '%s' '[1,2]' > expected
cmp expected actual
key ctrl+shift+k
xdotool getwindowfocus getwindowname | grep '校验通过'
printf '%s' '前言[1,2]后' > expected
compare expected
key ctrl+z
compare body
echo "PASS compact selection only, validate and undo"
printf '{\n  "x":1,\n}' > broken
replace broken
key ctrl+shift+f
xdotool getwindowfocus getwindowname | grep '第 3 行.*第 1 列'
compare broken
echo "PASS JSON error position and unchanged input"

# Tab indentation and cursors on every selected line end.
key ctrl+a
xdotool type --delay 35 'one'
key Return
xdotool type --delay 35 'two'
key Return
xdotool type --delay 35 'three'
key ctrl+a
key Tab
key ctrl+a
key ctrl+c
readclip
printf '  one\n  two\n  three' > expected
cmp expected actual
echo "PASS Tab indents selected lines"
key ctrl+a
key shift+Tab
key ctrl+a
key ctrl+c
readclip
printf 'one\ntwo\nthree' > expected
cmp expected actual
echo "PASS Shift + Tab outdents selected lines"
key ctrl+a
key alt+shift+i
xdotool type --delay 35 '!'
key ctrl+a
key ctrl+c
readclip
printf 'one!\ntwo!\nthree!' > expected
cmp expected actual
echo "PASS Alt + Shift + I edits every selected line end"
key ctrl+a
key alt+shift+i
key Left
xdotool type --delay 35 '?'
key ctrl+a
key ctrl+c
readclip
printf 'one?!\ntwo?!\nthree?!' > expected
cmp expected actual
echo "PASS arrow keys move every cursor and keep multi-line editing"

echo "All Windows checks passed"; echo "$output"
