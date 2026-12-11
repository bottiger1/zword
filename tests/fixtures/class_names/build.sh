#!/bin/sh
# Compile names.cpp (g++ 13.3, C++17, -O2, hidden visibility) into names.debug,
# with its debug information, and names.so, the same build stripped but for
# its _ZTV vtable symbols, whose sizes give the tables' extent.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -std=c++17 -O2 -g -fPIC -shared -fvisibility=hidden -fno-exceptions -fno-devirtualize-speculatively \
    -Wl,-soname,names.so -o "$out/names.debug" "$here/names.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/names.debug" "$out/names.so"
