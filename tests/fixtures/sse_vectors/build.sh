#!/bin/sh
# Compile vectors.c into vectors.so (x86-64 ELF) and vectors.dll (x86-64 PE)
# with SSE2. Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -msse2 -mno-sse3 -fno-unroll-loops -fno-math-errno -shared -fPIC -nostdlib -s \
    -o "$out/vectors.so" "$here/vectors.c"
zig cc -target x86_64-windows-gnu -O2 -msse2 -mno-sse3 -fno-unroll-loops -fno-math-errno -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/vectors.dll" "$here/vectors.c"
rm -f "$out/vectors.lib" "$out/vectors.pdb"
