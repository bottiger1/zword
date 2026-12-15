#!/bin/sh
# frag.dll: frag.s assembled and linked by zig 0.17.1
# (`zig cc -target x86_64-windows-gnu -shared`).
# cold.so: cold.cpp built by g++ 13.3 (`g++ -O2 -fPIC -shared`); `step` is
# left undefined.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig cc -target x86_64-windows-gnu -shared -o "$out/frag.dll" "$here/frag.s"
rm -f "$out/frag.lib" "$out/frag.pdb"
g++ -O2 -fPIC -shared -o "$out/cold.so" "$here/cold.cpp"
