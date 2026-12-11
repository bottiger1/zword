#!/bin/sh
# Compile kinds.cpp with debug information and kinds_int.cpp without (g++
# 13.3, C++17, -O2, hidden visibility), link them into kinds.debug, and strip
# that but for its _ZTV vtable symbols into kinds.so.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-std=c++17 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fno-devirtualize-speculatively"
g++ $flags -g -c "$here/kinds.cpp" -o "$out/kinds.o"
g++ $flags -c "$here/kinds_int.cpp" -o "$out/kinds_int.o"
g++ -shared -Wl,-soname,kinds.so -o "$out/kinds.debug" "$out/kinds.o" "$out/kinds_int.o"
rm -f "$out/kinds.o" "$out/kinds_int.o"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/kinds.debug" "$out/kinds.so"
