#!/bin/sh
# spelled.dll, spelled.pdb: spelled.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; spelled.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_spelled (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o spelled.so spelled.cpp
cl /nologo /utf-8 /c /O1 /GS- /GR- /Z7 /Brepro /TP spelled.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:spelled.pdb /PDBALTPATH:spelled.pdb /OUT:spelled.dll spelled.obj
rm -f spelled.obj spelled.lib spelled.exp
