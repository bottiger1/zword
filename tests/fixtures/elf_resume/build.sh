#!/bin/sh
# Compile resume.cpp and resume.s into resume.so: an x86-64 ELF shared
# object whose cleanup landing pads end in a call to an unwinder routine of
# the image itself, which the stripped image does not name. Needs zig
# (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC \
    -nostdlib -nostdlib++ -s -o "$out/resume.so" "$here/resume.cpp" "$here/resume.s"
