#!/bin/sh
# Compile shifts.c into shifts.dll (x86-64 PE, needs cl and link of MSVC on
# the path; checked with 19.50) and shifts.so (x86-64 ELF, needs gcc-13).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
cp "$here/shifts.c" "$work/"
cd "$work"
cl /nologo /c /O2 /GS- /Gy /Foshifts.obj shifts.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
    /OUT:shifts.dll shifts.obj
cp shifts.dll "$out/"
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/shifts.so" shifts.c
