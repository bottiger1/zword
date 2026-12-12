#!/bin/sh
# Builds ifn.so from ifn.c (GCC: clang resolves a local ifunc call directly).
set -e
cd "$(dirname "$0")"
gcc -O2 -g -shared -fPIC -fdebug-prefix-map="$PWD"=. -o ifn.so ifn.c
