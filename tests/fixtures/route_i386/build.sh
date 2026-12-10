#!/bin/sh
# Compile strings.c into strings.dll (x86 PE). Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86-windows-gnu -O2 -fno-inline-functions -nostdlib -shared \
    -Wl,--entry=DllMainCRTStartup -o "$out/strings.dll" "$here/strings.c"
rm -f "$out/strings.lib" "$out/strings.pdb"
