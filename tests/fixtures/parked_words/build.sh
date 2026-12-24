#!/bin/sh
# Build words.so from words.c (gcc 13, with DWARF), and stripped.so with its
# debug information apart in stripped.debug.
set -eu
cd "$(dirname "$0")"
gcc-13 -g -O0 -fPIC -shared -nostdlib -fno-stack-protector -fcf-protection=none \
    -Wl,-Bsymbolic -Wl,--build-id -o words.so words.c
objcopy --only-keep-debug words.so stripped.debug
strip --strip-all -o stripped.so words.so
