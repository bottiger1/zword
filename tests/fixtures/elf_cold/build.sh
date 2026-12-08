#!/bin/sh
# Compile cold.cpp and split.s into cold.so: an x86-64 ELF shared object
# whose functions throw, catch and clean up, with their landing pads split
# into cold parts of their own, and one function whose unlikely path is a
# part it jumps into. Each part has its own FDE that starts in the
# function's frame. Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC \
    -fsplit-machine-functions -mllvm -mfs-split-ehcode \
    -nostdlib -nostdlib++ -s -o "$out/cold.so" "$here/cold.cpp" "$here/split.s"
