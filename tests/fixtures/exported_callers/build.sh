#!/bin/sh
# Compile exported.cpp with zig (checked with 0.17.1) and link it into
# exported.so (x86-64 ELF) with GNU ld (checked with 2.46) and
# `-z noseparate-code`, which puts the read-only data, the dynamic symbol
# table included, in the executable segment. The C++ runtime vtables the
# RTTI points to are left undefined.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -fvisibility=hidden -fno-exceptions \
    -fno-threadsafe-statics -fno-semantic-interposition -fPIC -c \
    -o "$out/exported.o" "$here/exported.cpp"
ld.bfd -shared -z noseparate-code -Bsymbolic --hash-style=gnu --build-id=none -s \
    -o "$out/exported.so" "$out/exported.o"
rm -f "$out/exported.o"
