#!/bin/sh
# Build clone_names_o1.so, _o2.so, _o3.so and _os.so (g++ 13, with DWARF)
# from clone_names.cpp.
set -eu
cd "$(dirname "$0")"
for level in 1 2 3 s; do
    g++-13 -O$level -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib \
        -fvisibility=hidden -fno-exceptions -fcf-protection=none -fno-stack-protector \
        -Wl,--build-id=none -o clone_names_o$level.so clone_names.cpp
done
