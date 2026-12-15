#!/bin/sh
# Compile probe.c and chkstk_ms.S into probe.dll (x86-64 PE) with zig cc
# (checked with 0.17.1). chkstk_ms.S holds compiler-rt's ___chkstk_ms.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -O2 -shared -nostdlib -fno-stack-protector \
    -Wl,--entry=entry -o "$out/probe.dll" "$here/probe.c" "$here/chkstk_ms.S"
rm -f "$out/probe.lib" "$out/probe.pdb"
