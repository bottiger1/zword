#!/bin/sh
# Compile budget.cpp into budget.so (x86-64 ELF) with its RTTI. Needs zig
# (checked with 0.17.1). The C++ runtime vtables the RTTI points to are
# left undefined, as a program linked against the runtime has them.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -fvisibility=hidden -fno-exceptions \
    -fno-threadsafe-statics -nostdlib -nostdlib++ -s -shared -fPIC \
    -o "$out/budget.so" "$here/budget.cpp"
