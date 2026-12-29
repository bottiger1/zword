#!/bin/sh
# Build by_value_o1.so, by_value_o2.so and by_value_os.so (g++ 13, with DWARF)
# from by_value.cpp.
set -eu
cd "$(dirname "$0")"
for level in 1 2 s; do
    g++-13 -O$level -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib \
        -fvisibility=hidden -fno-exceptions -fcf-protection=none -fno-stack-protector \
        -Wl,--build-id=none -o by_value_o$level.so by_value.cpp
done
