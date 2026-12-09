#!/bin/sh
# Compile cmp.c into cmp.so (x86-64 ELF) and cmp.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/cmp.so" "$here/cmp.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/cmp.dll" "$here/cmp.c"
rm -f "$out/cmp.lib" "$out/cmp.pdb"
