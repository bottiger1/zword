#!/bin/sh
# Builds the libraries of tests/bindiff_releases.rs with gcc.
set -eu
cd "$(dirname "$0")"
CC="${CC:-gcc}"
link="-shared -fPIC -fno-stack-protector -fcf-protection=none -nostdlib -Wl,--build-id=none -Wl,-z,separate-code -Wl,-z,max-page-size=4096"
# A compiler's choices alone tell A from B, and B from C: the frame pointer.
$CC -O1 -DLEVEL=0 $link there.c -o there_A.so
$CC -O2 -DLEVEL=1 $link there.c -o there_B.so
$CC -O2 -DLEVEL=2 -fno-omit-frame-pointer $link there.c -o there_C.so
strip -s there_C.so -o there_C_stripped.so
