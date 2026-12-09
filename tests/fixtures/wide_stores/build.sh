#!/bin/sh
# Compile wide.c into wide.so (x86-64 ELF) and wide.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/wide.so" "$here/wide.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/wide.dll" "$here/wide.c"
rm -f "$out/wide.lib" "$out/wide.pdb"
