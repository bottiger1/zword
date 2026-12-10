#!/bin/sh
# Compile zeroed.c into zeroed.so (x86-64 ELF) and zeroed.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/zeroed.so" "$here/zeroed.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/zeroed.dll" "$here/zeroed.c"
rm -f "$out/zeroed.lib" "$out/zeroed.pdb"
