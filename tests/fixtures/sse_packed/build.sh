#!/bin/sh
# Compile vec.c into vec.so (x86-64 ELF) and vec.dll (x86-64 PE) with SSE3.
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -msse3 -fno-unroll-loops -fno-math-errno -shared -fPIC -nostdlib -s \
    -o "$out/vec.so" "$here/vec.c"
zig cc -target x86_64-windows-gnu -O2 -msse3 -fno-unroll-loops -fno-math-errno -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/vec.dll" "$here/vec.c"
rm -f "$out/vec.lib" "$out/vec.pdb"
