#!/bin/sh
# accents.dll, accents.pdb: accents.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; accents.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_accents (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o accents.so accents.cpp
cl /nologo /utf-8 /c /O1 /GS- /Z7 /Brepro /TP accents.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:accents.pdb /PDBALTPATH:accents.pdb /OUT:accents.dll accents.obj
rm -f accents.obj accents.lib accents.exp
