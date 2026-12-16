#!/bin/sh
# Compile vtab.c into vtab.dll (x86-64 PE). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/vtab.dll" "$here/vtab.c"
rm -f "$out/vtab.lib" "$out/vtab.pdb"
