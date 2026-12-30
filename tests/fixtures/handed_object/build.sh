#!/bin/sh
# Build handed.so from handed.cpp with GCC 13 and DWARF.
set -eu
cd "$(dirname "$0")"
g++-13 -O1 -g -ffile-prefix-map="$PWD"=. -fPIC -shared -nostdlib \
    -fvisibility=hidden -fcf-protection=none -Wl,--build-id=none \
    -o handed.so handed.cpp
