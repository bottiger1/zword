#!/bin/sh
# Compile anon_a.cpp with debug information and anon_b.cpp without (g++
# 13.3, C++17, -O2, hidden visibility), link them into anon.debug, and strip
# that but for its _ZTV vtable symbols into anon.so.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-std=c++17 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fno-devirtualize-speculatively"
g++ $flags -g -c "$here/anon_a.cpp" -o "$out/anon_a.o"
g++ $flags -c "$here/anon_b.cpp" -o "$out/anon_b.o"
g++ -shared -Wl,-soname,anon.so -o "$out/anon.debug" "$out/anon_a.o" "$out/anon_b.o"
rm -f "$out/anon_a.o" "$out/anon_b.o"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/anon.debug" "$out/anon.so"
