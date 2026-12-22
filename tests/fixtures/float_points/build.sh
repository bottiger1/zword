#!/bin/sh
# Compile points.c into points.dll (x86-64 PE, needs cl and link of MSVC on the
# path; checked with 19.50) and points.so (x86-64 ELF, needs gcc-13).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
cp "$here/points.c" "$work/"
cd "$work"
cl /nologo /c /O2 /GS- /Gy /Fopoints.obj points.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
    /OUT:points.dll points.obj
cp points.dll "$out/"
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/points.so" points.c
