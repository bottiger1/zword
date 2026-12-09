#!/bin/sh
# Compile x87.c into x87.so (x86-64 ELF) and x87.dll (x86-64 PE). Needs zig
# (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-O2 -fno-unroll-loops -nostdlib -s"
zig cc -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/x87.so" "$here/x87.c"
zig cc -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry -o "$out/x87.dll" "$here/x87.c"
rm -f "$out/x87.lib" "$out/x87.pdb"
