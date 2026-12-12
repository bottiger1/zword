#!/bin/sh
# Compile speculate.cpp (g++ 13.3, C++17, -O2, hidden visibility, no CET)
# into speculate.debug, and strip that but for its _ZTV vtable symbols into
# speculate.so.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -std=c++17 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fcf-protection=none -g \
    -shared -Wl,-soname,speculate.so -o "$out/speculate.debug" "$here/speculate.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/speculate.debug" "$out/speculate.so"
