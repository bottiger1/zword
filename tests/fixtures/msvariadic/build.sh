#!/bin/sh
# Builds va.dll (README.md) with zig cc (clang) for x86_64-windows-gnu.
set -e
cd "$(dirname "$0")"
ZIG=${ZIG:-zig}
"$ZIG" cc -target x86_64-windows-gnu -O2 -fno-vectorize -fno-slp-vectorize -fno-unroll-loops -g0 -shared -nostdlib -fno-stack-protector -Wl,--entry=c_one -o va.dll va.c
rm -f va.lib va.pdb
