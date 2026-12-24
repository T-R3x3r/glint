#!/usr/bin/env bash
# Makes the pictures of the README from the synthetic desktop. Needs a release build and Python
# with Pillow.
#
#   bash tests/ui/pictures.sh [name ...]      # all-in-one annotate quick-access cloud recording video-editor

export OUT="${OUT:-$(cd "$(dirname "$0")/../.." && pwd -W)/target/ui}"
export GLINT_DATA_DIR="$OUT/pictures"
source "$(dirname "$0")/glint.sh"
DOCS="$HERE/../../docs"
wanted() { [ $# = 0 ] || [ -z "$LIST" ] || [[ " $LIST " == *" $1 "* ]]; }
LIST="$*"

# Stores the test desktop as docs/<name>.webp.
keep() {
  scene "$1"
  python - "$OUT/$1.png" "$DOCS/$1.webp" <<'P'
import sys
from PIL import Image
Image.open(sys.argv[1]).convert("RGB").resize((1600, 900), Image.LANCZOS).save(sys.argv[2], quality=88, method=6)
P
  echo "$1"
}
# Moves the pointer in small steps, because the controls react to a movement.
rest() { for i in 1 2 3 4 5; do move "$1" $(($2 + i)) "$3"; done; sleep 0.4; }
press() { click "$1" $(at "$1" "$2"); sleep "${3:-0.5}"; }

if wanted all-in-one; then
  fresh; g all-in-one; sleep 1.2
  drag "Glint Selection" 300 480 1788 1340
  rest "Glint Selection" 1000 900
  keep all-in-one
fi

if wanted annotate; then
  fresh; W=Annotate
  python - "$HERE/screen/desk.png" "$OUT/Orders.png" <<'P'
import sys
from PIL import Image
Image.open(sys.argv[1]).convert("RGB").crop((228, 137, 1752, 1333)).save(sys.argv[2])
P
  g "open?path=$OUT/Orders.png"; sleep 2
  key $W R; drag $W 284 212 562 331
  key $W A; drag $W 856 497 760 420
  key $W T; click $W 864 490; text $W "Best day so far"; sleep 0.2; key $W Escape; key $W Escape
  key $W X; drag $W 384 616 480 722
  key $W N; click $W 975 632; click $W 975 666; click $W 975 700
  key $W H; drag $W 600 299 690 299
  key $W V; click $W 1190 460; key $W B; sleep 0.6
  press $W "Gradient 1" 1
  rest $W 1190 860
  keep annotate
fi

if wanted quick-access; then
  fresh
  g "capture-area?x=530&y=200&width=1300&height=920"; sleep 1
  g "capture-area?x=1800&y=390&width=840&height=600"; sleep 1
  g "capture-area?x=530&y=680&width=1300&height=480"; sleep 1.5
  wins > /dev/null
  H=$(python - "$OUT/windows.json" <<'P'
import json, sys
w = [x for x in json.load(open(sys.argv[1])) if "Quick Access" in x["title"]]
w.sort(key=lambda x: x["y"])
print(w[1]["handle"])
P
)
  rest "$H" 60 70
  keep quick-access
fi

if wanted cloud; then
  export GLINT_CLOUD="http://127.0.0.1:47912"
  python "$HERE/cloud.py" 47912 "$OUT/server" &
  SERVER=$!
  fresh '{"welcomed":true,"sounds":false,"cloud_keys":{"dropbox":"dbx-key","onedrive":"ms-id"}}'
  for C in OneDrive Dropbox; do
    g "settings?page=cloud"; sleep 1.5
    press Settings "$C: Connect" 1
    A=$(grep -o "test: open https://.*" "$GLINT_DATA_DIR/glint.log" | tail -1 | cut -c 20-)
    curl -sL "$GLINT_CLOUD/$A" > /dev/null; sleep 1
  done
  g "capture-area?x=530&y=200&width=1300&height=920"; sleep 1.5
  click "Quick Access" 210 143; sleep 5
  rest Settings 700 20
  keep cloud
  quit; kill $SERVER; unset GLINT_CLOUD
fi

if wanted recording || wanted video-editor; then
  fresh '{"welcomed":true,"sounds":false,"rec_mic":"test","rec_camera":"test","rec_sys_audio":true,"rec_keys":true}'
  glide() { for k in $(seq 1 12); do rec_move $(($1 + ($3 - $1) * k / 12)) $(($2 + ($4 - $2) * k / 12)); done; }
  g "record?mode=studio&x=300&y=200&width=1920&height=1200"; sleep 2
  glide 500 400 1100 700; rec_click 1100 700; sleep 0.8
  glide 1100 700 1900 420; rec_click 1900 420; sleep 0.6
  rec_key Ctrl+Shift+F; sleep 0.8
  glide 1900 420 800 1100; sleep 1; rec_click 800 1100; sleep 0.7
  glide 800 1100 1500 900; sleep 0.5
  rec_key Ctrl+S; t "do=rec-down&x=1500&y=900" 0.25
  wanted recording && keep recording
  t "do=rec-up"; sleep 0.5; g record-stop; sleep 4
fi

if wanted video-editor; then
  W="Video Editor"
  press "$W" Background 0.8
  press "$W" "Gradient 2" 0.8
  click "$W" 214 652; sleep 1
  rest "$W" 640 607
  keep video-editor
fi
quit
rm -rf "$GLINT_DATA_DIR"
