#!/bin/sh
# Compile round.c into round.so (x86-64 ELF) and round.dll (x86-64 PE) with
# SSE4.1. Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-O2 -msse4.1 -fno-unroll-loops -fno-math-errno -nostdlib -s"
zig cc -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/round.so" "$here/round.c"
zig cc -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry -o "$out/round.dll" "$here/round.c"
rm -f "$out/round.lib" "$out/round.pdb"
