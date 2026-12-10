#!/bin/sh
# Compile held.c into held.so (x86-64 ELF shared object, no runtime
# libraries, symbols kept). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC -nostdlib \
    -o "$out/held.so" "$here/held.c"
