#!/bin/sh
# names.dll, names.pdb: names.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; names.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_names (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
    -fno-devirtualize-speculatively -o names.so names.cpp
cl /nologo /c /O2 /GR- /GS- /Z7 /Brepro /TP names.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:names.pdb /PDBALTPATH:names.pdb /OUT:names.dll names.obj
rm -f names.obj names.lib names.exp
