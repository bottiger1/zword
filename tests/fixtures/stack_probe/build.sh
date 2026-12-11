#!/bin/sh
# Compile probe.c into probe.dll (x86-64 PE). Needs zig (checked with
# 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -O2 -fvisibility=hidden -shared -nostdlib -s \
    -Wl,--entry=entry -o "$out/probe.dll" "$here/probe.c"
rm -f "$out/probe.lib" "$out/probe.pdb"
