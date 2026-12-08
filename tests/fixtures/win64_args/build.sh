#!/bin/sh
# Compile args.c into args.exe, a stripped x86-64 PE. Needs zig (checked
# with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -O2 -fno-inline -nostdlib -Wl,--entry=start -s \
    -o "$out/args.exe" "$here/args.c"
# The linker writes the time into the COFF header; zero it so the build
# is reproducible.
pe=$(od -An -tu4 -j60 -N4 "$out/args.exe" | tr -d ' ')
printf '\000\000\000\000' |
    dd of="$out/args.exe" bs=1 seek=$((pe + 8)) conv=notrunc status=none
