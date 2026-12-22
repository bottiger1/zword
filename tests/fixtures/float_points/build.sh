#!/bin/sh
# Compile points.c and results.c into points.dll and results.dll (x86-64 PE,
# needs cl and link of MSVC on the path; checked with 19.50), and points.c into
# points.so (x86-64 ELF, needs gcc-13).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
cp "$here/points.c" "$here/results.c" "$work/"
cd "$work"
for name in points results; do
    cl /nologo /c /O2 /GS- /Gy "/Fo$name.obj" "$name.c"
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
        "/OUT:$name.dll" "$name.obj"
    cp "$name.dll" "$out/"
done
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/points.so" points.c
