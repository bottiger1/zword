#!/bin/sh
# floats.dll, floats.pdb: floats.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; floats.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_floats (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fvisibility=hidden -fno-exceptions -g -shared -nostdlib -o floats.so floats.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP floats.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:floats.pdb /PDBALTPATH:floats.pdb /OUT:floats.dll floats.obj
rm -f floats.obj floats.lib floats.exp
