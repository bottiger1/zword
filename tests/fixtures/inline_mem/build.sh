#!/bin/sh
# Compile mem.c into mem.so (x86-64 ELF) and mem.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/mem.so" "$here/mem.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/mem.dll" "$here/mem.c"
rm -f "$out/mem.lib" "$out/mem.pdb"
