#!/usr/bin/env bash
# Takes the pictures of the website with the real app on the synthetic desktop. Needs a release
# build. The pictures go to the folder $SHOTS as PNG files in the full size. $DESK is a picture of
# desk.html with 2880 x 1620 pixels, and $PLAYWRIGHT is the folder of the npm package.
#
#   SHOTS=folder DESK=file PLAYWRIGHT=folder bash site/art/pictures.sh [name ...]
#   names: area window ocr cards annotate cloud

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
# Starts the app with empty data: start <theme> [more settings]
start() { fresh "{\"welcomed\":true,\"sounds\":false,\"theme\":\"$1\"$2}"; }

if wanted area; then
  start dark; g all-in-one; sleep 1.5
  drag "Glint Selection" 560 520 1788 900; rest "Glint Selection" 1000 760; scene area; echo area
fi
if wanted window; then
  start dark; g capture-window; sleep 1.5; rest "Glint Selection" 2200 900; scene window; echo window
fi
if wanted ocr; then
  start dark; g ocr; sleep 1.5
  mouse "Glint Selection" down 556 900 "" 0; mouse "Glint Selection" move 1000 1000; mouse "Glint Selection" move 1784 1130; scene ocr
  mouse "Glint Selection" up 1784 1130; sleep 2; grep "test clipboard: text" "$GLINT_DATA_DIR/glint.log" | tail -1; scene ocr-done; echo ocr
fi
if wanted cards; then
  for theme in dark light; do
    start $theme
    g "capture-area?x=560&y=130&width=1230&height=760"; sleep 1.2
    g "capture-area?x=1800&y=390&width=840&height=600"; sleep 1.2
    g "capture-area?x=560&y=530&width=1230&height=360"; sleep 1.6
    scene "cards-$theme"; wins > /dev/null
    H=$(python -c '
import json, sys
w = [x for x in json.load(open(sys.argv[1])) if "Quick Access" in x["title"]]
w.sort(key=lambda x: x["y"])
print(w[1]["handle"])' "$OUT/windows.json")
    rest "$H" 60 70; scene "cards-hover-$theme"; echo "cards $theme"
  done
fi
if wanted annotate; then
  node "$SITE/art/window.cjs" "${PLAYWRIGHT:?}" "$OUT/Orders.png"
  mkdir -p "$OUT/result"
  for theme in dark light; do
    start $theme; W=Annotate
    g "open?path=$OUT/Orders.png"; sleep 2.5; snap $W annotate-start
    key $W R; drag $W 268 229 557 352
    key $W A; drag $W 862 528 778 445
    key $W T; click $W 868 518; text $W "Friday peak"; sleep 0.2; key $W Escape; key $W Escape
    key $W X; drag $W 374 648 472 745
    key $W N; click $W 962 663; click $W 962 699; click $W 962 735
    key $W H; drag $W 586 324 672 324
    key $W V; click $W 1100 200; key $W B; sleep 0.6
    press $W "Gradient 4" 1
    rest $W 1190 860; snap $W "annotate-$theme"
    key $W Ctrl+S; sleep 1.5
    cp "$GLINT_DATA_DIR"/History/*/Orders.png "$OUT/result/"; echo "annotate $theme"
  done
fi
if wanted cloud; then
  export GLINT_CLOUD="http://127.0.0.1:47912"
  python "$HERE/cloud.py" 47912 "$OUT/server" &
  SERVER=$!
  for theme in dark light; do
    start $theme ',"cloud_keys":{"dropbox":"dbx-key","onedrive":"ms-id"}'
    for C in OneDrive Dropbox; do
      g "settings?page=cloud"; sleep 1.5; press Settings "$C: Connect" 1
      A=$(grep -o "test: open https://.*" "$GLINT_DATA_DIR/glint.log" | tail -1 | cut -c 20-)
      curl -sL "$GLINT_CLOUD/$A" > /dev/null; sleep 1
    done
    snap Settings "cloud-$theme"
    g "capture-area?x=560&y=530&width=1230&height=360"; sleep 1.5
    click "Quick Access" 210 143; sleep 4; scene "cloud-card-$theme"; echo "cloud $theme"
  done
  quit; kill $SERVER; unset GLINT_CLOUD
fi
quit
