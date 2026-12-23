#!/bin/sh
# Builds tails.so and tails_o2.so from tails.c, operands.so from operands.c; needs GCC 13.
set -e
cd "$(dirname "$0")"
gcc-13 -O1 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o tails.so tails.c
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o tails_o2.so tails.c
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o operands.so operands.c
