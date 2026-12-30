#!/bin/sh
# Build chosen_callee_o1.so, _o2.so and _os.so (g++ 13, with DWARF)
# from chosen_callee.cpp, and chosen_variadic_o3.so from chosen_variadic.cpp.
set -eu
cd "$(dirname "$0")"
for level in 1 2 s; do
    g++-13 -O$level -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib \
        -fvisibility=hidden -fno-exceptions -fcf-protection=none -fno-stack-protector \
        -Wl,--build-id=none -o chosen_callee_o$level.so chosen_callee.cpp
done
g++-13 -O3 -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib \
    -fvisibility=hidden -fno-exceptions -fcf-protection=none -fno-stack-protector \
    -Wl,--build-id=none -o chosen_variadic_o3.so chosen_variadic.cpp
