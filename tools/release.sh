#!/usr/bin/env bash
# Builds the file for a release. A normal build contains the paths of the source files, and these
# show the name of the Windows account. This build replaces them with neutral names.
set -e
cd "$(dirname "$0")/.."
cargo_home="$(cygpath -w "${CARGO_HOME:-$HOME/.cargo}")"
here="$(cygpath -w "$PWD")"
sysroot="$(rustc --print sysroot)"
host="$(rustc -vV | sed -n 's/^host: //p')"
q() { printf "'%s'" "$1"; }
cargo build --release --config "target.$host.rustflags=[$(q "--remap-path-prefix=$cargo_home=cargo"), $(q "--remap-path-prefix=$here=glint"), $(q "--remap-path-prefix=$sysroot=rust")]"
name="$(basename "$HOME")"
if grep -aqF "$name" target/release/glint.exe; then
  echo "The file contains the account name \"$name\"." >&2
  exit 1
fi
sha256sum target/release/glint.exe
