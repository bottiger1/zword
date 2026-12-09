#!/bin/sh
# Compile names.c into x86-64 ELF (names.so, against glibc) and x86-64 PE
# (names.dll, against the MinGW runtime). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-O2 -fno-unroll-loops -fno-vectorize -fno-slp-vectorize -fno-sanitize=all -fno-builtin"
zig cc -target x86_64-linux-gnu $flags -fvisibility=hidden -shared -fPIC -s -o "$out/names.so" "$here/names.c"
zig cc -target x86_64-windows-gnu $flags -shared -s -o "$out/names.dll" "$here/names.c"
rm -f "$out/names.lib" "$out/names.pdb"
