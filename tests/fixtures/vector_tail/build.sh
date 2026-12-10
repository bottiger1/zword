#!/bin/sh
# Compile tail.c into tail.so (x86-64 ELF) and tail.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fno-math-errno -shared -fPIC -nostdlib -s \
    -o "$out/tail.so" "$here/tail.c"
zig cc -target x86_64-windows-gnu -O2 -fno-math-errno -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/tail.dll" "$here/tail.c"
rm -f "$out/tail.lib" "$out/tail.pdb"
