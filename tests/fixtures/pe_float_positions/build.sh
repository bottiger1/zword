#!/bin/sh
# Assemble and link positions.s into positions.exe: an x86-64 PE whose
# callers write XMM1 while RDX holds a value of their own (see
# positions.s). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -nostdlib -Wl,--entry=main -s \
    -o "$out/positions.exe" "$here/positions.s"
# The linker writes the time into the COFF header; zero it so the build
# is reproducible.
pe=$(od -An -tu4 -j60 -N4 "$out/positions.exe" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/positions.exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
