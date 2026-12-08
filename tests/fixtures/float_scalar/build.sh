#!/bin/sh
# Compile float.c into float.so (x86-64 ELF) and float.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fno-math-errno -shared -fPIC -nostdlib -s \
    -o "$out/float.so" "$here/float.c"
zig cc -target x86_64-windows-gnu -O2 -fno-math-errno -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/float.dll" "$here/float.c"
rm -f "$out/float.lib" "$out/float.pdb"
