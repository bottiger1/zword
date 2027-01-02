#!/bin/sh
# left.dll, left.pdb: left.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; left.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_left (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
rm -f left.pdb left.dll left.so
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o left.so left.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP left.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:left.pdb /PDBALTPATH:left.pdb /OUT:left.dll left.obj
rm -f left.obj left.lib left.exp
