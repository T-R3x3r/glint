#!/usr/bin/env bash
# Takes the pictures of the page with all features. It has the same variables as pictures.sh.
#
#   SHOTS=folder DESK=file PLAYWRIGHT=folder bash site/art/features.sh [name ...]
#   names: tools editor capture scroll menu history pins settings record background squares

SITE="$(cd "$(dirname "$0")/.." && pwd -W)"
SHOTS="${SHOTS:?}"
export OUT="$(cygpath -m "$SHOTS")" GLINT_DATA_DIR="$(cygpath -m "$SHOTS")/data"
export GLINT_FAKE_SCREEN="${DESK:?}"
source "$SITE/../tests/ui/glint.sh"
LIST="$*"
wanted() { [ -z "$LIST" ] || [[ " $LIST " == *" $1 "* ]]; }
# Moves the pointer in small steps, because the controls react to a movement.
rest() { for i in 1 2 3 4 5; do move "$1" $(($2 + i)) "$3"; done; sleep 0.4; }
press() { click "$1" $(at "$1" "$2"); sleep "${3:-0.5}"; }
start() { fresh "{\"welcomed\":true,\"sounds\":false,\"theme\":\"$1\"$2}"; }
size() { wins > /dev/null; python "$SITE/art/size.py" "$OUT/windows.json" "$1" "$2" "$3"; sleep 1.2; }
# The number of a window with this exact title and, if given, this width in pixels.
window() { wins > /dev/null; python -c '
import json, sys
print([x["handle"] for x in json.load(open(sys.argv[1])) if x["title"] == sys.argv[2] and (len(sys.argv) < 4 or round(x["w"]) == int(sys.argv[3]))][0])' "$OUT/windows.json" "$@"; }
W=Annotate

if wanted tools; then
  node "$SITE/art/page.cjs" "${PLAYWRIGHT:?}" samples.html 1.5 1440 "$OUT/Samples.png"
  start light; g "open?path=$OUT/Samples.png"; sleep 3; size $W 2560 1400
  # At this size the zoom is 100 %. One unit is one CSS pixel of samples.html, which starts at X, Y.
  X=126; Y=134
  d() { drag $W $((X + $1)) $((Y + $2)) $((X + $3)) $((Y + $4)); }
  c() { click $W $((X + $1)) $((Y + $2)); }
  tool() { press $W "$1" 0.3; TOOL=$1; }
  # Changes the option of the tool. Without the Escape key, the last object would change too.
  option() { key $W Escape; press $W "$TOOL" 0.2; press $W "$1" 0.4; press $W "$2" 0.3; press $W "$TOOL" 0.2; }
  write() { c "$1" "$2"; text $W "$3"; sleep 0.2; key $W Escape; key $W Escape; press $W Text 0.2; }
  # Draws along a list of points: stroke "x,y x,y ..."
  stroke() {
    local first=1 p
    for p in $1; do
      [ $first = 1 ] && mouse $W down $((X + ${p%,*})) $((Y + ${p#*,})) "" 0
      first=0; mouse $W move $((X + ${p%,*})) $((Y + ${p#*,})) "" 0
    done
    mouse $W up $((X + ${p%,*})) $((Y + ${p#*,})) "" 0.3
  }
  tool Arrow
  option "Arrow Style" Classic; d 40 92 150 44; option "Arrow Style" Tapered; d 208 92 318 44
  option "Arrow Style" Solid; d 40 182 150 134; option "Arrow Style" Double; d 208 182 318 134
  option "Arrow Style" Classic; d 1182 546 1282 598; d 1232 572 1250 540
  tool Text
  option "Text Style" Outline; write 390 38 "Look here"; option "Text Style" "Filled Box"; write 566 38 "New price"
  option "Text Style" "Light Box"; write 390 97 "Before"; option "Text Style" Handwriting; write 540 93 "much better"
  option "Text Style" Monospace; write 390 156 "build 2.3.0"; option "Text Style" Serif; write 580 156 "Chapter 1"
  tool Counter; c 776 50; c 776 110; c 776 170
  tool Highlighter; d 1250 45 1400 45; d 1224 108 1398 108
  tool Rectangle; d 20 244 182 416
  tool Ellipse; d 584 324 636 370
  tool Line; d 764 346 868 332
  tool Pencil
  stroke "$(python -c '
from math import cos, pi, sin
for i in range(41):
    t = pi + 0.12 + i * (2 * pi - 0.2) / 40
    print(f"{round(1190 + 70.4 * sin(t) ** 3)},{round(322 - 4.4 * (13 * cos(t) - 5 * cos(2 * t) - 2 * cos(3 * t) - cos(4 * t)))}", end=" ")')"
  stroke "$(python -c '
from math import sin
for i in range(30):
    print(f"{1290 + 4 * i},{round(330 + 26 * sin(i * 0.62) * (1 - i / 50))}", end=" ")')"
  tool "Pixelate . Blur"
  option "Type and Intensity" Pixelate; d 226 468 334 552; option "Type and Intensity" "Smooth Blur"; d 336 636 224 556
  option "Type and Intensity" "Black Out"; d 550 474 692 506; d 646 596 692 626
  press $W Select; c -30 -20; sleep 0.4; snap $W tools
  # The spotlight makes all other samples dark, thus it has its own picture.
  tool Spotlight; d 768 478 1032 620; press $W Select; c -30 -20; sleep 0.4; snap $W tools-spotlight; echo tools
fi
if wanted editor; then
  node "$SITE/art/window.cjs" "${PLAYWRIGHT:?}" "$OUT/Orders.png"
  for theme in dark light; do
    start $theme; g "open?path=$OUT/Orders.png"; sleep 2.5; size $W 2100 1400
    key $W B; sleep 0.6; press $W "Gradient 1" 1; press $W Background 1.5
    press $W Rectangle 0.3; drag $W 895 280 1137 385
    press $W Arrow 0.3; press $W "Arrow Style" 0.4; press $W Tapered 0.3; press $W Arrow 0.2; drag $W 926 540 824 462
    press $W Text 0.3; press $W "Text Style" 0.4; press $W "Filled Box" 0.3; press $W Text 0.2
    click $W 934 528; text $W "Best day so far"; sleep 0.2; key $W Escape; key $W Escape
    press $W "Pixelate . Blur" 0.3; drag $W 500 622 592 710
    press $W Counter 0.3; click $W 1100 637; click $W 1100 667; click $W 1100 696
    press $W Highlighter 0.3; drag $W 675 360 746 360
    press $W Select 0.3; click $W 60 300; rest $W 1250 800; snap $W "editor-$theme"; echo "editor $theme"
  done
fi
if wanted capture; then
  start dark ',"crosshair":"on","magnifier":true'
  g capture-area; sleep 1.5; rest "Glint Selection" 1244 690; scene magnifier; key "Glint Selection" Escape; sleep 0.5
  g capture-window; sleep 1.5; rest "Glint Selection" 2200 1200; click "Glint Selection" 2200 1200; sleep 2.5
  cp "$GLINT_DATA_DIR"/History/*/Glint*.png "$OUT/window-result.png"
  g "capture-area?x=560&y=230&width=1200&height=660"; sleep 1.8
  rest "Quick Access" 105 20; key "Quick Access" Space; sleep 1.5; scene look; echo capture
fi
if wanted scroll; then
  quit
  node "$SITE/art/page.cjs" "${PLAYWRIGHT:?}" chat.html 1.5 560 "$OUT/chat.png"
  export GLINT_FAKE_SCROLL="$OUT/chat.png"
  start dark; g "scrolling?x=1800&y=450&width=840&height=800"; sleep 2
  for _ in $(seq 1 24); do t "do=scroll&y=68" 0.25; done
  sleep 1; scene scroll; quit; unset GLINT_FAKE_SCROLL; echo scroll
fi
if wanted menu; then
  start dark; g "capture-area?x=560&y=130&width=1230&height=760"; sleep 1.6
  mouse "Quick Access" rclick 120 70; sleep 0.8; scene menu; echo menu
fi
if wanted history; then
  start dark
  for a in "x=225&y=135&width=1695&height=1200" "x=560&y=340&width=440&height=182" "x=1800&y=390&width=840&height=990" \
    "x=560&y=910&width=1230&height=220" "x=560&y=530&width=1230&height=360" "x=1010&y=340&width=430&height=182" \
    "x=1800&y=0&width=1000&height=640" "x=560&y=230&width=1230&height=660" "x=1810&y=470&width=820&height=420"; do
    g "capture-area?$a&action=copy"; sleep 1.3
  done
  g history; sleep 1.2; for _ in 1 2 3 4; do key "Glint History" Right; sleep 0.3; done
  sleep 0.6; scene history; echo history
fi
if wanted pins; then
  # The keys move a pin by ten pixels: walk <window> <key> <times>
  walk() { local i; for i in $(seq 1 "$3"); do key "$1" "Shift+$2"; done; }
  start dark
  g "capture-area?x=560&y=530&width=1230&height=360&action=pin"; sleep 1.2; A=$(window "Glint Pin" 1230)
  walk "$A" Right 102; walk "$A" Down 59
  g "capture-area?x=1010&y=340&width=430&height=182&action=pin"; sleep 1.2; B=$(window "Glint Pin" 430)
  walk "$B" Right 112; walk "$B" Up 26
  for _ in 1 2 3 4; do t "do=mouse&win=$B&ev=wheel&x=100&y=60&dy=-1"; done
  mouse "$B" leave 0 0; sleep 2.5; rest "$A" 380 120; sleep 0.5; scene pins; echo pins
fi
if wanted settings; then
  for theme in dark light; do
    start $theme; g "settings?page=shortcuts"; sleep 1.2; snap Settings "shortcuts-$theme"
    g "settings?page=general"; sleep 0.8; size Settings 1410 2000; snap Settings "general-$theme"; echo "settings $theme"
  done
fi
if wanted record; then
  start dark ',"rec_mic":"test","rec_camera":"test","rec_sys_audio":true,"rec_keys":true'
  g record; sleep 1.5; drag "Glint Selection" 560 340 1788 1130; sleep 0.5; rest "Glint Selection" 1000 800; scene record; echo record
fi
if wanted background; then
  node "$SITE/art/window.cjs" "${PLAYWRIGHT:?}" "$OUT/Orders.png"
  for theme in dark light; do
    start $theme; g "open?path=$OUT/Orders.png"; sleep 2.5; size $W 2100 1400
    key $W V; click $W 1200 300; key $W B; sleep 0.8; press $W "Gradient 9" 1; rest $W 1000 400; snap $W "background-$theme"; echo "background $theme"
  done
fi
if wanted squares; then
  node "$SITE/art/page.cjs" "${PLAYWRIGHT:?}" desk.html 2.5 1920 .chat "$OUT/Chat.png" .k "$OUT/Revenue.png" .ch "$OUT/Chart.png"
  square() {
    start light; g "open?path=$OUT/$1.png"; sleep 2.5; size $W 2100 1400
    key $W V; key $W B; sleep 0.8; press $W "$2" 0.8; press $W "Ratio or size" 1; press "$(window Glint)" "1:1" 1
    key $W Ctrl+S; sleep 2; cp "$GLINT_DATA_DIR/History"/*/"$1.png" "$OUT/square-$1.png"; echo "square $1"
  }
  square Chat "Gradient 2"; square Revenue "Gradient 7"; square Chart "Gradient 4"
fi
quit
