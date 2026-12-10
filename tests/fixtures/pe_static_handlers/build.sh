#!/bin/sh
# Assemble and link handlers.s into handlers.exe: an x86-64 PE whose
# exception directory names three language handlers that no import or
# export names (see handlers.s). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/handlers.exe" "$here/handlers.s"
# The linker writes the time into the COFF header; zero it so the build
# is reproducible.
pe=$(od -An -tu4 -j60 -N4 "$out/handlers.exe" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/handlers.exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
