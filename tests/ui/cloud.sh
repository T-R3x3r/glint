#!/usr/bin/env bash
# Tests the uploads with a server on this computer that imitates the clouds, see cloud.py. No
# request leaves the computer. Needs a release build, Python 3 and rustc.
#
#   bash tests/ui/cloud.sh [cloud ...]      # Dropbox OneDrive "Google Drive" Nextcloud MEGA
[ $# = 0 ] && set -- Dropbox OneDrive "Google Drive" Nextcloud MEGA
OUT="${OUT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/target/ui}"
mkdir -p "$OUT"
PORT="${PORT:-47911}"
export GLINT_CLOUD="http://127.0.0.1:$PORT"
GLINT_MEGACMD="$(cygpath -m "$OUT")/mega"
export GLINT_MEGACMD
source "$(dirname "$0")/glint.sh"
bad=0
check() {
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12; do
    if eval "$2"; then echo "ok    $1"; return; fi
    sleep 0.5
  done
  echo "FAIL  $1"; bad=1
}
sleep() { command sleep "$(awk "BEGIN { print $1 * ${SLOW:-1} }")"; }
L="$GLINT_DATA_DIR/glint.log"
C="Glint Quick Access"
KEYS='{"welcomed":true,"sounds":false,"cloud_keys":{"dropbox":"dbx-key","onedrive":"ms-id","google":"g-id","google-secret":"g-secret"}}'

control() { curl -s "http://127.0.0.1:$PORT/control?$1" > /dev/null; }
# Follows the last address that Glint opened, as a browser does.
browser() { local u; u=$(grep -o "test: open https://.*" "$L" | tail -1 | cut -c 12-); curl -sL "http://127.0.0.1:$PORT/${u#https://}"; }
requests() { cat "$OUT/server/requests.txt" 2> /dev/null; }
clips() { grep -c "test clipboard: text \"$1" "$L"; }
last_link() { grep "test clipboard: text \"https" "$L" | tail -1; }
connect() { g "settings?page=cloud"; sleep 1.5; click Settings $(at Settings "$1: Connect"); sleep 0.8; }
connected() { at Settings "$1: Disconnect" | grep -q "[0-9]"; }
disconnect() { g "settings?page=cloud"; sleep 1.2; click Settings $(at Settings "$1: Disconnect"); sleep 0.8; }
card() { g overlays-close; sleep 0.8; g "capture-area?x=300&y=300&width=${1:-600}&height=400"; sleep 1.2; }
# Uploads the long video slowly. Its card is then the only one.
long() { g overlays-close; sleep 0.8; control "slow=$1"; g "upload?path=$OUT/long.mp4"; }
newest() { ls -t "$OUT/server/$1" | head -1; }
# Compares the last capture with the newest file on the server.
same() { cmp -s "$(ls -td "$GLINT_DATA_DIR"/History/*/ | head -1)$(newest "$1")" "$OUT/server/$1/$(newest "$1")"; }

quit
curl -s "http://127.0.0.1:$PORT/control" > /dev/null && { echo "The port $PORT is in use."; exit 2; }
rm -f "$OUT/server/requests.txt"
python "$HERE/cloud.py" "$PORT" "$(cygpath -m "$OUT")/server" &
SERVER=$!
trap 'kill $SERVER 2> /dev/null' EXIT
mkdir -p "$OUT/mega"; rm -rf "$OUT/mega/drive" "$OUT/mega/user.txt"
rustc -O "$HERE/megacmd.rs" -o "$OUT/mega/MEGAclient.exe" 2>&1 | grep -E "^error"
# A long video: the box "free" adds 100 MB that no player reads.
sleep 1

fresh "$KEYS"
g "record?mode=video&x=300&y=200&width=640&height=360"; sleep 2.5; g record-stop; sleep 2
python - "$(cygpath -m "$(ls "$GLINT_DATA_DIR"/History/*/*.mp4 | head -1)")" "$(cygpath -m "$OUT")/long.mp4" << 'E'
import os, sys
n = 100 << 20
with open(sys.argv[2], "wb") as f:
    f.write(open(sys.argv[1], "rb").read() + (n + 8).to_bytes(4, "big") + b"free" + os.urandom(1 << 20) * 100)
E
fresh "$KEYS"

# --- Without a cloud ---
g capture-area; sleep 1; drag "Glint Selection" 300 300 900 700; sleep 1
g upload-last; sleep 1.5
check "without a cloud, an upload opens the settings" 'wins | grep -q "Glint Settings" && [ -z "$(requests | grep upload)" ]'
key Settings Ctrl+W

for N in "$@"; do
  case $N in
    Dropbox) D=dropbox U="https://www.dropbox.com/scl/fi/" ;;
    OneDrive) D=onedrive U="https://1drv.ms/i/" ;;
    "Google Drive") D=google U="https://drive.google.com/file/d/" ;;
    Nextcloud) D=nextcloud U="https://cloud.test/s/" ;;
    MEGA) D=mega U="https://mega.nz/file/" ;;
  esac
  if [ $D = nextcloud ]; then
    connect $N; text Settings "http://cloud.test"; key Settings Enter; sleep 0.4
    check "$N: an address without encryption is refused" '! requests | grep -q "cloud.test"'
    click Settings $(at Settings "Address, such as cloud.example.com"); key Settings Ctrl+A; text Settings "cloud.test/index.php/apps/files"; key Settings Enter; sleep 1
    browser > /dev/null
  elif [ $D = mega ]; then
    connect $N; check "$N: MEGAcmd asks for the password" 'grep -q "test: open .*MEGAcmdShell.exe" "$L"'
    echo "ann@mega.example" > "$OUT/mega/user.txt"
  else
    connect "$N"; control deny=1; browser > /dev/null
    check "$N: a refused sign-in connects nothing" 'grep -q "$N is not connected: You did not permit" "$L" && ! connected "$N"'
    connect "$N"; browser > "$OUT/answer.html"
    check "$N: the browser shows the end of the sign-in" 'grep -q "$N is connected to Glint" "$OUT/answer.html"'
  fi
  check "$N: the account is connected" 'connected "$N"'
  check "$N: the sign-in data are encrypted" '[ -s "$GLINT_DATA_DIR/cloud.dat" ] && ! grep -qaE "refresh|app-pass|example" "$GLINT_DATA_DIR/cloud.dat"'
  key Settings Ctrl+W

  # --- One click on the card ---
  card; A=$(clips "$U"); click "$C" 210 143
  check "$N: one click uploads and copies the link" '[ "$(clips "$U")" -gt "$A" ]'
  [ $D = mega ] || check "$N: the file is complete" 'same $D'
  A=$(clips "$U"); move "$C" 60 60; click "$C" 115 143; sleep 0.4
  check "$N: a click on the link copies it" '[ "$(clips "$U")" -gt "$A" ]'

  # --- A change keeps the link ---
  B=$(last_link | sed 's/.*text//'); g annotate-last; sleep 1.5; key Annotate R; drag Annotate 200 200 400 300; sleep 0.3
  A=$(clips "$U"); key Annotate Ctrl+U
  check "$N: the editor uploads the change" '[ "$(clips "$U")" -gt "$A" ]'
  check "$N: the link stays the same" '[ "$(last_link | sed "s/.*text//")" = "$B" ]'
  [ $D = mega ] || check "$N: the cloud has the changed file" 'same $D'
  key Annotate Ctrl+W; sleep 0.5

  # --- Access tokens are valid for some hours only ---
  if [ $D != mega ]; then
    control "expire=1&busy=1"; card 500; A=$(clips "$U"); click "$C" 210 143
    [ $D = nextcloud ] || check "$N: an old access token gets replaced" '[ "$(clips "$U")" -gt "$A" ] && requests | grep -qE "^401 "'
    check "$N: a busy server gets the file later" '[ "$(clips "$U")" -gt "$A" ] && requests | grep -qE "^429 "'
    A=$(clips "$U"); control full=1; card 520; click "$C" 210 143
    check "$N: a full drive gives a message" 'grep -q "There is no free space in $N" "$L"'
    control "full=0&team=1"; card 540; click "$C" 210 143; sleep 2.5
    case $D in
      onedrive) check "$N: a company can limit the link" 'last_link | grep -q "1drv.ms/org/"' ;;
      nextcloud) check "$N: a server can forbid links" 'grep -q "\"url\": \"\"" "$GLINT_DATA_DIR"/History/*/link.json' ;;
      dropbox) check "$N: a team link is a link" '[ "$(clips "$U")" -gt "$A" ]' ;;
    esac
    control team=0

    # --- A long video goes in parts, and the user can stop it ---
    A=$(clips "https"); long 0.5; sleep 1.5; move "$C" 60 60
    check "$N: a card shows the progress" 'controls "$C" && grep -q "Cancel the upload" "$OUT/controls.json"'
    [ $D = dropbox ] && snap "$C" cloud-progress
    control slow=0
    check "$N: a long video goes to the cloud" '[ "$(clips "https")" -gt "$A" ]'
    check "$N: the long video is complete" 'cmp -s "$OUT/long.mp4" "$OUT/server/$D/long.mp4"'
    A=$(clips "https"); long 1; sleep 1.5; click "$C" 210 143; sleep 0.5; control slow=0; sleep 2
    check "$N: the user can cancel an upload" '[ "$(clips "https")" = "$A" ] && [ ! -e "$OUT/server/$D/long (2).mp4" ]'
  fi

  # --- The end of the sign-in ---
  if [ $D = mega ]; then rm "$OUT/mega/user.txt"; else control revoke=1; fi
  card 560; click "$C" 210 143
  check "$N: after a loss of the access, Glint asks for a new sign-in" 'grep -q "Sign in to $N again" "$L"'
  g "settings?page=cloud"; sleep 1.2
  check "$N: the settings offer the sign-in" 'at Settings "$N: Sign In" | grep -q "[0-9]"'
  disconnect "$N"
  check "$N: the account can be removed" 'at Settings "$N: Connect" | grep -q "[0-9]" && [ ! -e "$GLINT_DATA_DIR/cloud.dat" ]'
  key Settings Ctrl+W; g overlays-close; sleep 0.5
done

# --- Automatic uploads, the history and the end of the program ---
fresh "$KEYS"
connect Dropbox; browser > /dev/null; sleep 1
click Settings $(at Settings "Upload each screenshot"); sleep 0.5; key Settings Ctrl+W
A=$(clips "https"); g "capture-area?x=100&y=100&width=500&height=300"
check "each screenshot goes to the cloud automatically" '[ "$(clips "https")" -gt "$A" ]'
g overlays-close; sleep 0.6; A=$(clips "https"); g history; sleep 1.2; key "Glint History" Ctrl+U
check "the history copies the link" '[ "$(clips "https")" -gt "$A" ]'
A=$(requests | grep -c "files/upload "); g "capture-area?x=100&y=100&width=510&height=300&action=copy"; sleep 1.5
check "an explicit action uploads nothing" '[ "$(requests | grep -c "files/upload ")" = "$A" ]'
control slow=400; g upload-last; sleep 0.5; g quit; sleep 0.8
check "Quit waits for an upload" 'wins | grep -q title && grep -q "\"title\"" "$OUT/windows.json"'
control slow=0; sleep 2; disconnect Dropbox
check "Disconnect ends the access at the cloud" 'requests | grep -q "200 POST api.dropboxapi.com/2/auth/token/revoke"'

check "each request follows the rules of the cloud" '! requests | grep -q "^BAD"'
check "all texts fit" '! grep "text too large" "$L"'
check "no error is in the log" '! grep -iE "panic" "$L"'
quit
exit $bad
