#!/bin/sh
# Compile slots.cpp into slots.so and, with debug information, named.so, and
# alloca.cpp into alloca.so: x86-64 ELF shared objects with functions whose
# body and catch handlers use variables in the frame. Needs g++ (checked with
# 13.3.0).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$here"
build() {
    g++ -fPIC -shared -fno-stack-protector -nostdlib -fcf-protection=none \
        -Wl,-z,noseparate-code "$@"
}
build -O1 -Wl,--build-id=none -s -o "$out/slots.so" slots.cpp
build -O1 -Wl,--build-id -g \
    "-fdebug-prefix-map=$here=." -o "$out/named.so" slots.cpp
build -O2 -fno-reorder-blocks-and-partition \
    -Wl,--build-id=none -s -o "$out/alloca.so" alloca.cpp
