#!/usr/bin/env bash
# Runs the main functions one time and checks their results. Needs a release build.
# On a busy computer, `SLOW=2 bash tests/ui/smoke.sh` waits two times as long.
source "$(dirname "$0")/glint.sh"
bad=0
check() {
  for _ in 1 2 3 4 5 6 7 8; do
    if eval "$2"; then echo "ok    $1"; return; fi
    sleep 0.5
  done
  echo "FAIL  $1"; bad=1
  echo "      windows: $(wins | grep '"title"' | tr -d '\n' | tr -s ' ')"
}
sleep() { command sleep "$(awk "BEGIN { print $1 * ${SLOW:-1} }")"; }
files() { ls "$GLINT_DATA_DIR"/History/*/*."$1" 2>/dev/null | grep -v thumb; }
clip() { grep -c "test clipboard: $1" "$GLINT_DATA_DIR/glint.log" 2>/dev/null; }

fresh
g capture-area; sleep 1.5
check "the overlay opens" 'wins | grep -q "Glint Selection"'
drag "Glint Selection" 300 300 1500 1100; sleep 1.2
check "a screenshot is in the history" '[ "$(files png | wc -l)" = 1 ]'
check "the screenshot is on the clipboard" '[ "$(clip image)" = 1 ]'
check "the card appears" 'wins | grep -q "Glint Quick Access"'

# The buttons of the card. Each position is the center of one button.
C="Glint Quick Access"
click "$C" 115 64; sleep 0.5
check "the Copy button copies" '[ "$(clip image)" = 2 ]'
g capture-area; sleep 1; drag "Glint Selection" 300 300 900 700; sleep 1.2
click "$C" 210 21; sleep 0.8
check "the Pin button pins" 'wins | grep -q "Glint Pin"'
move "Glint Pin" 200 130; click "Glint Pin" 20 20; sleep 0.6
check "the close button of the pinned picture closes it" '! wins | grep -q "Glint Pin"'
g capture-area; sleep 1; drag "Glint Selection" 300 300 900 700; sleep 1.2
click "$C" 21 143; sleep 1.2
check "the Edit button opens the editor" 'wins | grep -q "Annotate"'
fresh
g capture-area; sleep 1; drag "Glint Selection" 300 300 900 700; sleep 1.2
mouse "$C" double 210 21; sleep 1
check "a double click on the Pin button makes one pin" '[ "$(wins | grep -c "Glint Pin")" = 1 ]'
fresh
g capture-area; sleep 1; drag "Glint Selection" 300 300 900 700; sleep 1.2
click "$C" 21 21; sleep 0.8
check "the Close button closes the card" '! wins | grep -q "$C"'

# The buttons of All-In-One and of the recording controls.
fresh
g all-in-one; sleep 1; click "Glint Selection" 1032 1282; sleep 1.5
check "the Fullscreen button captures the screen" '[ "$(files png | wc -l)" = 1 ]'
fresh
B="Glint Recording"
g "record?mode=video&x=300&y=200&width=640&height=360"; sleep 2
click "$B" 141 48; sleep 0.4; click "$B" 141 48; sleep 0.8
click "$B" 75 48; sleep 2
check "the Stop button ends the recording" '[ "$(files mp4 | wc -l)" = 1 ] && wins | grep -q "$C"'
mouse "$C" double 21 143; sleep 4
check "a double click on the Edit button opens one video editor" '[ "$(wins | grep -c "Video Editor")" = 1 ]'
key "Video Editor" Ctrl+W; sleep 0.8
g "record?mode=video&x=300&y=200&width=640&height=360"; sleep 2
click "$B" 217 48; sleep 1.5
check "the Discard button deletes the recording" '[ "$(files mp4 | wc -l)" = 1 ] && ! wins | grep -q "$B"'
fresh

g ocr; sleep 1; drag "Glint Selection" 560 850 1800 1140; sleep 1.5
check "text recognition reads the table" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -q "Tomas Eberle.tEthiopia Guji, 500 g.t€19.50"'

g "ocr?path=$HERE/screen/code.png"; sleep 2.5
check "text recognition reads code exactly" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -qF "    for word in text.split_whitespace() {\r\n        *map.entry(word).or_insert(0) += 1;"'
g "ocr?path=$HERE/screen/guide.png"; sleep 3
check "text recognition keeps prose and code blocks apart" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -qF "cd parcel\r\nThen write a function that calculates the price of a parcel:\r\nfn price(kg: f64, zone: u8) -> f64 {\r\n    if kg <= 0.0 || zone > 10 {\r\n        return 0.0;\r\n    }"'
g "ocr?path=$HERE/screen/page.png"
for _ in $(seq 1 24); do grep -q "14:56" "$GLINT_DATA_DIR/glint.log" && break; sleep 0.5; done
check "text recognition reads a long page to its end" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -qF "Mara · 14:56\r\nYellow espresso guji page list close board price team team. Friday guji espresso\r\nblend today meeting check guji morning report.\r\nTomas · 14:03\r\nCustomer send chart label check."'
g "ocr?path=$HERE/screen/percent.png"; sleep 2
check "text recognition reads percent values" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep "CPU 7% Memory 48% Disk 100%" | grep "Save 50% off today, 25% on" | grep -q "Order 5096 has"'
g "ocr?path=$HERE/screen/cells.png"; sleep 2
check "text recognition keeps a zero or a dash that is alone in a cell" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -qF "Berlin\t3\t0\t8\t48%\r\nHamburg\t0\t9\t7\t100%\r\nMunich\t1\t9\t0\t7.5%\r\nCologne\t4\t—\t3\t0%"'
g "ocr?path=$HERE/screen/digits.png"; sleep 2
check "text recognition keeps each digit of a table" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -qF "Bremen\t0\t0\t4\t6\t4\r\nHamburg\t5\t3\t9\t1\t7\r\nLeipzig\t9\t0\t4\t8\t1\r\nDresden\t0\t4\t6\t3\t6\r\nBerlin\t3\t0\t8\t2\t0\r\nMainz\t9\t2\t0\t0\t0"'
g "ocr?path=$HERE/screen/grid.png"; sleep 2
check "text recognition reads a table with grid lines and a calendar" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -F "Bremen\t7\t1\t4\t0\r\nHamburg\t9\t4\t7\t2\r\nLeipzig\t2\t8\t0\t5\r\nDresden\t6\t3\t1\t9" | grep -qF "Mo\tTu\tWe\tTh\tFr\tSa\tSu\r\n1\t2\r\n3\t4\t5\t6\t7\t8\t9\r\n10"'
g "pin?path=$(cygpath -w "$HERE/screen/code.png")"; sleep 1.2
check "a command can have a Windows path" 'wins | grep -q "Glint Pin"'
lock_pin() { move "Glint Pin" 200 130; sleep 0.4; click "Glint Pin" $(at "Glint Pin" "Lock: clicks go to the window below"); sleep 1; }
lock_pin; click "Glint Unlock" $(at "Glint Unlock" Unlock)
check "the button on a locked pin unlocks it" '! wins | grep -q "Glint Unlock" && wins | grep -q "Glint Pin"'
lock_pin; g pins-toggle
check "a hidden pin has no button" '! wins | grep -q "Glint Unlock"'
g pins-toggle
check "the button comes back together with the pin" 'wins | grep -q "Glint Unlock"'
move "Glint Unlock" $(at "Glint Unlock" Unlock); sleep 0.4; click "Glint Unlock" $(at "Glint Unlock" Close)
check "the close button on a locked pin closes it" '! wins | grep -q "Glint Unlock" && ! wins | grep -q "Glint Pin"'
check "a wrong command gives an exit code" '! g capture-everything 2> /dev/null && ! g "open?path=no-such-file.png" 2> /dev/null && g --version > /dev/null'
sleep 0.5
g "capture-area?x=99999&y=0&width=20&height=20"; sleep 0.5
check "an area outside the screen makes no capture" '[ "$(files png | wc -l)" = 0 ]'

g settings; sleep 1; key Settings Tab; key Settings Tab; controls Settings
check "the Tab key moves the focus" 'grep -q "\"focus\": *true" "$OUT/controls.json"'
key Settings Ctrl+W; sleep 0.5
check "Ctrl+W closes a window" '! wins | grep -q "Settings"'

g capture-area; sleep 1; drag "Glint Selection" 300 300 1500 1100; sleep 1.2
g annotate-last; sleep 1.2
key Annotate R; drag Annotate 200 200 400 300; key Annotate Ctrl+Shift+C; sleep 0.5
check "the editor copies its picture" '[ "$(clip image)" = 2 ]'
key Annotate T; click Annotate 500 300; text Annotate "Hello"; key Annotate Esc
key Annotate Ctrl+Shift+C; sleep 0.5
check "the shortcuts operate after text input" '[ "$(clip image)" = 3 ]'
click Annotate $(at Annotate "Resize Image"); sleep 0.4
click Annotate $(at Annotate Width); key Annotate Ctrl+A; text Annotate 600; key Annotate Enter; sleep 0.4
key Annotate R; drag Annotate 420 380 520 440; key Annotate Ctrl+C; sleep 0.6
check "Ctrl+C copies the picture after the input of a size" '[ "$(clip image)" = 4 ] && wins | grep -q Annotate'
fresh

g "record?mode=video&x=300&y=200&width=1280&height=720"; sleep 3; g record-stop; sleep 2
check "a video is in the history" '[ "$(files mp4 | wc -l)" = 1 ]'
g "record?mode=gif&x=300&y=200&width=640&height=360"; sleep 2; g record-stop; sleep 2
check "a GIF is in the history" '[ "$(files gif | wc -l)" = 1 ]'
g "record?mode=studio&x=300&y=200&width=1280&height=720"; sleep 2
for k in s e c r e t; do rec_key $k; done; rec_key Ctrl+S; sleep 0.3; g record-stop; sleep 3
check "the video editor opens" 'wins | grep -q "Video Editor"'
check "Studio Mode stores shortcuts but no typed text" 'cat "$GLINT_DATA_DIR"/History/*/studio/events.json | grep -qE "\"keys\": *\[\]" && cat "$GLINT_DATA_DIR"/History/*/studio/events.json | tr -d " \n" | grep -qF "[\"Ctrl\",\"S\"]" && ! cat "$GLINT_DATA_DIR"/History/*/studio/events.json | tr -d " \n" | grep -qE "\[\"[secrt]\"\]"'

clip_end() { cat "$GLINT_DATA_DIR"/History/*/studio/project.json | tr -d ' \n' | grep -oE '"clips":\[\{"a":[0-9.]+,"b":[0-9.]+' | grep -oE '[0-9.]+$'; }
mouse "Video Editor" down 1212 760 "" 0; mouse "Video Editor" move 900 760; mouse "Video Editor" move 620 760; mouse "Video Editor" up 620 760; sleep 1
M=$(clip_end); key "Video Editor" Ctrl+Z; sleep 1.5
check "the edge of a clip follows the pointer exactly" 'awk "BEGIN { k = ${M:-0} / $(clip_end); exit !(k > 0.49 && k < 0.51) }"'

cp "$(files mp4 | head -1)" "$OUT/outside.mp4"; g "open?path=$OUT/outside.mp4"; sleep 2.5
check "an opened video is in the history" 'files mp4 | grep -q "outside.mp4"'

g "capture-area?x=100&y=100&width=1200&height=800&action=annotate"; sleep 1.8
key Annotate T; click Annotate 560 300; text Annotate "A long sentence that does not fit into the space up to the right edge"; sleep 0.3
key Annotate Esc; key Annotate Ctrl+S; sleep 1
check "a long text continues on the next line" 'cat "$GLINT_DATA_DIR"/History/*/edit.glint | grep -qa "\"limit\""'
fresh '{"welcomed":true,"sounds":false,"tool":"highlight"}'
g "open?path=$HERE/screen/desk.png"; sleep 1.5
drag Annotate 462 229 540 231; sleep 1.5; key Annotate Ctrl+C; sleep 1.5
check "the highlighter snaps to the text" 'cat "$GLINT_DATA_DIR"/History/*/edit.glint | tr -d " \n" | grep -qa "\"bars\":\[{"'

g "open?path=$HERE/screen/desk.png"; sleep 1.5; key Annotate A; sleep 0.3; set -- $(at Annotate Color)
controls Annotate; A=$(grep -c '"name"' "$OUT/controls.json"); click Annotate $(($1 + 16)) "$2"; sleep 0.4
controls Annotate; B=$(grep -c '"name"' "$OUT/controls.json")
check "the arrow of an option button opens the options" '[ "$B" -gt "$((A + 5))" ]'

# The end of the program with changes in an editor.
fresh
g "capture-area?x=100&y=100&width=1200&height=800&action=annotate"; sleep 1.8
key Annotate R; drag Annotate 200 200 400 300; g quit; sleep 0.8
controls Annotate
check "Quit asks about changes in an editor" 'grep -q "\"name\": \"Discard\"" "$OUT/controls.json"'
click Annotate $(at Annotate Cancel); sleep 0.4; g "quit?ask=0"; sleep 1.5
check "a forced end stores the changes" 'ls "$GLINT_DATA_DIR"/History/*/edit.glint > /dev/null 2>&1'

# A screen with a large scale has little space for the windows.
cp "$HERE/screen/desk.png" "$OUT/low.png"; echo '{"scale":3,"windows":[]}' > "$OUT/low.png.json"
DESK=$GLINT_FAKE_SCREEN; quit; export GLINT_FAKE_SCREEN="$OUT/low.png"; fresh
g "capture-area?x=100&y=100&width=1200&height=800&action=annotate"; sleep 1.8
check "the editor opens on a screen with little space" 'wins | grep -q "Annotate"'
quit; export GLINT_FAKE_SCREEN="$DESK"

# An error stops the recording, but the file stays.
fresh
g "record?mode=video&x=300&y=200&width=640&height=360"; sleep 2.5; t "do=rec-fail"; sleep 2
check "a recording stays after an error" '[ "$(files mp4 | wc -l)" = 1 ] && wins | grep -q "Glint Quick Access"'

# A recording continues to exist when its process ends without a warning.
fresh
g "record?mode=video&x=300&y=200&width=640&height=360"; sleep 3
crash
g warm; sleep 2.5
check "an interrupted recording is restored" '[ "$(files mp4 | wc -l)" = 1 ] && wins | grep -q "Glint Quick Access"'
# On a slow computer, the stop can come after the end of the countdown. The recording is then
# correct, and the step starts again.
for _ in 1 2 3 4 5; do
  fresh '{"welcomed":true,"sounds":false,"rec_countdown":true}'
  g warm; sleep 1.5
  g "record?mode=video&x=300&y=200&width=640&height=360"; sleep 0.5; g record-stop; sleep 1.5
  [ -z "$(files mp4)" ] && break
done
check "a stop during the countdown leaves no window" '! wins | grep -q "title"'

# A new program file replaces an older one. The test instance has its own program folder. The copy
# with the version 1.0.0 is the same program with another version in the file properties.
fresh
APP="$GLINT_DATA_DIR/Programs/Glint"; mkdir -p "$APP" "$OUT/new"
old_copy() { perl -0777 -pe 's/(\xBD\x04\xEF\xFE.{4}).{8}/$1\x00\x00\x01\x00\x00\x00\x00\x00/s' "$G" > "$1"; }
runs() { powershell.exe -NoProfile -Command "(Get-Process glint -ErrorAction SilentlyContinue).Path" | tr -d '\r' | tr '\\A-Z' '/a-z' | grep -cF "$(cygpath -m "$1" | tr A-Z a-z)"; }
old_copy "$APP/glint.exe"; cp "$G" "$OUT/new/glint.exe"
"$APP/glint.exe" & sleep 1.5
"$OUT/new/glint.exe" & sleep 1.5
check "a newer file asks before it replaces the installed program" 'grep -q "Update Glint to version .* You have version 1.0.0 now" "$GLINT_DATA_DIR/glint.log"'
check "without a yes, the old program stays" '! cmp -s "$G" "$APP/glint.exe" && [ "$(runs "$APP/glint.exe")" -gt 0 ]'
GLINT_ANSWER=yes "$OUT/new/glint.exe" & sleep 2
check "the update replaces the program and starts it" 'cmp -s "$G" "$APP/glint.exe" && [ "$(runs "$APP/glint.exe")" -gt 0 ] && [ "$(runs "$OUT/new/glint.exe")" = 0 ]'
N=$(grep -c "Update Glint" "$GLINT_DATA_DIR/glint.log")
"$OUT/new/glint.exe" & sleep 2
check "a file with the same version opens the installed program" 'wins | grep -q "Settings" && [ "$(runs "$OUT/new/glint.exe")" = 0 ] && [ "$(grep -c "Update Glint" "$GLINT_DATA_DIR/glint.log")" = "$N" ]'
quit; rm -rf "${APP:?}"; old_copy "$OUT/new/old.exe"
"$OUT/new/old.exe" & sleep 1.5
GLINT_ANSWER=yes "$OUT/new/glint.exe" & sleep 2
check "the update also replaces a running program that is not installed" '[ "$(runs "$OUT/new/old.exe")" = 0 ] && [ "$(runs "$OUT/new/glint.exe")" -gt 0 ] && [ ! -e "$APP/glint.exe" ]'
quit; rm -rf "${OUT:?}/new"

check "no error is in the log" '! grep -qiE "panic|failed|error" "$GLINT_DATA_DIR/glint.log"'
quit
exit $bad
