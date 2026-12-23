# Drives a separate test instance of the app from Git Bash. No window becomes visible, the
# real mouse and keyboard are not used, and the clipboard does not change.
#
#   source tests/ui/glint.sh
#   fresh                       # stop the test instance and delete its data
#   g capture-area              # send a command, see src/worker.rs for all names
#   wins                        # list the open windows
#   snap "Glint Selection" a    # save one window as $OUT/a.png
#   scene b                     # save the complete test desktop as $OUT/b.png
#   drag "Glint Selection" 300 300 900 700
#   key Annotate Ctrl+Z
#   quit
#
# Window names are parts of the window titles. Positions are in the units of the window:
# pixels divided by the scale (1.5 for the test desktop). The selection overlay uses pixels.

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -W 2>/dev/null || pwd)"
G="${G:-$HERE/../../target/release/glint.exe}"
OUT="${OUT:-$HERE/../../target/ui}"
export GLINT_DATA_DIR="${GLINT_DATA_DIR:-$OUT/data}"
# The app does not know the paths of Git Bash.
OUT="$(cygpath -m "$OUT")"
export GLINT_HEADLESS=1
export GLINT_FAKE_SCREEN="${GLINT_FAKE_SCREEN:-$HERE/screen/desk.png}"
mkdir -p "$OUT" "$GLINT_DATA_DIR"

g() { "$G" "$@"; }
t() { g "test?$1"; sleep "${2:-0.15}"; }
# The process numbers of the test instance. The log has them.
pids() { grep -o '\[[0-9]*\]' "$GLINT_DATA_DIR/glint.log" 2> /dev/null | tr -d '[]' | sort -u; }
# Stops the test instance. A process that still ends would keep the data folder in use.
quit() {
  g "quit?ask=0"; sleep 0.4
  for p in $(pids); do
    for _ in $(seq 1 60); do
      tasklist //FI "PID eq $p" //FI "IMAGENAME eq glint.exe" 2> /dev/null | grep -q glint.exe || break
      sleep 0.3
    done
  done
}
# Ends the processes of the test instance without a warning.
crash() {
  for p in $(pids); do
    taskkill //F //FI "PID eq $p" //FI "IMAGENAME eq glint.exe" > /dev/null 2>&1
  done
  sleep 0.5
}
fresh() {
  quit
  rm -rf "$GLINT_DATA_DIR"
  mkdir -p "$GLINT_DATA_DIR"
  local s='{"welcomed":true,"sounds":false}'
  echo "${1:-$s}" > "$GLINT_DATA_DIR/settings.json"
}
await() { for _ in $(seq 1 40); do [ -s "$1" ] && break; sleep 0.1; done; sleep 0.1; }
wins() { rm -f "$OUT/windows.json"; t "do=windows&out=$OUT/windows.json"; await "$OUT/windows.json"; cat "$OUT/windows.json"; }
snap() { rm -f "$OUT/$2.png"; t "do=snap&win=${1// /%20}&n=${3:-0}&out=$OUT/$2.png"; await "$OUT/$2.png"; }
# Lists the controls of a window: controls <window> [file name]
controls() { rm -f "$OUT/${2:-controls}.json"; t "do=controls&win=${1// /%20}&out=$OUT/${2:-controls}.json"; await "$OUT/${2:-controls}.json"; }
# The position of a control for `click`: at <window> <name of the control>
at() { controls "$1" at; grep -A8 "\"name\": \"$2\"" "$OUT/at.json" | grep -m2 -E '"[xy]":' | grep -oE '[0-9]+' | awk 'NR % 2' | tr '\n' ' '; }
scene() { rm -f "$OUT/$1.png"; t "do=scene&out=$OUT/$1.png"; await "$OUT/$1.png"; }
mouse() { t "do=mouse&win=${1// /%20}&ev=$2&x=$3&y=$4&mods=$5" "${6:-0.15}"; }
move() { mouse "$1" move "$2" "$3"; }
click() { mouse "$1" click "$2" "$3" "$4"; }
drag() {
  mouse "$1" down "$2" "$3" "" 0
  mouse "$1" move $((($2 + $4) / 2)) $((($3 + $5) / 2)) "" 0
  mouse "$1" move "$4" "$5" "" 0
  mouse "$1" up "$4" "$5" "" 0.2
}
key() { t "do=key&win=${1// /%20}&key=${2//+/%2B}"; }
text() { t "do=text&win=${1// /%20}&text=${2// /%20}"; }
# The pointer and the keys of a recording.
rec_move() { t "do=rec-move&x=$1&y=$2" 0; }
rec_click() { t "do=rec-down&x=$1&y=$2" 0.1; t "do=rec-up" 0; }
rec_key() { t "do=rec-key&keys=${1//+/%2B}" 0; }
