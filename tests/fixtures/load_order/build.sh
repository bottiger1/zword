#!/bin/sh
# Build order.so from order.c with gcc 13.
set -eu
cd "$(dirname "$0")"
gcc-13 -O2 -fPIC -shared -fcf-protection=none -Wl,--build-id=none -o order.so order.c
