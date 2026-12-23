#!/bin/sh
# lines.so: lines.c built by gcc 13 with `-g1`, typed.so with `-g`.
set -eu
cd "$(dirname "$0")"
gcc="gcc-13 -O2 -shared -fPIC -nostdlib -fno-stack-protector"
$gcc -g1 -o lines.so lines.c
$gcc -g -o typed.so lines.c
