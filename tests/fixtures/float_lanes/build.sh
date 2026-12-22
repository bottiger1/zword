#!/bin/sh
# Compile lanes.c and joins.c into lanes.dll and joins.dll (x86-64 PE, needs cl
# and link of MSVC on the path; checked with 19.50) and lanes.so and joins.so
# (x86-64 ELF, needs gcc-13), and guarded.cpp into guarded.so (g++-13).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
cp "$here/lanes.c" "$here/joins.c" "$here/guarded.cpp" "$work/"
cd "$work"
cl /nologo /c /O2 /GS- /Gy /Folanes.obj lanes.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
    /OUT:lanes.dll lanes.obj
cp lanes.dll "$out/"
gcc-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/lanes.so" lanes.c
cl /nologo /c /O1 /GS- /Gy /Fojoins.obj joins.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /Brepro \
    /OUT:joins.dll joins.obj
cp joins.dll "$out/"
gcc-13 -Os -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/joins.so" joins.c
g++-13 -O2 -shared -fPIC -Wl,-Bsymbolic -nostdlib -s -o "$out/guarded.so" guarded.cpp
