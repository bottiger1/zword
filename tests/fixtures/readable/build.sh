#!/bin/sh
# Compile readable.c into readable.so (x86-64 ELF) and readable.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/readable.so" "$here/readable.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/readable.dll" "$here/readable.c"
rm -f "$out/readable.lib" "$out/readable.pdb"
