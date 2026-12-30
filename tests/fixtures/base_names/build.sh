#!/bin/sh
# names.so from names.cpp (g++ 13.3, x86-64), with its type information and
# without its symbols. The addresses in the test are those `nm -C` gives
# before the strip.
set -eu
cd "$(dirname "$0")"
g++ -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-stack-protector \
    -fcf-protection=none -fvisibility=hidden -Wl,--build-id=none -o names.so names.cpp
nm -C names.so | grep -E 'sides|cost|vtable for (Shape|Tool|Cheap)'
strip names.so
