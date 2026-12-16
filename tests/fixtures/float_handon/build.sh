#!/bin/sh
# Compile handon.c into handon.dll (x86-64 PE). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/handon.dll" "$here/handon.c"
rm -f "$out/handon.lib" "$out/handon.pdb"
