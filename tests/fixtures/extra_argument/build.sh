#!/bin/sh
# gcc 11.4.0; two translation units, no link-time optimization.
set -e
cd "$(dirname "$0")"
gcc -O2 -fPIC -fcf-protection=none -c callee.c -o callee.o
gcc -O2 -fPIC -fcf-protection=none -c caller.c -o caller.o
gcc -shared -nostdlib -Wl,--build-id=none -s -o extra.so caller.o callee.o
rm callee.o caller.o
