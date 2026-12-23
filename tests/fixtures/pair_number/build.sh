#!/bin/sh
# pair.so: pair.c built by GCC 13 for x86-64 System V. Run in this directory.
set -eu
gcc-13 -O2 -fPIC -shared -nostdlib -o pair.so pair.c
