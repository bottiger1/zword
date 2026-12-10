#!/bin/sh
# Compile box.cpp into box.so (x86-64 ELF that needs libc.so.6),
# box_nolibc.so (the same code, linked against nothing) and box_noplt.so
# (as box.so, calling imports through the GOT, -fno-plt). Symbols are kept.
# Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-target x86_64-linux-gnu -x c++ -O2 -fvisibility=hidden -fno-exceptions -fno-rtti -shared -fPIC"
zig cc $flags -lc -o "$out/box.so" "$here/box.cpp"
zig cc $flags -nostdlib -o "$out/box_nolibc.so" "$here/box.cpp"
zig cc $flags -fno-plt -lc -o "$out/box_noplt.so" "$here/box.cpp"
