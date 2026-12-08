#!/bin/sh
# Assemble and link split.s into split.exe: an x86-64 PE whose exception
# directory describes two functions with several rows each, the later rows
# chained to the first (UNW_FLAG_CHAININFO). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/split.exe" "$here/split.s"
# The linker writes the time into the COFF header; zero it so the build
# is reproducible.
pe=$(od -An -tu4 -j60 -N4 "$out/split.exe" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/split.exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
