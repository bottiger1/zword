#!/bin/sh
# Compile calls.cpp into calls.so: an x86-64 ELF shared object whose
# exported C++ functions call each other through PLT entries bound to
# symbols the object defines. The standard library is not linked.
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC -fno-inline \
    -nostdlib -nostdlib++ -s -o "$out/calls.so" "$here/calls.cpp"
