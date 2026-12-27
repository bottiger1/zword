#!/bin/sh
# nearest.dll, nearest.pdb: nearest.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; nearest.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_nearest (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o nearest.so nearest.cpp
cl /nologo /std:c++17 /c /O2 /GS- /Z7 /Brepro /TP nearest.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:nearest.pdb /PDBALTPATH:nearest.pdb /OUT:nearest.dll nearest.obj
rm -f nearest.obj nearest.lib nearest.exp
