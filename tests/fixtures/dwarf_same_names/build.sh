#!/bin/sh
# Compile the five units (g++ 13.3, C++17, -O2 -g, in this order) into
# same.so, which keeps its debug information.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$here"
g++ -std=c++17 -O2 -g -fPIC -shared -fvisibility=hidden -fno-exceptions \
    -Wl,-soname,same.so -o "$out/same.so" unsigned.cpp int.cpp both.cpp declared.cpp mixed.cpp
