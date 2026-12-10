#!/bin/sh
# Compile chain.c into chain.so (x86-64 ELF) and chain.dll (x86-64 PE), and
# throw.cpp into throw.so (x86-64 ELF).
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -s \
    -o "$out/chain.so" "$here/chain.c"
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/chain.dll" "$here/chain.c" -lkernel32
zig c++ -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib -nostdlib++ -s \
    -o "$out/throw.so" "$here/throw.cpp"
rm -f "$out/chain.lib" "$out/chain.pdb"
