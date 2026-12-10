#!/bin/sh
# Compile casts.c into casts.so (x86-64 ELF) and casts.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fno-math-errno -shared -fPIC -nostdlib -s \
    -o "$out/casts.so" "$here/casts.c"
zig cc -target x86_64-windows-gnu -O2 -fno-math-errno -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/casts.dll" "$here/casts.c"
rm -f "$out/casts.lib" "$out/casts.pdb"
