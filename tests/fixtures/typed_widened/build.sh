#!/bin/sh
# widened_o1.dll (/O1) and widened_o2.dll (/O2) with their PDBs: widened.cpp
# built by MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine, without the C
# runtime; widened.so: by g++ 13 -Os with its DWARF. MSVC needs its bin/x64 on
# PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/typed_widened (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -Os -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -o widened.so widened.cpp
for level in 1 2; do
    cl /nologo /c /O$level /GS- /Z7 /Brepro /TP widened.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
        /OPT:NOICF /OPT:NOREF /Brepro /PDB:widened_o$level.pdb \
        /PDBALTPATH:widened_o$level.pdb /OUT:widened_o$level.dll widened.obj
    rm -f widened.obj widened_o$level.lib widened_o$level.exp
done
