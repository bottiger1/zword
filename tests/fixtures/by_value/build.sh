#!/bin/sh
# Build by_value_{o1,o2,os}.so, one_slot_{o1,o2,os}.so and
# second_part_{o1,o2}.so (g++ 13, with DWARF) from by_value.cpp, one_slot.cpp
# and second_part.cpp.
set -eu
cd "$(dirname "$0")"
for name in by_value:1 by_value:2 by_value:s one_slot:1 one_slot:2 one_slot:s \
    second_part:1 second_part:2; do
    source=${name%:*} level=${name#*:}
    g++-13 -O$level -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib \
        -fvisibility=hidden -fno-exceptions -fcf-protection=none -fno-stack-protector \
        -Wl,--build-id=none -o $source"_o$level.so" $source.cpp
done
