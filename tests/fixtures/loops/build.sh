#!/bin/sh
# Compile loops.c at -O2 and -O0 into x86-64 ELF (loops-O2.so, loops-O0.so)
# and x86-64 PE (loops-O2.dll, loops-O0.dll). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
for level in O2 O0; do
    zig cc -target x86_64-linux-gnu -$level -fno-unroll-loops -fno-vectorize -fno-slp-vectorize -fno-sanitize=all \
        -fvisibility=hidden -shared -fPIC -nostdlib -s -o "$out/loops-$level.so" "$here/loops.c"
    zig cc -target x86_64-windows-gnu -$level -fno-unroll-loops -fno-vectorize -fno-slp-vectorize -fno-sanitize=all \
        -fvisibility=hidden -shared -nostdlib -s -Wl,--entry=entry -o "$out/loops-$level.dll" "$here/loops.c"
    rm -f "$out/loops-$level.lib" "$out/loops-$level.pdb"
done
