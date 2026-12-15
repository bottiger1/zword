#!/bin/sh
# Assemble saves.s into saves.so, an x86-64 ELF shared object. Needs zig
# (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -shared -nostdlib -Wl,--build-id=none \
    -o "$out/saves.so" "$here/saves.s"
