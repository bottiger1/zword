#!/bin/sh
# Assemble owner.s into owner.so (x86-64 ELF). Needs zig (checked with
# 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-linux-gnu -shared -fPIC -nostdlib -s \
    -o "$out/owner.so" "$here/owner.s"
