#!/bin/sh
# Compile pushed.cpp into pushed.so: an x86-64 ELF shared object whose
# functions push stack arguments for calls a landing pad covers, without
# a frame pointer. Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -fomit-frame-pointer -shared -fPIC \
    -nostdlib -nostdlib++ -s -o "$out/pushed.so" "$here/pushed.cpp"
