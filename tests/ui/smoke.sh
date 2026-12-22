#!/usr/bin/env bash
# Runs the main functions one time and checks their results. Needs a release build.
source "$(dirname "$0")/glint.sh"
bad=0
check() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; bad=1; fi; }
files() { ls "$GLINT_DATA_DIR"/History/*/*."$1" 2>/dev/null | grep -v thumb; }
clip() { grep -c "test clipboard: $1" "$GLINT_DATA_DIR/glint.log" 2>/dev/null; }

fresh
g capture-area; sleep 1.5
check "the overlay opens" 'wins | grep -q "Glint Selection"'
drag "Glint Selection" 300 300 1500 1100; sleep 1.2
check "a screenshot is in the history" '[ "$(files png | wc -l)" = 1 ]'
check "the screenshot is on the clipboard" '[ "$(clip image)" = 1 ]'
check "the card appears" 'wins | grep -q "Glint Quick Access"'

g ocr; sleep 1; drag "Glint Selection" 560 850 1800 1140; sleep 1.5
check "text recognition reads the table" 'grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | grep -q "Tomas Eberle.tEthiopia Guji, 500 g.t€19.50"'

g annotate-last; sleep 1.2
key Annotate R; drag Annotate 200 200 400 300; key Annotate Ctrl+Shift+C; sleep 0.5
check "the editor copies its picture" '[ "$(clip image)" = 2 ]'
fresh

g "record?mode=video&x=300&y=200&width=1280&height=720"; sleep 3; g record-stop; sleep 2
check "a video is in the history" '[ "$(files mp4 | wc -l)" = 1 ]'
g "record?mode=gif&x=300&y=200&width=640&height=360"; sleep 2; g record-stop; sleep 2
check "a GIF is in the history" '[ "$(files gif | wc -l)" = 1 ]'
g "record?mode=studio&x=300&y=200&width=1280&height=720"; sleep 2; g record-stop; sleep 3
check "the video editor opens" 'wins | grep -q "Video Editor"'
check "no error is in the log" '! grep -qiE "panic|failed|error" "$GLINT_DATA_DIR/glint.log"'
quit
exit $bad
