#!/bin/sh
# Compile void.cpp into void.so (x86-64 ELF) and void.dll (x86-64 PE): a
# result handed on through wrappers whose outermost caller overwrites it,
# a tail call, and a result that is read. Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC -nostdlib -nostdlib++ -s \
    -o "$out/void.so" "$here/void.cpp"
zig c++ -target x86_64-windows-gnu -O2 -shared -nostdlib -nostdlib++ -s \
    -Wl,--entry=entry -o "$out/void.dll" "$here/void.cpp"
rm -f "$out/void.lib" "$out/void.pdb"
