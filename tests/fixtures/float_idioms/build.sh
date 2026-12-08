#!/bin/sh
# Compile idioms.c into idioms.so (x86-64 ELF) and idioms.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fno-math-errno -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/idioms.so" "$here/idioms.c"
zig cc -target x86_64-windows-gnu -O2 -fno-math-errno -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/idioms.dll" "$here/idioms.c"
rm -f "$out/idioms.lib" "$out/idioms.pdb"
