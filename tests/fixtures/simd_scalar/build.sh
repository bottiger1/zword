#!/bin/sh
# Compile simd.c into simd.so (x86-64 ELF) and simd.dll (x86-64 PE) with
# SSE2 (two functions compiled with AVX, one written with a VEX instruction). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-O2 -msse2 -mno-sse3 -fno-unroll-loops -fno-math-errno -nostdlib -s"
zig cc -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/simd.so" "$here/simd.c"
zig cc -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry -o "$out/simd.dll" "$here/simd.c"
rm -f "$out/simd.lib" "$out/simd.pdb"
