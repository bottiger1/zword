#!/bin/sh
# Compile vec.c into vec.so (x86-64 ELF) and vec.dll (x86-64 PE) for AVX2
# and FMA3 with scalar code kept scalar. Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-O2 -mavx2 -mfma -ffp-contract=on -fno-vectorize -fno-slp-vectorize -fno-unroll-loops -fno-math-errno -nostdlib -s"
zig cc -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/vec.so" "$here/vec.c"
zig cc -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry -o "$out/vec.dll" "$here/vec.c"
rm -f "$out/vec.lib" "$out/vec.pdb"
