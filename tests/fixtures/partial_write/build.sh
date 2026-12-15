#!/bin/sh
# part.dll: part.c with the clang of zig 0.17.1 (`zig cc -target
# x86_64-windows-gnu -O2 -shared`).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -O2 -shared -o "$out/part.dll" "$here/part.c"
rm -f "$out/part.lib" "$out/part.pdb"
