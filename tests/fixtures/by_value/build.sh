#!/bin/sh
# Build by_value_{o1,o2,os}.so and one_slot_{o1,o2,os}.so (g++ 13, with DWARF)
# from by_value.cpp and one_slot.cpp.
set -eu
cd "$(dirname "$0")"
for source in by_value one_slot; do for level in 1 2 s; do
    g++-13 -O$level -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib \
        -fvisibility=hidden -fno-exceptions -fcf-protection=none -fno-stack-protector \
        -Wl,--build-id=none -o $source"_o$level.so" $source.cpp
done; done
