#!/bin/sh
# Builds ifn.so from ifn.c (GCC: clang resolves a local ifunc call directly),
# stub from stub.c (static, without a C library) and tramp.so from tramp.c.
set -e
cd "$(dirname "$0")"
gcc -O2 -g -shared -fPIC -fdebug-prefix-map="$PWD"=. -o ifn.so ifn.c
gcc -O2 -static -nostdlib -fno-pie -no-pie -fcf-protection=none -o stub stub.c
gcc -O2 -shared -fPIC -fcf-protection=none -o tramp.so tramp.c
