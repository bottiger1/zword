#!/bin/sh
# kept.so: kept.c built by GCC 13 for x86-64 System V, symbols kept, no debug
# information. Run in this directory.
set -eu
gcc-13 -O2 -fPIC -shared -nostdlib -fcf-protection=none -Wl,--build-id=none -Wl,-Bsymbolic -o kept.so kept.c
