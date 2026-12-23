#!/bin/sh
# Compile slots.c into slots.dll (x86-64 PE, needs cl and link of MSVC on the
# path; checked with 19.50) and slots.so (x86-64 ELF, needs gcc-13).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
cp "$here/slots.c" "$work/"
cd "$work"
cl /nologo /c /O2 /GS- /Gy /Foslots.obj slots.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
    /OUT:slots.dll slots.obj
cp slots.dll "$out/"
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/slots.so" slots.c
