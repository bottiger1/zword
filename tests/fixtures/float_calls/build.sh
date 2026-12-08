#!/bin/sh
# Compile calls.c into calls.so (x86-64 ELF) and calls.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fno-math-errno -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/calls.so" "$here/calls.c"
zig cc -target x86_64-windows-gnu -O2 -fno-math-errno -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/calls.dll" "$here/calls.c"
rm -f "$out/calls.lib" "$out/calls.pdb"
