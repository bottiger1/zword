#!/bin/sh
# Built by GCC 13 for x86-64 System V. Run in this directory.
# names_plain.so, names_fast.so: names.c with debug information, -O0 and -O3.
# shadow_plain.so: shadow.c with debug information, -O0.
# lines.so: lines.c with functions and lines alone (-g1); raised.so: with
# every type, as -gdwarf-5 after -g1 raises the level again.
set -eu
O='-fPIC -shared -nostdlib -fcf-protection=none -Wl,--build-id=none -Wl,-Bsymbolic'
gcc-13 -g -O0 $O -o names_plain.so names.c
gcc-13 -g -O3 $O -o names_fast.so names.c
gcc-13 -g -O0 $O -o shadow_plain.so shadow.c
gcc-13 -g1 -O2 $O -o lines.so lines.c
gcc-13 -g1 -gdwarf-5 -O2 $O -o raised.so lines.c
