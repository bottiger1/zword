#!/bin/sh
# Compile stack.c into stack.so (x86-64 ELF) and stack.dll (x86-64 PE).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -shared -fPIC -nostdlib -s \
    -o "$out/stack.so" "$here/stack.c"
zig cc -target x86_64-windows-gnu -O2 -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/stack.dll" "$here/stack.c"
rm -f "$out/stack.lib" "$out/stack.pdb"
