#!/bin/sh
# Builds the images of this directory (README.md) with GCC, and pe.dll with
# zig cc (clang) for x86_64-windows-gnu.
set -e
cd "$(dirname "$0")"
ZIG=${ZIG:-zig}
gcc -O2 -no-pie -fno-pie -fcf-protection=none -o direct direct.c
gcc -O2 -shared -fPIC -fcf-protection=none -o wrap.so wrap.c
gcc -O2 -shared -fPIC -fcf-protection=none -fno-plt -o wrap_noplt.so wrap.c
gcc -O2 -shared -fPIC -fcf-protection=none -mindirect-branch=thunk -o wrap_retp.so wrap.c
gcc -shared -nostdlib -o probes.so probes.S
gcc -O2 -shared -fPIC -fcf-protection=none -o gap.so gap.c
"$ZIG" cc -target x86_64-windows-gnu -O2 -g0 -shared -nostdlib -fno-stack-protector -Wl,--entry=c_set -o pe.dll pe.c
rm -f pe.lib pe.pdb
