#!/bin/sh
# Compile lanes.c into lanes.dll (x86-64 PE, needs cl and link of MSVC on the
# path; checked with 19.50) and lanes.so (x86-64 ELF, needs gcc-13).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
cp "$here/lanes.c" "$work/"
cd "$work"
cl /nologo /c /O2 /GS- /Gy /Folanes.obj lanes.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
    /OUT:lanes.dll lanes.obj
cp lanes.dll "$out/"
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/lanes.so" lanes.c
