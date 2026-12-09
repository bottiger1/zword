#!/bin/sh
# Compile tails.c into tails.so (x86-64 ELF) and tails.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/tails.so" "$here/tails.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/tails.dll" "$here/tails.c"
rm -f "$out/tails.lib" "$out/tails.pdb"
