#!/bin/sh
# Builds ends.so (x86-64 ELF: g++ 13, gold, local symbols left out) from
# ends.cpp. Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$here"
"${CXX:-g++-13}" -O2 -fPIC -shared -fvisibility=hidden -ffunction-sections -fdata-sections \
    -fno-exceptions -fuse-ld=gold -Wl,-x -Wl,-soname,ends.so -o "$out/ends.so" ends.cpp
