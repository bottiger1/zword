#!/bin/sh
# Compile sw.c into sw.so (x86-64 ELF) and sw.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/sw.so" "$here/sw.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/sw.dll" "$here/sw.c"
rm -f "$out/sw.lib" "$out/sw.pdb"
